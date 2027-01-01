//! x5desk's window hosts agents ([`Hosting`], unix): on a tokio runtime of its own it takes the endpoint over
//! ([`endpoint::take`]: nobody hosts, or a headless `x5desk mcp` host yields; one that is busy finishes its jobs first,
//! asked again with the same token so its wait lasts, and may lend the camera meanwhile), then runs a host over the
//! window's own workers ([`Host::attach`]) and serves the endpoint's connections on it; the window's own connection
//! ([`Hosting::local`]) is the privileged client `window`. While another hosts and stays (another window, an older
//! `x5desk mcp`, one that does not answer or drops the yield) it asks again every [`AGAIN`]; one that cannot host (the
//! endpoint, its bind, the host's start failed) asks again only when told to ([`Hosting::retry`],
//! [`Hosting::take_now`]), so no host is made to yield again and again for nothing. Why it does not host is its state
//! ([`HostSt::Client`], [`HostSt::Failed`]) and a line on stderr and in its agents' log, once until the reason changes.
//! When a host lends the camera, or once the window bound its endpoint and has the kept files (before it serves)
//! unless its camera came on after a lend's connect, the window's own connect goes to its camera worker (its clock
//! set) if its auto-connect is on and the camera is plugged in for the app and not connected. Until the takeover's
//! outcome the window's camera worker connects no camera plugged in on its own (`cam::camera::Tap::defer`, which the
//! window sets: it would race the host it takes over from for the USB claim, and a claim another process refused is
//! never retried); every outcome but a busy host's wait without a lend lets it go, as does a takeover that takes longer
//! than [`DEFER`] (a process holding the election's lock), and a camera plugged in meanwhile is connected then as the
//! plug would have. A connect of the window's refused because another process holds the camera's USB claim
//! (`Info::held`) right after a lend, a yield or a stale socket is tried again every [`TRY`] within [`CLAIM`] (that
//! host let go of the camera, its USB claim goes a moment later); the window's end stops it. Bound with nobody of its
//! endpoint holding the camera, one still refused so (with nobody there before, the first: as the plug's connect, said
//! at once; one under way at the bound waited for) is a split endpoint (an `x5desk mcp` on another endpoint, or
//! another app holds the camera): the window does not serve ([`SPLIT`]: its host ended, the socket removed) and tries
//! the camera itself no more: once its camera is connected (the user's Connect, a replug's auto-connect) it hosts, and
//! every [`AGAIN`] it looks at its endpoint: a host there that holds the camera, or a window's, is asked as at first
//! (the yield makes a headless one let go of the camera; a window refuses); one that does not answer the look in time
//! is looked at again, not asked. Its end hands the endpoint back within a
//! bound: calls refused, the socket removed, the connections ended (the fronts elect again; one hosts headless and
//! waits for the kept files), the attached end, the runtime ended with `shutdown_timeout` (on a thread of its own when
//! the end is called on a runtime's thread). The window's other threads reach its state and its own connection
//! through [`Local`], which also says when the endpoint is the window's own socket not served yet ([`Way::Wait`]).

use crate::{
    Host, Opts,
    endpoint::{self, ANSWER, Ask, Busy, POLL, Seen, Take},
    front,
    host::{Attach, Recording, Unfinished},
    log::Log,
    scrub::Secrets,
    server::render::caught,
};
use cam::camera::{Cmd, Conn as Link, Info, SHY, Up};
use link::Plug;
use std::{
    os::unix::net,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{
            AtomicBool,
            Ordering::{Acquire, Relaxed, Release},
        },
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::{runtime::Runtime, task::JoinHandle};
use tokio_util::sync::CancellationToken;

/// How often a window that another hosts (another window, an older `x5desk mcp`, one that did not answer) asks again,
/// and a split one looks at its endpoint.
#[cfg(not(test))]
pub const AGAIN: Duration = Duration::from_secs(30);
#[cfg(test)]
pub const AGAIN: Duration = Duration::from_secs(1);

/// A bound for [`Hosting::end_blocking`] that lets the attached end finish: its worst case without a render (a
/// recording's stop 3 s, the lane's ack 3 s; `host::WINDOW_STOPPING`, `host::LANE`) and the runtime's end. A shorter
/// one leaves what is unfinished to the next host (renders settled by identity, the queue as saved last).
pub const END: Duration = Duration::from_secs(7);

/// What the window says while an older `x5desk mcp` hosts.
pub const OLD: &str = "An older x5desk mcp hosts; restart the agent's session";

/// What the window says while the host closes the connection without answering its yield.
pub const DROPPED: &str = "the x5desk mcp that hosts closed the connection without answering";

/// Why the window does not host once its takeover's task panicked: nothing asks again ([`Hosting::retry`] neither).
const PANICKED: &str = "the takeover's task panicked (until the window starts again)";

/// What the window says while another process holds its camera after it bound (module doc), until its camera connects.
pub const SPLIT: &str = "the camera is in use by another process (an x5desk mcp on another endpoint, with another \
                         XDG_CONFIG_HOME or XDG_RUNTIME_DIR, or another app): this window hosts no agents beside it";

/// How long the window's own connect after it bound may take to get past the camera's USB claim before it serves: a
/// claim another process holds is refused at once (tried again every [`TRY`]: a host that yielded lets go of USB a
/// moment after its kept files, its link's I/O thread ending on its own); one still connecting then got past it (its
/// sync takes the rest).
pub const CLAIM: Duration = Duration::from_secs(5);

/// How soon a connect of the window's refused as another process's claim is tried again within [`CLAIM`].
pub const TRY: Duration = Duration::from_millis(250);

/// How long after a connect of the window's went its outcome is waited for when [`CLAIM`] ends, or at the split's
/// plain connect: a claim another process holds is refused well within it (a quiet one says Connecting [`SHY`] after
/// it went once it got past the claim).
const SETTLE: Duration = Duration::from_secs(1);

/// How long one takeover may take before the window's camera worker connects on its own again: more than a host's
/// answer and its end take ([`ANSWER`], [`POLL`]); a process that holds the election's lock for good (a front stopped
/// mid-election) must not keep the window's camera unconnected while nobody hosts.
pub const DEFER: Duration = Duration::from_secs(ANSWER.as_secs() + POLL.as_secs());

/// Where the window's hosting is.
#[derive(Clone, Debug, PartialEq)]
pub enum HostSt {
    /// taking the endpoint over
    Starting,
    /// a headless host finishes its jobs first (renders, its recording, a delete), asked again every `busy.retry`;
    /// "Take over now" ([`Hosting::take_now`]) ends them
    Waiting { busy: Busy },
    /// the window hosts: so many agents' connections (not the window's own)
    Hosting { clients: usize },
    /// another hosts and stays (another window, an older `x5desk mcp`, one that did not answer, dropped the yield or
    /// said it yields but did not end): asked again later
    Client { why: String },
    /// the window cannot host (the endpoint, its bind, the host's start): tried again only when told to
    /// ([`Hosting::retry`]); not at all once its takeover's task panicked or its served host ended
    /// ([`Hosting::can_retry`])
    Failed(String),
    /// the window's end began: the endpoint handed back
    Ending,
}

/// What the runtime's tasks and the window share.
struct Me {
    st: Mutex<HostSt>,
    /// the window's host once it serves
    host: Mutex<Option<Arc<Host>>>,
    accept: Mutex<Option<JoinHandle<()>>>,
    driver: Mutex<Option<JoinHandle<()>>>,
    /// the end: the driver and the accept loop stop
    stop: CancellationToken,
    /// the end: a takeover under way gives up ([`Ask::stop`])
    halt: Arc<AtomicBool>,
    /// "Take over now": the next ask forces; set only while `Waiting` and dropped as the state leaves it (both under
    /// `st`: [`take_now`], [`Me::set`])
    force: AtomicBool,
    wake: tokio::sync::Notify,
    /// told each time the state changes ([`Hosting::on_change`]: the window's repaint)
    told: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// the window's camera as its worker said last
    info: Mutex<Info>,
    /// the window paused agents, the window quits once its running work ends (applied to its host once it serves;
    /// set under `host`)
    paused: AtomicBool,
    quitting: AtomicBool,
    /// the end began; its done signal until waited for
    ending: AtomicBool,
    done: Mutex<Option<mpsc::Receiver<()>>>,
    /// the window's host serves (its accept loop runs)
    serving: AtomicBool,
    /// the endpoint's socket is the window's own: from just before the takeover's bind ([`Ask::bound`]) until the bind
    /// failed, the listener is dropped without serving (a split, the host's start failed) or the takeover's task ended
    /// (a host there, the end, a panic: [`Unbind`]); nobody reads a connection made to it before the window's host
    /// serves ([`Local::way`]). Cleared with `Release` after any change to the host: a look that sees the clear sees
    /// the host as it is then
    bound: Arc<AtomicBool>,
    /// the end of a host that never served (a split endpoint): the window's end waits for it too
    shut: Mutex<Option<JoinHandle<()>>>,
    /// why the window does not host, as said last ([`Me::set`]); its agents' log (its host's file) for that
    said: Mutex<Option<String>>,
    log: Log,
}

impl Me {
    /// Starting, its agents' log `log`.
    fn new(log: Log) -> Me {
        Me {
            st: Mutex::new(HostSt::Starting),
            host: Mutex::default(),
            accept: Mutex::default(),
            driver: Mutex::default(),
            stop: CancellationToken::new(),
            halt: Arc::default(),
            force: AtomicBool::new(false),
            wake: tokio::sync::Notify::new(),
            told: Mutex::default(),
            info: Mutex::default(),
            paused: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
            ending: AtomicBool::new(false),
            done: Mutex::default(),
            serving: AtomicBool::new(false),
            bound: Arc::default(),
            shut: Mutex::default(),
            said: Mutex::default(),
            log,
        }
    }

    /// Its state, unless the end began (its state stays): a Take over now not yet asked with dropped unless it still
    /// waits; the window told when it changed ([`Hosting::on_change`]). Why the window does not host (another hosts,
    /// it cannot) said on stderr and in its agents' log, once until the reason changes or it serves.
    fn set(&self, st: HostSt) {
        let why = match &st {
            HostSt::Client { why } | HostSt::Failed(why) => Some(why.clone()),
            _ => None,
        };
        let changed = {
            let mut g = self.st.lock().unwrap();
            if self.ending.load(Relaxed) {
                return;
            }
            // under `st`, as `take_now` sets it: a press as the state moves on leaves nothing for a later ask
            if !matches!(st, HostSt::Waiting { .. }) {
                self.force.store(false, Relaxed)
            }
            let old = std::mem::replace(&mut *g, st);
            old != *g
        };
        {
            let mut s = self.said.lock().unwrap();
            if let Some(why) = why
                && s.as_ref() != Some(&why)
            {
                // the log first: once the line is printed, the agents' log has it too
                self.log
                    .line(&format!("x5desk's window does not host: {why}"));
                eprintln!("x5desk: agents: {why}");
                *s = Some(why)
            }
        }
        if changed {
            self.tell()
        }
    }

    /// The window told the state changed ([`Hosting::on_change`]); no lock of its is held meanwhile.
    fn tell(&self) {
        let f = self.told.lock().unwrap().clone();
        if let Some(f) = f {
            f()
        }
    }
}

/// x5desk's window's hosting (module doc).
pub struct Hosting {
    rt: Option<Runtime>,
    me: Arc<Me>,
}

impl Hosting {
    /// Starts hosting at endpoint `ep` with `o` (the window's tiers, folders, render backend) over the window's
    /// workers `a`: a 2-worker runtime (as `x5desk mcp`'s), the takeover on its blocking thread, then
    /// [`Host::attach`] and the accept loop. Fails only when the runtime cannot be made.
    pub fn start(o: Opts, a: Attach, ep: PathBuf) -> Result<Hosting, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("x5-mcp-window")
            .enable_all()
            .build()
            .map_err(|e| format!("x5desk's window's agents' host: {e}"))?;
        let me = Arc::new(Me::new(Log::new(
            (o.dir.as_ref().map(|d| d.join("mcp.log"))).or_else(crate::log::file),
            Secrets::default(),
        )));
        let d = rt.spawn(drive(me.clone(), o, a, ep));
        *me.driver.lock().unwrap() = Some(d);
        Ok(Hosting { rt: Some(rt), me })
    }

    /// Where it is.
    pub fn state(&self) -> HostSt {
        state(&self.me)
    }

    /// Its state and its own connection for the window's other threads ([`Local`]).
    pub fn handle(&self) -> Local {
        Local {
            me: Arc::downgrade(&self.me),
            rt: self.rt.as_ref().map(|r| r.handle().clone()),
        }
    }

    /// "Take over now": the busy host is asked again at once, with `force` (its renders cancelled, its recording
    /// stopped); only while the window waits for it ([`HostSt::Waiting`]), else nothing.
    pub fn take_now(&self) {
        take_now(&self.me)
    }

    /// Asks again at once, without `force` (a Take over now not yet asked with is dropped): after the window could not
    /// host ([`HostSt::Failed`]), or while it waits or another hosts; nothing once its takeover's task ended
    /// ([`Hosting::can_retry`]).
    pub fn retry(&self) {
        self.me.force.store(false, Relaxed);
        self.me.wake.notify_one()
    }

    /// Whether [`Hosting::retry`] can do anything: its takeover's task still runs (not once its host served, as a
    /// `Failed` after the host ended with its camera worker; not after a panic of that task, nor once the end began).
    pub fn can_retry(&self) -> bool {
        // its task ends a moment after it began serving, which `Hosting::state` says at once
        !self.me.serving.load(Relaxed)
            && (self.me.driver.lock().unwrap().as_ref()).is_some_and(|d| !d.is_finished())
    }

    /// `f` called (on a thread of the hosting's) each time its state changes, as [`Hosting::state`] gives it, but
    /// for the host's clients and its end with the camera worker: the window repaints what shows it.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.me.told.lock().unwrap() = Some(Arc::new(f))
    }

    pub(crate) fn host(&self) -> Option<Arc<Host>> {
        self.me.host.lock().unwrap().clone()
    }

    /// What a quit would end of agents' ([`Host::unfinished`]); nothing while the window does not host.
    pub fn unfinished(&self) -> Unfinished {
        self.host().map(|h| h.unfinished()).unwrap_or_default()
    }

    /// Pauses agents while the window is open ([`Host::pause`]), also before it hosts (under the host's lock, as the
    /// start of serving applies it: no press is lost meanwhile).
    pub fn pause(&self, on: bool) {
        let g = self.me.host.lock().unwrap();
        self.me.paused.store(on, Relaxed);
        if let Some(h) = &*g {
            h.pause(on)
        }
    }

    pub fn paused(&self) -> bool {
        self.me.paused.load(Relaxed)
    }

    /// The window quits once its running work ends, or stays open after all ([`Host::quitting`]: agents' new calls
    /// refused meanwhile, saying so), also before it hosts, as [`Hosting::pause`].
    pub fn quitting(&self, on: bool) {
        let g = self.me.host.lock().unwrap();
        self.me.quitting.store(on, Relaxed);
        if let Some(h) = &*g {
            h.quitting(on)
        }
    }

    /// Cancels every agents' job ([`Host::stop_jobs`]): how many.
    pub fn stop_jobs(&self) -> usize {
        self.host().map_or(0, |h| h.stop_jobs())
    }

    /// The newest tool calls ([`Host::calls`]).
    pub fn calls(&self) -> Vec<(SystemTime, String)> {
        self.host().map(|h| h.calls()).unwrap_or_default()
    }

    /// Why the kept files stay in memory ([`Host::memory`]).
    pub fn memory(&self) -> Option<String> {
        self.host().and_then(|h| h.memory().map(String::from))
    }

    /// The recording an agent started through the window's host ([`Host::recording`]).
    pub fn recording(&self) -> Option<Recording> {
        self.host().and_then(|h| h.recording())
    }

    /// Stops that recording ([`Host::stop_own`], blocking up to [`crate::host::STOPPING`] and the stop's answer after
    /// it: 5.5 s, a stop under way waited for within it; a second stop sent only if that one failed).
    pub fn stop_own(&self) -> Option<String> {
        self.host().and_then(|h| h.stop_own())
    }

    /// Whether an agent's photo is being taken through the window's host ([`Host::shooting`]).
    pub fn shooting(&self) -> bool {
        self.host().is_some_and(|h| h.shooting())
    }

    /// How many files an agent's delete on the camera deletes, while it runs through the window's host
    /// ([`Host::deleting`]).
    pub fn deleting(&self) -> Option<usize> {
        self.host().and_then(|h| h.deleting())
    }

    /// The card an agent's `card_open` showed in the album through the window's host ([`Host::opened`]).
    pub fn card(&self) -> Option<PathBuf> {
        self.host().and_then(|h| h.opened())
    }

    /// The agents' log the window's host writes (`mcp.log` in `Opts::dir`, else the user's); none: nowhere.
    pub fn log(&self) -> Option<PathBuf> {
        self.me.log.path().map(PathBuf::from)
    }

    /// A connection to the window's host served as its own client `window` ([`Host::serve_window`]: its job tools
    /// whatever the tiers say): the window's end of a socket pair; none while it does not host or once its end began.
    pub fn local(&self) -> Option<net::UnixStream> {
        local(&self.me, self.rt.as_ref()?.handle())
    }

    /// Begins the end without waiting for it (module doc).
    pub fn end_async(&self) {
        self.begin();
    }

    /// The end begun (once): calls refused, then the takeover given up, an attach under way dropped (it lets go of
    /// the lane and the kept files), the accept loop ended (its listener's drop removes the socket: the window holds
    /// no election's lock), the end of a host that never served waited for (a split endpoint's), the attached end
    /// ([`Host::shutdown`]: serving ends, the fronts elect again). Its done signal (kept for a wait after
    /// `end_async`).
    fn begin(&self) {
        if self.me.ending.swap(true, Relaxed) {
            return;
        }
        *self.me.st.lock().unwrap() = HostSt::Ending;
        {
            let h = self.me.host.lock().unwrap();
            if let Some(h) = &*h {
                h.sh.yielding.store(true, Relaxed)
            }
            self.me.halt.store(true, Relaxed);
            self.me.stop.cancel();
        }
        self.me.wake.notify_one();
        let Some(rt) = self.rt.as_ref() else { return };
        let (tx, rx) = mpsc::channel();
        *self.me.done.lock().unwrap() = Some(rx);
        let me = self.me.clone();
        rt.spawn(async move {
            let d = me.driver.lock().unwrap().take();
            if let Some(mut d) = d
                && tokio::time::timeout(Duration::from_millis(200), &mut d)
                    .await
                    .is_err()
            {
                d.abort();
                let _ = d.await;
            }
            let a = me.accept.lock().unwrap().take();
            if let Some(a) = a {
                let _ = a.await;
            }
            let s = me.shut.lock().unwrap().take();
            if let Some(s) = s {
                let _ = s.await;
            }
            let h = me.host.lock().unwrap().take();
            if let Some(h) = h {
                h.shutdown().await
            }
            let _ = tx.send(());
        });
    }

    /// Ends hosting ([`Hosting::end_async`]) and waits for it up to `bound` ([`END`] lets the attached end finish);
    /// then the runtime ends within what is left of it (`shutdown_timeout`, never a plain drop: a takeover's thread or
    /// a slow end does not hold the window's quit). Blocks; called on a runtime's thread (tokio ends no runtime there),
    /// the wait and the runtime's end run on a thread of their own. Whether the end came within the bound.
    pub fn end_blocking(mut self, bound: Duration) -> bool {
        self.finish(bound)
    }

    fn finish(&mut self, bound: Duration) -> bool {
        let t = Instant::now();
        self.begin();
        let rx = self.me.done.lock().unwrap().take();
        let rt = self.rt.take();
        let end = move || {
            let done = rx.is_some_and(|rx| rx.recv_timeout(bound).is_ok());
            if let Some(rt) = rt {
                rt.shutdown_timeout(
                    bound
                        .saturating_sub(t.elapsed())
                        .max(Duration::from_millis(50)),
                )
            }
            done
        };
        if tokio::runtime::Handle::try_current().is_err() {
            return end();
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(end());
        });
        let left = bound.saturating_sub(t.elapsed()) + Duration::from_millis(200);
        rx.recv_timeout(left).unwrap_or(false)
    }
}

impl Drop for Hosting {
    /// Ends as [`Hosting::end_blocking`] with [`END`] (blocking), unless ended already.
    fn drop(&mut self) {
        if self.rt.is_some() {
            self.finish(END);
        }
    }
}

/// The window's hosting as its other threads reach it ([`Hosting::handle`]; the window's Activity): its state and its
/// own connection to its host; cloned and sent anywhere, kept past the end (then `Ending`, no connection). It keeps
/// nothing of the hosting: what the runtime's tasks share goes with them and the [`Hosting`] (an end past its bound
/// leaves no host alive in it for as long as a `Local` lives).
#[derive(Clone)]
pub struct Local {
    me: Weak<Me>,
    rt: Option<tokio::runtime::Handle>,
}

impl Local {
    /// Where it is ([`Hosting::state`]); `Ending` once the hosting is gone.
    pub fn state(&self) -> HostSt {
        self.me.upgrade().map_or(HostSt::Ending, |me| state(&me))
    }

    /// A connection to the window's host served as its own client `window` ([`Hosting::local`]).
    pub fn conn(&self) -> Option<net::UnixStream> {
        local(&*self.me.upgrade()?, self.rt.as_ref()?)
    }

    /// "Take over now" ([`Hosting::take_now`]); nothing once the hosting is gone.
    pub fn take_now(&self) {
        if let Some(me) = self.me.upgrade() {
            take_now(&me)
        }
    }

    /// What a quit would end of agents' ([`Hosting::unfinished`]; macOS's Quit handlers, which run between the window's
    /// passes); nothing once the hosting is gone.
    pub fn unfinished(&self) -> Unfinished {
        let me = self.me.upgrade();
        let h = me.and_then(|me| me.host.lock().unwrap().clone());
        h.map(|h| h.unfinished()).unwrap_or_default()
    }

    /// Stops the recording an agent started through the window's host ([`Hosting::stop_own`], blocking up to 5.5 s,
    /// the wait for a stop under way included: on a thread of the window's own, its Stop agents' jobs and its
    /// Disconnect question); none once the hosting is gone or it hosts none. The host is held meanwhile (an end in
    /// between goes on, this stop with it).
    pub fn stop_own(&self) -> Option<String> {
        let h = self.me.upgrade()?.host.lock().unwrap().clone()?;
        h.stop_own()
    }

    /// The read roots of the window's host now (`file_info`'s: the agent folder, the download folders, the mounted
    /// cards), which the window checks an agent's open against again (`Attach::player`'s `open`); none while it has no
    /// host, or once the hosting is gone.
    pub fn read_roots(&self) -> Option<Vec<PathBuf>> {
        let h = self.me.upgrade()?.host.lock().unwrap().clone()?;
        Some(h.sh.read_roots())
    }

    /// Which way the window's host is reached now ([`Way`]). `bound` read first: the window stores its host before it
    /// clears `bound` ([`Me::bound`]), so a look that sees the clear sees the host, never the endpoint while it serves.
    pub fn way(&self) -> Way {
        let Some(me) = self.me.upgrade() else {
            return Way::Endpoint;
        };
        let b = me.bound.load(Acquire);
        let h = me.host.lock().unwrap().clone();
        match h {
            _ if me.ending.load(Relaxed) => Way::Endpoint,
            Some(h) if !h.is_closed() => Way::Own,
            Some(_) => Way::Endpoint,
            None if b => Way::Wait,
            None => Way::Endpoint,
        }
    }
}

/// Which way the window's other threads reach the host of its endpoint now ([`Local::way`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// over the window's own connection ([`Local::conn`]): the window has a host, serving or about to (its claim)
    Own,
    /// not now: the endpoint is the window's own socket and its host is not there yet (its attach waits up to
    /// `host::HANDOVER` for the kept files); a connection made there waits unread until the window serves, then as an
    /// endpoint's client
    Wait,
    /// at the endpoint: another process hosts there, or nobody does (also once the window's end began, or its host
    /// ended with its camera worker)
    Endpoint,
}

/// [`Hosting::take_now`]: only while the window waits for a busy host, set under `st` as [`Me::set`] drops it when
/// the state leaves `Waiting` (a press that comes as the state moves on leaves no `force` for a later ask, a Retry's
/// or one after a split).
fn take_now(me: &Me) {
    let g = me.st.lock().unwrap();
    if matches!(*g, HostSt::Waiting { .. }) && !me.serving.load(Relaxed) {
        me.force.store(true, Relaxed);
        drop(g);
        me.wake.notify_one()
    }
}

/// [`Hosting::state`].
fn state(me: &Me) -> HostSt {
    let h = me.host.lock().unwrap().clone();
    if !me.ending.load(Relaxed)
        && me.serving.load(Relaxed)
        && let Some(h) = h
    {
        return match h.is_closed() {
            false => HostSt::Hosting {
                clients: h.clients(),
            },
            // the window's camera worker ended
            true => HostSt::Failed("the window's host ended with its camera worker".into()),
        };
    }
    me.st.lock().unwrap().clone()
}

/// [`Hosting::local`] on its runtime `rt`.
fn local(me: &Me, rt: &tokio::runtime::Handle) -> Option<net::UnixStream> {
    let h = me
        .host
        .lock()
        .unwrap()
        .clone()
        .filter(|_| !me.ending.load(Relaxed))?;
    let (a, b) = net::UnixStream::pair().ok()?;
    b.set_nonblocking(true).ok()?;
    rt.spawn(async move {
        let s = match tokio::net::UnixStream::from_std(b) {
            Ok(s) => s,
            Err(e) => return h.log().line(&format!("window: {e}")),
        };
        let (r, w) = s.into_split();
        if let Err(e) = h.serve_window(r, w).await {
            h.log().line(&e)
        }
    });
    Some(a)
}

/// The window's camera as its worker says now (blocking, up to a second): a copy of its reports asked for, whose first
/// is its current `Info`, then let go of (the worker drops it at its next report); the one read last if it does not
/// answer.
fn info(me: &Me, cam: &Sender<Cmd>) -> Info {
    let (tx, rx) = mpsc::channel();
    if cam.send(Cmd::Tee(tx)).is_ok()
        && let Ok(Up::Info(i)) = rx.recv_timeout(Duration::from_secs(1))
    {
        *me.info.lock().unwrap() = i
    }
    me.info.lock().unwrap().clone()
}

/// Whether the window wants the camera (blocking): its auto-connect on, the camera plugged in for the app.
fn want(me: &Me, a: &Attach) -> bool {
    a.auto.load(Relaxed) && info(me, &a.cam).plug == Some(Plug::App)
}

/// The window's camera worker connects a camera plugged in for the app on its own again (the takeover no longer
/// defers it, `cam::camera::Tap::defer`): one plugged in meanwhile is connected now, as the plug would have. Not once
/// the end began: a quitting window connects nothing.
fn free(me: &Me, a: &Attach) {
    if !me.ending.load(Relaxed) {
        a.tap.lock().unwrap_or_else(PoisonError::into_inner).defer = false
    }
}

/// [`free`] when it drops, whichever way (a claim's end, the takeover's task's end, a panic in either): a panic does
/// not keep the window's camera unconnected for the rest of its run.
struct Free<'a>(&'a Me, &'a Attach);

impl Drop for Free<'_> {
    fn drop(&mut self) {
        free(self.0, self.1)
    }
}

/// When the takeover's task ends, whichever way (a host kept, the end, a panic): its endpoint's socket no longer one
/// nobody reads ([`Me::bound`]: a host there is reached first, at the end the endpoint); after a panic its state says
/// so (else `Starting` for good). Atomics and a lock taken whether poisoned or not: no panic in a panic.
struct Unbind<'a>(&'a Me);

impl Drop for Unbind<'_> {
    fn drop(&mut self) {
        self.0.bound.store(false, Release);
        if std::thread::panicking() {
            let mut g = self.0.st.lock().unwrap_or_else(PoisonError::into_inner);
            if !self.0.ending.load(Relaxed) {
                *g = HostSt::Failed(PANICKED.into())
            }
        }
    }
}

/// What the window's own connect is for ([`claim`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum For {
    /// once it bound its endpoint and has the kept files, before it serves; `after`: a host was there (it yielded, or
    /// its socket was stale), whose USB claim can outlast its end a moment
    Bound { after: bool },
    /// a busy host lent it the camera: its session closed, its USB claim let go of a moment later; tried within this
    /// (the host's `retry`, at most [`CLAIM`]): the next ask is due `retry` after the host's answer, the claim's time
    /// included
    Lent(Duration),
}

/// How long the claim's thread waits at most before it looks at the end again (the window's end stops the claim).
const LOOK: Duration = Duration::from_millis(100);

/// The window's camera worker's reports as [`claim`] reads them (a copy asked for): the last `Info`, and when it came.
struct Reports {
    rx: Receiver<Up>,
    i: Option<Info>,
    at: Instant,
}

impl Reports {
    /// The next report within `d` (an `Info` kept, as the window's camera too); false once the worker is gone.
    fn read(&mut self, me: &Me, d: Duration) -> bool {
        match self.rx.recv_timeout(d) {
            Ok(Up::Info(x)) => {
                *me.info.lock().unwrap() = x.clone();
                (self.i, self.at) = (Some(x), Instant::now());
                true
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => true,
            Err(RecvTimeoutError::Disconnected) => false,
        }
    }

    /// Whether a connect of the window's that went at `sent` (the worker's count of connects `n` then) is refused
    /// because another process holds the camera's USB claim, read until [`SETTLE`] after it went. Not when it got past
    /// the claim (on, or Connecting said [`SHY`] or more after it went: a held claim is refused sooner), failed
    /// otherwise, has no outcome by then, the camera was unplugged, the worker is gone or the end began.
    fn held(&mut self, me: &Me, n: u32, sent: Instant) -> bool {
        loop {
            if let Some(x) = &self.i {
                if x.plug != Some(Plug::App) || x.conn == Link::On {
                    return false;
                }
                if x.tries > n {
                    return x.held;
                }
                if x.conn == Link::Connecting && self.at >= sent + SHY {
                    return false;
                }
            }
            let (now, till) = (Instant::now(), sent + SETTLE);
            if me.halt.load(Relaxed) || now >= till || !self.read(me, (till - now).min(LOOK)) {
                return false;
            }
        }
    }
}

/// The window's own connect (its clock set, as at any start of the window) for `f` (blocking: on a blocking thread),
/// when it wants the camera and its worker is not connected (once a lend's connect came on, the window's Disconnect
/// meanwhile stands); its outcome read from a copy of the worker's reports within [`CLAIM`] (after a lend within the
/// host's `retry`, if shorter), none sent after it. Quiet (`Cmd::Claim`: no Connecting until it got past the claim,
/// no note of a refusal), but after a bind with nobody there before a plain connect, as the plug's: refused, it says
/// so at once. One refused because another process holds the camera's USB claim (`Info::held`) is tried again every
/// [`TRY`] after a yield, a stale socket or a lend (that host's claim goes a moment after its session), not otherwise.
/// Bound and the last one refused so too (one still under way at the bound waited for up to [`SETTLE`]): [`SPLIT`],
/// as no host of this endpoint holds the camera (one that yielded let go of it); after quiet ones that verdict is one
/// plain connect's more (the Camera pane's note of its refusal, as a refused auto-connect did before the window
/// hosted; through, the window serves), as is a lent camera's still refused (not waited for: the next ask is due).
/// Nothing more once the end began. Then the takeover's deferral let go of ([`free`], also on a panic): a connect of
/// the window's stands for the worker's deferred plug connect, so the two are one.
fn claim(me: &Me, a: &Attach, f: For) -> Result<(), String> {
    let _f = Free(me, a);
    claimed(me, a, f)
}

fn claimed(me: &Me, a: &Attach, f: For) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    if me.halt.load(Relaxed) || !a.auto.load(Relaxed) || a.cam.send(Cmd::Tee(tx)).is_err() {
        return Ok(());
    }
    // a refusal tried again: the claim of the host it followed may outlast its session a moment
    let (again, lent) = (f != For::Bound { after: false }, matches!(f, For::Lent(_)));
    let go = || match again {
        true => Cmd::Claim,
        false => Cmd::Connect { clock: true },
    };
    let end = Instant::now()
        + match f {
            For::Lent(w) => w.min(CLAIM),
            For::Bound { .. } => CLAIM,
        };
    let mut r = Reports {
        rx,
        i: None,
        at: Instant::now(),
    };
    // the worker's count of connects when one of this claim went, and when (until it ended); the next's
    let (mut at, mut next) = (None::<(u32, Instant)>, Instant::now());
    let mut refused = false;
    loop {
        let now = Instant::now();
        if me.halt.load(Relaxed) {
            return Ok(());
        }
        if now >= end {
            break;
        }
        // a connect of its own can go: paced by TRY; else the worker's next report wakes it (a connect's outcome)
        let can = at.is_none() && r.i.as_ref().is_some_and(|x| x.conn == Link::Off);
        let till = match can {
            true => next.clamp(now, end),
            false => end,
        };
        if !r.read(me, till.min(now + LOOK) - now) {
            return Ok(());
        }
        let Some(x) = &r.i else { continue };
        if x.plug != Some(Plug::App) || x.conn == Link::On {
            return Ok(());
        }
        // the connect that went ended: another failure is no split; one refused as another process's claim is tried
        // again after TRY, if the claim may be one going
        if at.is_some_and(|(n, _)| x.tries > n) {
            if !x.held {
                return Ok(());
            }
            (at, refused, next) = (None, true, Instant::now() + TRY);
            if !again {
                break;
            }
        }
        // within the bound only: one that goes after it is still under way there
        let now = Instant::now();
        let due = at.is_none() && x.conn == Link::Off && now >= next;
        if due && now < end && !me.halt.load(Relaxed) {
            at = Some((x.tries, now));
            let _ = a.cam.send(go());
        }
    }
    // one still under way at the bound: a quiet one says nothing until it got past the claim, so its outcome decides
    // (a lend's next ask is due: not waited for)
    if let Some((n, sent)) = at {
        if lent || !r.held(me, n, sent) {
            return Ok(());
        }
        refused = true
    }
    if !refused || me.halt.load(Relaxed) {
        return Ok(());
    }
    if again {
        // the other process may have let go since the last quiet refusal: this one's outcome is the verdict
        let (n, sent) = (r.i.as_ref().map_or(0, |x| x.tries), Instant::now());
        let _ = a.cam.send(Cmd::Connect { clock: true });
        if lent || !r.held(me, n, sent) {
            return Ok(());
        }
    }
    Err(format!(
        "{SPLIT}; it hosts them once its own camera is connected"
    ))
}

/// [`claim`] on a blocking thread.
async fn claim_off(me: &Arc<Me>, a: &Attach, f: For) -> Result<(), String> {
    let (me, a) = (me.clone(), a.clone());
    (tokio::task::spawn_blocking(move || claim(&me, &a, f)).await).unwrap_or(Ok(()))
}

/// While split: whether the window waits for its own camera before it binds, as nobody hosts at its endpoint, a
/// headless host without the camera does there (the camera another process's: no yield for nothing) or a host there
/// did not answer within `endpoint::SEEN` (a slow one, looked at again: a yield asked now would make an idle one let go
/// of its agents for nothing); not when a host there holds the camera, is a window's or cannot say (asked as at first:
/// the yield makes a headless one let go of the camera, a window refuses), nor when the look fails (the takeover says
/// why).
async fn looks(me: &Arc<Me>, ep: &std::path::Path) -> bool {
    let (p, halt) = (ep.to_path_buf(), me.halt.clone());
    let s = tokio::task::spawn_blocking(move || endpoint::seen(&p, &halt)).await;
    matches!(
        s,
        Ok(Ok(Seen::Nobody
            | Seen::Silent
            | Seen::Host {
                window: false,
                camera: false
            }))
    )
}

/// While split: whether the window's camera comes on within `w` (the user's Connect, a replug's auto-connect: the
/// window tries no claim of its own on a camera another process holds), read from a copy of its worker's reports; not
/// when told to ask again meanwhile ([`Hosting::retry`]) nor once the end began.
async fn comes_on(me: &Arc<Me>, a: &Attach, w: Duration) -> bool {
    let gone = Arc::new(AtomicBool::new(false));
    let (me2, cam, g) = (me.clone(), a.cam.clone(), gone.clone());
    let t = tokio::task::spawn_blocking(move || {
        let (tx, rx) = mpsc::channel();
        if cam.send(Cmd::Tee(tx)).is_err() {
            return false;
        }
        let mut r = Reports {
            rx,
            i: None,
            at: Instant::now(),
        };
        let end = Instant::now() + w;
        loop {
            let now = Instant::now();
            if now >= end
                || g.load(Relaxed)
                || me2.halt.load(Relaxed)
                || !r.read(&me2, (end - now).min(LOOK))
            {
                return false;
            }
            if r.i.as_ref().is_some_and(|x| x.conn == Link::On) {
                return true;
            }
        }
    });
    let on = tokio::select! {
        on = t => on.unwrap_or(false),
        _ = me.wake.notified() => false,
        _ = me.stop.cancelled() => false,
    };
    gone.store(true, Relaxed);
    on
}

/// The takeover and the start of serving (module doc): asked again while another hosts, every `retry` while a busy
/// host's wait lasts; while another process holds the camera once the window's own connects, its endpoint looked at
/// every [`AGAIN`]; after a failure only when told to. Ended any way but by the end (a panic too), the takeover's
/// deferral is let go of; ended any way, its socket is no longer one nobody reads ([`Unbind`]).
async fn drive(me: Arc<Me>, o: Opts, a: Attach, ep: PathBuf) {
    let _f = Free(&me, &a);
    let _u = Unbind(&me);
    let token = format!("{:016x}{:016x}", crate::job::random(), crate::job::random());
    // the window's own connect went when the host lent the camera; its camera came on after it
    let (mut lent, mut on) = (false, false);
    // the camera was another process's when the window bound last: its own camera waited for (module doc)
    let mut split = false;
    loop {
        if me.stop.is_cancelled() {
            return;
        }
        if split && looks(&me, &ep).await && !comes_on(&me, &a, AGAIN).await {
            continue;
        }
        // its camera connected, or a host of its endpoint to ask: the next bind looks again
        split = false;
        let (p, me2, a2) = (ep.clone(), me.clone(), a.clone());
        let (force, token2) = (me.force.swap(false, Relaxed), token.clone());
        let mut t = tokio::task::spawn_blocking(move || {
            let ask = Ask {
                force,
                want_camera: want(&me2, &a2),
                token: token2,
                stop: me2.halt.clone(),
                bound: Some(me2.bound.clone()),
            };
            endpoint::take(&p, &ask)
        });
        // a takeover longer than any host's answer and end: the window's camera connects on its own meanwhile
        let t = tokio::select! {
            t = &mut t => t,
            _ = tokio::time::sleep(DEFER) => {
                free(&me, &a);
                t.await
            }
        };
        // set just before a bind: its socket is the window's only when bound
        if !matches!(t, Ok(Take::Bound(..))) {
            me.bound.store(false, Release)
        }
        // as read before this ask
        on |= lent && me.info.lock().unwrap().conn == Link::On;
        // none: until told to ask again
        let wait = match t {
            Ok(Take::Bound(l, after)) => {
                if me.stop.is_cancelled() {
                    return;
                }
                // a Take over now pressed while this ask went: nothing left to force (`Me::set` drops it)
                me.set(HostSt::Starting);
                // the backend of a host that ended before it served ended with it
                if let Some(r) = &o.backend.render {
                    let _ = caught(|| r.reopen());
                }
                match Host::attach(o.clone(), a.clone()).await {
                    // kept before anything awaits again: the end finds it, whenever it aborts this task
                    Ok(h) => {
                        {
                            let mut g = me.host.lock().unwrap();
                            // the end began meanwhile and found no host: it ends this one once this task is done
                            if me.stop.is_cancelled() {
                                h.sh.yielding.store(true, Relaxed);
                                *g = Some(h);
                                drop(l);
                                return;
                            }
                            *g = Some(h.clone());
                            // under the host's lock, as `Hosting::pause` and `Hosting::quitting` set them
                            if me.paused.load(Relaxed) {
                                h.pause(true)
                            }
                            if me.quitting.load(Relaxed) {
                                h.quitting(true)
                            }
                        }
                        let c = match on {
                            true => {
                                free(&me, &a);
                                Ok(())
                            }
                            false => claim_off(&me, &a, For::Bound { after }).await,
                        };
                        let (why, ended) = {
                            let mut g = me.host.lock().unwrap();
                            // the end began meanwhile: it ends the host it finds
                            if me.stop.is_cancelled() {
                                drop(l);
                                return;
                            }
                            match c {
                                Ok(()) => {
                                    let x = tokio::spawn(front::accept(h, l, me.stop.clone()));
                                    *me.accept.lock().unwrap() = Some(x);
                                    me.serving.store(true, Relaxed);
                                    *me.said.lock().unwrap() = None;
                                    drop(g);
                                    me.tell();
                                    return;
                                }
                                // never served: the socket goes, then its end, where the window's end finds it
                                Err(why) => {
                                    g.take();
                                    drop(l);
                                    me.bound.store(false, Release);
                                    let (tx, rx) = tokio::sync::oneshot::channel();
                                    let s = tokio::spawn(async move {
                                        h.shutdown().await;
                                        let _ = tx.send(());
                                    });
                                    *me.shut.lock().unwrap() = Some(s);
                                    (why, rx)
                                }
                            }
                        };
                        me.set(HostSt::Client { why });
                        let _ = ended.await;
                        (lent, on, split) = (false, false, true);
                        // its own camera watched at once: the user's Connect hosts it without waiting for a look
                        Some(Duration::ZERO)
                    }
                    // the listener dropped: its socket goes; the host that yielded is not asked again for nothing
                    Err(e) => {
                        drop(l);
                        me.bound.store(false, Release);
                        free(&me, &a);
                        me.set(HostSt::Failed(e));
                        None
                    }
                }
            }
            Ok(Take::Busy(b)) => {
                // the host's wait counts from its answer: the next ask is due `retry` after it, a claim after a lend
                // included (a claim of a whole `retry` and then `retry` used two thirds of the app's wait)
                let at = Instant::now();
                let (r, lend) = (b.retry, b.lent && !lent);
                me.set(HostSt::Waiting { busy: b });
                if lend {
                    lent = true;
                    let _ = claim_off(&me, &a, For::Lent(r)).await;
                }
                Some(r.saturating_sub(at.elapsed()))
            }
            Ok(t @ (Take::Refused { .. } | Take::Old | Take::Silent { .. } | Take::Dropped)) => {
                (lent, on) = (false, false);
                free(&me, &a);
                let why = match t {
                    Take::Refused { why } => why,
                    Take::Old => OLD.into(),
                    Take::Dropped => DROPPED.into(),
                    Take::Silent { yielded: true } => format!(
                        "the x5desk mcp that hosts said it yields but did not end within {} s",
                        POLL.as_secs()
                    ),
                    _ => format!(
                        "the x5desk mcp that hosts did not answer within {} s",
                        ANSWER.as_secs()
                    ),
                };
                me.set(HostSt::Client { why });
                Some(AGAIN)
            }
            Ok(Take::Failed(e)) => {
                if me.stop.is_cancelled() {
                    return;
                }
                free(&me, &a);
                me.set(HostSt::Failed(e.to_string()));
                None
            }
            Err(e) => {
                free(&me, &a);
                me.set(HostSt::Failed(e.to_string()));
                None
            }
        };
        let sleep = async {
            match wait {
                Some(w) => tokio::time::sleep(w).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = sleep => {}
            _ = me.wake.notified() => {}
            _ = me.stop.cancelled() => return,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;

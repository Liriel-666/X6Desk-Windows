//! [`Remote`] (unix): the render backend of a host of x5desk's window, every [`Render`] call handed as one request
//! line to a helper child, `x5desk mcp render-worker` (`worker`: M3's engine in a process of its own, so a GPU fault in
//! agents' work never touches the window's GPU or ends the window). The child starts at the first call that needs it
//! (`check`, `start`, `submit`); `probe`, `wedge` and `trim` go only to a child that runs, `catalog` is the one the
//! caller built in process (no GPU, no file: the tools list at once) and `gpu` reads a snapshot of the child's last
//! report (before any child, or once one ended: `Off`, as a backend not started yet), never waiting. The blocking
//! calls keep their contracts: each waits for its answer (a start under way is halted with the host's `halt`). A run is
//! a mirror the child's state lines update; its cancel is a line. The child writes the `.part` the host reserved: it
//! opens it again by its path and checks its identity.
//!
//! The child ends: a run it had that was not finished reads `Failed("x5desk's GPU worker for agents ended (<signal or
//! exit code>)")` (one already cancelled `Cancelled`), a call waiting for it fails likewise, and the next call that
//! needs a child starts another on M3's restart schedule ([`RETRY`]): at once after a child that worked (it answered a
//! call, and the GPU's start if one was asked), else after 60 s, then every 10 min while children keep ending so. Its
//! idle exit (no run, no request for the host's trim period) is no failure: a call it left unread goes to the next
//! child. Its end is seen at its stdout's end, and apart from it (looked for every 50 ms: another process may hold
//! that pipe open, as a fork elsewhere in the window inherits it).
//!
//! A child whose device was lost (it reads `Dead`, or a probe failed) or one of whose lanes is wedged is retired: no
//! call goes to it any more, the next that needs a child starts another at once (its state `Off` until then; no step
//! of [`RETRY`]: it worked), and it ends (`bury`): lost, its runs not cancelled read failed with the loss at once and
//! it ends now; wedged, once its other runs ended (the stuck one the host settled), killed if it still runs
//! [`WORKER`] after its stdin closed. A lane is wedged only in the child with a run there that a cancel did not end
//! ([`Render::wedge`]); [`Render::epoch`] counts the children and a run's [`Run::epoch`] is its child's, so the
//! host's poller handles each one's loss and a loss stops only that child's runs (one with a wedged lane finishing
//! its others meanwhile goes on). Its runs being in a process of its own ([`Render::isolated`]), a run settled stuck
//! no longer keeps the host from timed recordings (`Shared::wedged` is not set); until it is settled it counts as a
//! render like any other.
//!
//! The child gets its stdio only ([`stdio_only`]): no other descriptor of the window's (its endpoint's listener, a
//! socket pair of its own) stays its past its exec, also one made on another thread just then; what the window
//! inherited at its start ([`inherit`]: an AppImage runtime's keepalive pipe) it keeps, as it always did. From its
//! fork to its exec it holds a copy of each, as any child being started does ([`FORKS`]).
//!
//! Its stderr (driver prints), its start's log lines and what this side says of it (its start, its end) go to the
//! host's log ([`Render::log`], given at the host's start; else the newest start's sink), scrubbed, up to [`STDERR`] of
//! stderr a child. Lines to the child go through a thread of its own, so no caller waits on its pipe (a child that
//! stopped reading). [`Remote::end`] (the host's end) closes every child's stdin and kills each after the bound, their
//! unfinished runs then reading cancelled, and starts none after it until [`Remote::reopen`]; the drop kills and reaps
//! those that still run.

use crate::{
    host::WORKER,
    render::{Adapter, Catalog, GpuInfo, GpuSt, Lane, Plan, Render, Req, Run, RunSt, Start},
    worker::{V, Wid, Wpath, ask},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Write},
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

/// M3's restart schedule (the engine's own for a start that failed before it had a device): a child that ends is
/// started again at the next call at once if it worked (it answered a call, and the GPU's start if one was asked),
/// else not before the first of these, then the second while children keep ending so.
#[cfg(not(test))]
pub const RETRY: [Duration; 2] = [Duration::from_secs(60), Duration::from_secs(600)];
#[cfg(test)]
pub const RETRY: [Duration; 2] = [Duration::from_millis(1500), Duration::from_secs(3)];

/// A child's stderr passed on to the log at most.
pub const STDERR: usize = 64 << 10;

/// Log lines kept while no host or start gives a sink.
const HELD: usize = 64;

/// How long [`Remote::end`] waits for a child it killed to be reaped before its runs read cancelled without that.
const REAP: Duration = Duration::from_secs(2);

/// What a call that needs a child gets after [`Remote::end`] (until [`Remote::reopen`]).
pub const ENDED: &str = "x5desk's GPU worker for agents ended with its host";

// every child of the window's starts so (crate `child`), the worker too: it keeps what the process inherited (an
// AppImage runtime's keepalive pipe and mount dir: a worker that outlives a crashed window keeps the mount), nothing
// else past its exec; until then it holds a copy of every descriptor, as any spawn's does (`FORKS`)
pub use child::{inherit, stdio_only};

/// In this crate's tests every child starts under a shared hold of this ([`spawn`]), and a test that checks that a
/// descriptor it closed is closed everywhere (a socket nobody listens on, the election's lock free) closes it under
/// the hold alone ([`no_forks`]): a child being started holds a copy of every descriptor of the process, close-on-exec
/// or not, from its fork until its exec, which no cleanup shortens; another test's spawn at that moment kept a closed
/// listener connectable and the lock held for that long.
#[cfg(test)]
pub(crate) static FORKS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// `c`'s child started: std's spawn, which returns once it ran its exec (in this crate's tests under [`FORKS`]).
pub(crate) fn spawn(c: &mut Command) -> std::io::Result<Child> {
    #[cfg(test)]
    let _f = FORKS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    c.spawn()
}

/// No child of this process starting while it lives, none between its fork and its exec ([`FORKS`]).
#[cfg(test)]
pub(crate) fn no_forks() -> std::sync::RwLockWriteGuard<'static, ()> {
    FORKS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What a run of a child that ended reads, and a call waiting for it: why.
pub fn ended(why: &str) -> String {
    format!("x5desk's GPU worker for agents ended ({why})")
}

/// What a run of a child whose device was lost reads (the host's own words for a lost device).
fn lost(why: &str) -> String {
    format!("the GPU device was lost ({why})")
}

/// How long a child that exited is given for its reader to take the lines it left before it is told ended anyway. Its
/// reader ends once it read the pipe empty, whoever else holds it ([`Gated`]); this bounds only a reader held up in a
/// line's handling, which a loaded machine can hold up for a second (its `bye`, read late, made an idle exit a failed
/// call when this was 500 ms).
const DRAIN: Duration = Duration::from_secs(5);

/// An exit as [`ended`] says it: `signal 9, SIGKILL`, `exit code 3`.
fn exit(s: ExitStatus) -> String {
    match (s.signal(), s.code()) {
        (Some(n), _) => {
            let name = match n {
                libc::SIGKILL => ", SIGKILL",
                libc::SIGSEGV => ", SIGSEGV",
                libc::SIGABRT => ", SIGABRT",
                libc::SIGBUS => ", SIGBUS",
                libc::SIGTERM => ", SIGTERM",
                libc::SIGINT => ", SIGINT",
                _ => "",
            };
            format!("signal {n}{name}")
        }
        (_, Some(c)) => format!("exit code {c}"),
        _ => "no status".into(),
    }
}

/// Why a call came to nothing.
enum Fail {
    /// the worker's own answer, or no worker to ask (why)
    Said(String),
    /// the worker ended before it answered; `idle`: by its idle exit, or it was retired before the call went (the
    /// call was never read: ask the next)
    Ended { why: String, idle: bool },
}

impl From<Fail> for String {
    fn from(f: Fail) -> String {
        match f {
            Fail::Said(w) | Fail::Ended { why: w, .. } => w,
        }
    }
}

/// The log sink (the host's, [`Render::log`], or the newest start's), and the lines while there is none.
#[derive(Default)]
struct Sink {
    f: Option<Arc<dyn Fn(String) + Send + Sync>>,
    held: VecDeque<String>,
}

/// A run of a child: the state its lines said last (a last state, once set, never written over).
struct Mirror {
    st: Mutex<RunSt>,
    /// a cancel came: the child's end reads cancelled
    cut: AtomicBool,
    id: u64,
    lane: Lane,
    kid: Weak<Kid>,
    /// its child's number ([`Kid::n`])
    dev: u64,
}

impl Mirror {
    /// Its cancel line to child `k`, unless it ended.
    fn stop(&self, k: &Kid) {
        if !fin(&self.st.lock().unwrap()) {
            let id = k.next.fetch_add(1, Relaxed);
            k.write(&ask(id, "cancel", json!({ "run": self.id })));
        }
    }

    /// Whether it is a run a cancel came for that has not ended (the host settles such a one stuck).
    fn stuck(&self) -> bool {
        self.cut.load(Relaxed) && !fin(&self.st.lock().unwrap())
    }
}

impl Run for Mirror {
    fn state(&self) -> RunSt {
        self.st.lock().unwrap().clone()
    }

    fn cancel(&self) {
        self.cut.store(true, Relaxed);
        if let Some(k) = self.kid.upgrade() {
            self.stop(&k);
            // a retired child's last run cancelled: it ends
            bury(&k)
        }
    }

    fn epoch(&self) -> u64 {
        self.dev
    }
}

/// Whether a run's state is its last.
fn fin(s: &RunSt) -> bool {
    !matches!(s, RunSt::Queued | RunSt::Running { .. })
}

/// A running child: its process, its stdin's feed ([`feed`]), the calls waiting for an answer, its runs.
struct Kid {
    pid: u32,
    /// which child it is, from 1 ([`Render::epoch`] while it is the newest; its runs' [`Run::epoch`])
    n: u64,
    proc: Mutex<Child>,
    /// none: its stdin closed (once the lines before went)
    tx: Mutex<Option<mpsc::Sender<String>>>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Result<Value, Fail>>>>,
    runs: Mutex<HashMap<u64, Arc<Mirror>>>,
    next: AtomicU64,
    /// it answered a call (a child that dies at once never does)
    worked: AtomicBool,
    /// a start of its GPU asked and not answered (a child that crashes there did not work)
    starting: AtomicBool,
    /// its GPU started (a start answered)
    started: AtomicBool,
    /// it said it ends, idle
    idle: AtomicBool,
    /// ended on purpose ([`Remote::end`], the drop): no failure (its runs read cancelled), the schedule not stepped
    told: AtomicBool,
    /// retired ([`retire`]): its device lost or a lane wedged; no call goes to it, it ends once done ([`bury`])
    retired: AtomicBool,
    /// retired as its device was lost: why (its runs fail with it)
    lost: Mutex<Option<String>>,
    /// its stdin closed by [`bury`]
    buried: AtomicBool,
    /// another version of the protocol on its stdout: why it ended
    proto: Mutex<Option<String>>,
    /// its reader saw its stdout's end ([`watch`] leaves the rest to it)
    eof: AtomicBool,
    /// [`watch`] saw it exit: its reader ends once it read the pipe empty ([`Gated`])
    exited: AtomicBool,
    /// its end told ([`over`], once)
    over: AtomicBool,
    /// why it ended, once it did (`done` set after its runs and calls were told)
    end: Mutex<Option<String>>,
    done: (Mutex<bool>, Condvar),
    /// its stderr passed on so far, and left out
    err: Mutex<(usize, usize)>,
}

impl Kid {
    /// A line to the child, never waiting (a child gone: its end tells the calls).
    fn write(&self, l: &str) {
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(format!("{l}\n"));
        }
    }

    /// Whether it worked ([`RETRY`]).
    fn worked(&self) -> bool {
        self.worked.load(Relaxed) && !self.starting.load(Relaxed)
    }

    /// Whether no call goes to it: it ended, ends (idle, on purpose) or was retired.
    fn gone(&self) -> bool {
        self.end.lock().unwrap().is_some()
            || self.idle.load(Relaxed)
            || self.told.load(Relaxed)
            || self.retired.load(Relaxed)
    }

    /// Waits up to `d` for its end to be handled; whether it was.
    fn wait(&self, d: Duration) -> bool {
        let (m, cv) = &self.done;
        let g = m.lock().unwrap();
        *cv.wait_timeout_while(g, d, |d| !*d).unwrap().0
    }
}

/// The child slot, the retired children still running, and the restart schedule.
#[derive(Default)]
struct Slot {
    kid: Option<Arc<Kid>>,
    old: Vec<Arc<Kid>>,
    /// children started so far ([`Render::epoch`])
    epoch: u64,
    /// children in a row that ended without working ([`RETRY`])
    quick: usize,
    /// none started before then, and why
    wait: Option<(Instant, String)>,
    /// [`Remote::end`] came: none started until [`Remote::reopen`]
    ended: bool,
}

impl Slot {
    /// Whether `k` is the child calls go to.
    fn is(&self, k: &Kid) -> bool {
        self.kid.as_ref().is_some_and(|x| std::ptr::eq(&**x, k))
    }

    /// Every child still running (the slot's and the retired ones), taken out.
    fn all(&mut self) -> Vec<Arc<Kid>> {
        let mut v = std::mem::take(&mut self.old);
        v.extend(self.kid.take());
        v
    }
}

/// What `Remote` and its children's threads share.
struct Me {
    slot: Mutex<Slot>,
    /// the GPU's state the live child reported last, and when
    gpu: Mutex<Option<(GpuSt, Instant)>>,
    sink: Mutex<Sink>,
    /// the newest start's `cubecl` and whether its self-test runs in a child: a new child's start before a submit
    last: Mutex<Option<(Option<PathBuf>, bool)>>,
}

impl Me {
    /// The log's sink from now on (none: lines held for the next), the lines held meanwhile to it first.
    fn sink(&self, f: Option<Arc<dyn Fn(String) + Send + Sync>>) {
        let mut s = self.sink.lock().unwrap();
        s.f = f;
        if let Some(f) = s.f.clone() {
            for l in s.held.drain(..) {
                f(l)
            }
        }
    }

    /// A line for the log: to the sink, else held for the next.
    fn say(&self, l: String) {
        let f = {
            let mut s = self.sink.lock().unwrap();
            match &s.f {
                Some(f) => f.clone(),
                None => {
                    if s.held.len() >= HELD {
                        s.held.pop_front();
                    }
                    s.held.push_back(l);
                    return;
                }
            }
        };
        f(l)
    }
}

/// The render backend over `x5desk mcp render-worker` (module doc).
pub struct Remote {
    cat: Catalog,
    cmd: Box<dyn Fn() -> Command + Send + Sync>,
    me: Arc<Me>,
}

impl Remote {
    /// A backend whose tools list `cat` (built in process from the app's tables) and whose child is `cmd()` (`<exe>
    /// mcp render-worker`; its stdio, working dir and kill are this one's), started at the first call that needs it.
    pub fn new(cat: Catalog, cmd: impl Fn() -> Command + Send + Sync + 'static) -> Remote {
        Remote {
            cat,
            cmd: Box::new(cmd),
            me: Arc::new(Me {
                slot: Mutex::default(),
                gpu: Mutex::default(),
                sink: Mutex::default(),
                last: Mutex::default(),
            }),
        }
    }

    /// The running child's process id.
    pub fn pid(&self) -> Option<u32> {
        let s = self.me.slot.lock().unwrap();
        s.kid.as_ref().filter(|k| !k.gone()).map(|k| k.pid)
    }

    /// The running child (`spawn`: started if none runs, on the schedule, not after [`Remote::end`]).
    fn kid(&self, spawn: bool) -> Result<Option<Arc<Kid>>, Fail> {
        let mut s = self.me.slot.lock().unwrap();
        if let Some(k) = s.kid.as_ref().filter(|k| !k.gone()) {
            return Ok(Some(k.clone()));
        }
        if !spawn {
            return Ok(None);
        }
        if s.ended {
            return Err(Fail::Said(ENDED.into()));
        }
        if let Some((t, why)) = &s.wait {
            let left = t.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Err(Fail::Said(format!(
                    "{why}; started again in {} s",
                    left.as_secs().max(1)
                )));
            }
        }
        let mut c = (self.cmd)();
        c.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(std::env::temp_dir());
        let mut p = match self::spawn(stdio_only(&mut c)) {
            Ok(p) => p,
            Err(e) => {
                let why = format!("x5desk's GPU worker for agents did not start: {e}");
                step(&mut s, false, &why);
                return Err(Fail::Said(why));
            }
        };
        let (stdin, out, err) = (p.stdin.take(), p.stdout.take(), p.stderr.take());
        let (tx, rx) = mpsc::channel::<String>();
        let k = Arc::new(Kid {
            pid: p.id(),
            n: s.epoch + 1,
            proc: Mutex::new(p),
            tx: Mutex::new(Some(tx)),
            pending: Mutex::default(),
            runs: Mutex::default(),
            next: AtomicU64::new(1),
            worked: AtomicBool::new(false),
            starting: AtomicBool::new(false),
            started: AtomicBool::new(false),
            idle: AtomicBool::new(false),
            told: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            lost: Mutex::default(),
            buried: AtomicBool::new(false),
            proto: Mutex::default(),
            eof: AtomicBool::new(false),
            exited: AtomicBool::new(false),
            over: AtomicBool::new(false),
            end: Mutex::default(),
            done: (Mutex::new(false), Condvar::new()),
            err: Mutex::default(),
        });
        // the slot still locked: a child that ends at once is let go of only once it is in it
        let (me, k2) = (Arc::downgrade(&self.me), k.clone());
        let r = (std::thread::Builder::new().name("x5-remote-in".into()))
            .spawn(move || stdin.map(|i| feed(rx, i)))
            .and_then(|_| {
                (std::thread::Builder::new().name("x5-remote-out".into()))
                    .spawn(move || read(me, k2, out))
            });
        if let Err(e) = r {
            // nothing would feed it or read its answers
            drop(k.tx.lock().unwrap().take());
            let mut p = k.proc.lock().unwrap();
            let _ = p.kill();
            let _ = p.wait();
            return Err(Fail::Said(format!(
                "x5desk's GPU worker for agents: no thread for its pipes: {e}"
            )));
        }
        let (me, k2) = (Arc::downgrade(&self.me), k.clone());
        let _ = std::thread::Builder::new()
            .name("x5-remote-err".into())
            .spawn(move || errs(me, k2, err));
        let (me, k2) = (Arc::downgrade(&self.me), k.clone());
        let _ = std::thread::Builder::new()
            .name("x5-remote-wait".into())
            .spawn(move || watch(me, k2));
        *self.me.gpu.lock().unwrap() = None;
        s.kid = Some(k.clone());
        s.epoch = k.n;
        drop(s);
        let pid = k.pid;
        self.me.say(format!(
            "x5desk's GPU worker for agents started (pid {pid})"
        ));
        Ok(Some(k))
    }

    /// Call `call` with `args` on child `k` (`pre`: given the request's id before the line goes); its answer. A start
    /// watches `halt` and passes it on.
    fn on(
        &self,
        k: &Arc<Kid>,
        call: &str,
        args: Value,
        pre: impl FnOnce(u64),
        halt: Option<&AtomicBool>,
    ) -> Result<Value, Fail> {
        let id = k.next.fetch_add(1, Relaxed);
        let (tx, rx) = mpsc::channel();
        {
            let mut p = k.pending.lock().unwrap();
            // ended meanwhile: its end told the calls it had
            if let Some(w) = &*k.end.lock().unwrap() {
                return Err(Fail::Ended {
                    why: w.clone(),
                    idle: k.idle.load(Relaxed),
                });
            }
            // retired meanwhile: never sent, the next child asked ([`bury`] looks at the calls under this lock)
            if k.retired.load(Relaxed) {
                return Err(Fail::Ended {
                    why: ended("retired"),
                    idle: true,
                });
            }
            p.insert(id, tx);
        }
        pre(id);
        k.write(&ask(id, call, args));
        let mut halted = false;
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(r) => return r,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !halted && halt.is_some_and(|h| h.load(Relaxed)) {
                        halted = true;
                        let h = k.next.fetch_add(1, Relaxed);
                        k.write(&ask(h, "halt", json!({})));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Fail::Ended {
                        why: ended("no answer"),
                        idle: false,
                    });
                }
            }
        }
    }

    /// Call `call` on the running child (started if none runs); one its idle exit left unread goes to the next.
    fn call(&self, call: &str, args: Value, halt: Option<&AtomicBool>) -> Result<Value, Fail> {
        loop {
            let k = self.kid(true)?.expect("spawned");
            match self.on(&k, call, args.clone(), |_| {}, halt) {
                Err(Fail::Ended { idle: true, .. }) => continue,
                r => return r,
            }
        }
    }

    /// Child `k`'s GPU started, with the newest start's options (a child started since: for a submit).
    fn started(&self, k: &Arc<Kid>) -> Result<(), Fail> {
        if k.started.load(Relaxed) {
            return Ok(());
        }
        let Some((cubecl, child)) = self.me.last.lock().unwrap().clone() else {
            return Err(Fail::Said("the GPU is not up".into()));
        };
        let a = start_args(&cubecl, child);
        k.starting.store(true, Relaxed);
        let r = self.on(k, "start", a, |_| {}, None);
        k.starting.store(false, Relaxed);
        r?;
        k.started.store(true, Relaxed);
        Ok(())
    }

    /// The host's end (or the window's): each running child's stdin closed (the slot's and the retired ones: their runs
    /// cancelled, each ends within its own bound, `worker::EOF`, saying what they reached), killed if it still runs
    /// after `bound`, reaped; their unfinished runs read cancelled (their `.part`s left as a crash leaves them), their
    /// waiting calls fail. Blocks up to `bound` and [`REAP`] (a killed child not reaped by then, a teardown hanging in
    /// the driver: its runs and calls told without it). No call starts a child after it ([`ENDED`]: a straggler of
    /// the host that ends) until [`Remote::reopen`].
    pub fn end(&self, bound: Duration) {
        let ks = {
            let mut s = self.me.slot.lock().unwrap();
            s.ended = true;
            s.all()
        };
        let t = Instant::now() + bound;
        for k in &ks {
            k.told.store(true, Relaxed);
            // the feed closes stdin once the lines before went: one stuck on a child that stopped reading ends at the
            // kill
            drop(k.tx.lock().unwrap().take());
        }
        let mut killed = vec![];
        for k in ks {
            if !k.wait(t.saturating_duration_since(Instant::now())) {
                // reaped already (its status kept): nothing sent
                let _ = k.proc.lock().unwrap().kill();
                killed.push(k)
            }
        }
        let t = Instant::now() + REAP;
        for k in killed {
            if !k.wait(t.saturating_duration_since(Instant::now())) {
                settle(&k, &ended("killed, not reaped yet"));
            }
        }
    }

    /// Children start again after [`Remote::end`]: for the next host this backend is handed to (or make a Remote per
    /// host).
    pub fn reopen(&self) {
        self.me.slot.lock().unwrap().ended = false
    }
}

/// The schedule after a child ended (`worked`: [`Kid::worked`]), `why` it did: the next at once after one that worked,
/// else not before `RETRY[0]`, then `RETRY[1]` while they keep ending so.
fn step(s: &mut Slot, worked: bool, why: &str) {
    if worked {
        (s.quick, s.wait) = (0, None);
        return;
    }
    s.quick += 1;
    let why = match s.quick {
        1 => why.to_string(),
        n => format!("{why}, {n} times in a row"),
    };
    s.wait = Some((Instant::now() + RETRY[(s.quick - 1).min(1)], why));
}

/// Why a child is retired.
enum Retire {
    /// its device was lost (why)
    Lost(String),
    /// these lanes of it are wedged
    Wedged(Vec<Lane>),
}

/// Child `k` retired (its device lost, a lane of it wedged): no call goes to it from now on and the next that needs a
/// child starts another at once (the schedule left as it is: it worked); said once (and once more when a wedged one
/// then loses its device); it ends once done ([`bury`]). One that ended or ends anyway is left alone.
fn retire(me: &Me, k: &Arc<Kid>, why: Retire) {
    let first = {
        let mut s = me.slot.lock().unwrap();
        if k.told.load(Relaxed) || k.idle.load(Relaxed) || k.end.lock().unwrap().is_some() {
            return;
        }
        if s.is(k) {
            s.kid = None;
            *me.gpu.lock().unwrap() = None;
            s.old.push(k.clone());
        }
        !k.retired.swap(true, Relaxed)
    };
    let said = match why {
        Retire::Lost(w) => {
            let mut l = k.lost.lock().unwrap();
            let fresh = l.is_none();
            l.get_or_insert_with(|| w.clone());
            fresh.then(|| {
                format!(
                    "x5desk's GPU worker for agents lost its device ({w}): it ends, the next GPU call starts \
                     another"
                )
            })
        }
        Retire::Wedged(v) => first.then(|| {
            let n: Vec<&str> = v.iter().map(|l| l.name()).collect();
            format!(
                "x5desk's GPU worker for agents has a stuck lane ({}): it ends once its other renders did, the next \
                 GPU call starts another",
                n.join(", ")
            )
        }),
    };
    if let Some(l) = said {
        me.say(l)
    }
    bury(k)
}

/// A retired child ended once nothing of it is left: its device lost, its runs no cancel came for read failed with the
/// loss (their cancels sent); then, with no call waiting for an answer and every run of it ended or cancelled (a stuck
/// one the host settled), its stdin closed (it ends within `worker::EOF`), killed if it still runs [`WORKER`] later.
/// Looked at again whenever one of these changes.
fn bury(k: &Arc<Kid>) {
    if !k.retired.load(Relaxed) || k.buried.load(Relaxed) {
        return;
    }
    let lost_why = k.lost.lock().unwrap().clone();
    if let Some(w) = lost_why {
        let runs: Vec<Arc<Mirror>> = k.runs.lock().unwrap().values().cloned().collect();
        for m in runs.iter().filter(|m| !m.cut.load(Relaxed)) {
            m.stop(k);
            let mut st = m.st.lock().unwrap();
            if !fin(&st) {
                *st = RunSt::Failed(lost(&w))
            }
            drop(st);
            k.runs.lock().unwrap().remove(&m.id);
        }
    }
    {
        // under the calls' lock: one sent now finds it retired (`Remote::on`), one sent before keeps it
        let p = k.pending.lock().unwrap();
        let busy = !p.is_empty()
            || (k.runs.lock().unwrap().values())
                .any(|m| !m.cut.load(Relaxed) && !fin(&m.st.lock().unwrap()));
        if busy || k.buried.swap(true, Relaxed) {
            return;
        }
    }
    drop(k.tx.lock().unwrap().take());
    let k = k.clone();
    let _ = std::thread::Builder::new()
        .name("x5-remote-bury".into())
        .spawn(move || {
            if !k.wait(WORKER) {
                // reaped already (its status kept): nothing sent
                let _ = k.proc.lock().unwrap().kill();
            }
        });
}

/// A start's arguments: its cache dir as [`Wpath`] (one that is not UTF-8 too) and whether its self-test runs in a
/// child.
fn start_args(cubecl: &Option<PathBuf>, child: bool) -> Value {
    json!({ "cubecl": cubecl.as_deref().map(Wpath::from), "child": child })
}

/// `v` as a request's argument (a path that is not UTF-8 in it: refused, never a panic).
fn arg(v: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| format!("x5desk's GPU worker for agents: the request: {e}"))
}

/// Child stdin `i`'s writer: the lines in the order they came, so no caller waits on the pipe; closed once the
/// senders went ([`Remote::end`], the child's end) or a write failed (the child gone).
fn feed(rx: mpsc::Receiver<String>, mut i: ChildStdin) {
    for l in rx {
        if i.write_all(l.as_bytes()).and_then(|_| i.flush()).is_err() {
            return;
        }
    }
}

/// Child `k`'s stdout: the answers to their calls, the runs' states into their mirrors, the GPU's state, the log
/// lines; anything else to the log. At its end (or once it read what an exited child left, [`Gated`]) the process
/// reaped and everything it had told ([`over`]).
fn read(me: Weak<Me>, k: Arc<Kid>, out: Option<std::process::ChildStdout>) {
    if let Some(o) = out {
        let g = Gated { o, k: &k };
        for l in BufReader::new(g).split(b'\n').map_while(Result::ok) {
            let l = String::from_utf8_lossy(&l);
            let l = l.trim();
            if l.is_empty() {
                continue;
            }
            let Some(me) = me.upgrade() else { break };
            let v: Value = match serde_json::from_str(l) {
                Ok(v @ Value::Object(_)) => v,
                // not the protocol's (a test harness's line): said, not taken
                _ => {
                    me.say(format!("x5desk's GPU worker on stdout: {l:.300}"));
                    continue;
                }
            };
            if v["v"] != V {
                let why = format!(
                    "x5desk's GPU worker for agents speaks version {} of its protocol, this x5desk {V}",
                    v["v"]
                );
                me.say(why.clone());
                *k.proto.lock().unwrap() = Some(why);
                let _ = k.proc.lock().unwrap().kill();
                break;
            }
            line(&me, &k, v);
        }
    }
    k.eof.store(true, Relaxed);
    // stdout closed: the process ends (one that keeps running without it is killed after 1 s); the lock let go of
    // between looks, also after the kill, so an end or a drop kills meanwhile and none waits on a teardown that hangs
    let (t, mut killed) = (Instant::now(), false);
    let st = loop {
        let r = k.proc.lock().unwrap().try_wait();
        match r {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {
                if !killed && t.elapsed() >= Duration::from_secs(1) {
                    killed = true;
                    let _ = k.proc.lock().unwrap().kill();
                }
                std::thread::sleep(Duration::from_millis(if killed { 50 } else { 10 }))
            }
            Err(_) => break None,
        }
    };
    over(me, &k, why_ended(&k, st))
}

/// Why child `k` ended, by its status (none: unknown) unless it spoke another version.
fn why_ended(k: &Kid, st: Option<ExitStatus>) -> String {
    let p = k.proto.lock().unwrap().clone();
    p.unwrap_or_else(|| ended(&st.map_or("no status".into(), exit)))
}

/// A child's stdout as its reader reads it: once [`watch`] saw the child exit, the pipe read empty is its end, though
/// another process still holds it open (everything the child wrote was in it before its exit could be seen). So the
/// reader has handled each line the child left, an idle exit's `bye` too, before it tells the child's end; a wait of
/// [`watch`]'s for that is no race with a reader held up meanwhile.
struct Gated<'a> {
    o: std::process::ChildStdout,
    k: &'a Kid,
}

impl std::io::Read for Gated<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        use std::os::fd::AsRawFd;
        loop {
            // read before the look at the pipe: set, the child's last bytes are in it
            let exited = self.k.exited.load(Relaxed);
            let mut p = libc::pollfd {
                fd: self.o.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: poll(2) on one pollfd of ours, naming the pipe this reader owns
            match unsafe { libc::poll(&mut p, 1, if exited { 0 } else { 50 }) } {
                n if n > 0 => return std::io::Read::read(&mut self.o, b),
                0 if exited => return Ok(0),
                0 => {}
                _ => {
                    let e = std::io::Error::last_os_error();
                    if e.kind() != std::io::ErrorKind::Interrupted {
                        return Err(e);
                    }
                }
            }
        }
    }
}

/// Child `k`'s end looked for apart from its stdout, every 50 ms until its reader sees that end: another process may
/// hold the pipe open (a fork elsewhere in the window inherits it before it is marked close-on-exec, a grandchild),
/// so once it exited its reader ends when it read the pipe empty ([`Gated`]) and tells what it had ([`over`]); this
/// tells it after [`DRAIN`] should the reader not get there.
fn watch(me: Weak<Me>, k: Arc<Kid>) {
    let st = loop {
        std::thread::sleep(Duration::from_millis(50));
        if k.eof.load(Relaxed) || k.over.load(Relaxed) {
            return;
        }
        let r = k.proc.lock().unwrap().try_wait();
        match r {
            Ok(None) => {}
            Ok(Some(s)) => break Some(s),
            // no child to wait for (reaped elsewhere): gone
            Err(_) => break None,
        }
    };
    k.exited.store(true, Relaxed);
    let t = Instant::now() + DRAIN;
    while !k.eof.load(Relaxed) && Instant::now() < t {
        std::thread::sleep(Duration::from_millis(10))
    }
    // its reader at its stdout's end does the rest
    if !k.eof.load(Relaxed) {
        over(me, &k, why_ended(&k, st))
    }
}

/// One line of child `k`'s.
fn line(me: &Me, k: &Arc<Kid>, v: Value) {
    if let Some(id) = v["id"].as_u64() {
        let r = match (v.get("ok"), v["err"].as_str()) {
            (Some(x), _) => {
                k.worked.store(true, Relaxed);
                Ok(x.clone())
            }
            (_, Some(e)) => Err(Fail::Said(e.into())),
            _ => Err(Fail::Said(format!("x5desk's GPU worker's answer: {v}"))),
        };
        let tx = k.pending.lock().unwrap().remove(&id);
        if let Some(tx) = tx {
            let _ = tx.send(r);
        }
        bury(k)
    } else if let (Some(id), Some(st)) = (v["run"].as_u64(), v.get("st")) {
        let st: RunSt = match serde_json::from_value(st.clone()) {
            Ok(s) => s,
            Err(e) => RunSt::Failed(format!("x5desk's GPU worker's run state: {e}")),
        };
        let last = fin(&st);
        {
            let mut runs = k.runs.lock().unwrap();
            if let Some(m) = runs.get(&id) {
                // a last state stays: `bury` sets one before it takes the mirror out, and a line read meanwhile
                // would leave it running for good (its later lines found no mirror)
                let mut s = m.st.lock().unwrap();
                if !fin(&s) {
                    *s = st
                }
                drop(s);
                if last {
                    runs.remove(&id);
                }
            }
        }
        if last {
            bury(k)
        }
    } else if let Some(g) = v.get("gpu") {
        match serde_json::from_value::<GpuSt>(g.clone()) {
            // lost, or a lane wedged: retired, its state never the host's
            Ok(GpuSt::Dead(w)) => retire(me, k, Retire::Lost(w)),
            Ok(GpuSt::Ready(i)) if !i.wedged.is_empty() => retire(me, k, Retire::Wedged(i.wedged)),
            Ok(g) => {
                // a retired child's no longer
                let s = me.slot.lock().unwrap();
                if s.is(k) {
                    *me.gpu.lock().unwrap() = Some((g, Instant::now()))
                }
            }
            Err(e) => me.say(format!("x5desk's GPU worker's GPU state: {e}")),
        }
    } else if let Some(l) = v["log"].as_str() {
        me.say(l.into())
    } else if v.get("bye").is_some() {
        k.idle.store(true, Relaxed)
    } else {
        me.say(format!("x5desk's GPU worker said {v:.300}"))
    }
}

/// Child `k`'s end (`why`) told to what it had: its unfinished runs read cancelled when a cancel came for them or it
/// was ended on purpose ([`Remote::end`] after the host's sweep, the drop), else failed with why; the calls waiting for
/// it fail. Its end marked first (a call after it is refused); a second time finds nothing. The runs it had.
fn settle(k: &Kid, why: &str) -> Vec<Arc<Mirror>> {
    let (idle, told) = (k.idle.load(Relaxed), k.told.load(Relaxed));
    k.end.lock().unwrap().get_or_insert_with(|| why.into());
    let runs: Vec<Arc<Mirror>> = k.runs.lock().unwrap().drain().map(|x| x.1).collect();
    for m in &runs {
        let mut st = m.st.lock().unwrap();
        if !fin(&st) {
            *st = match m.cut.load(Relaxed) || told {
                true => RunSt::Cancelled,
                false => RunSt::Failed(why.into()),
            }
        }
    }
    let calls: Vec<_> = k.pending.lock().unwrap().drain().map(|x| x.1).collect();
    for tx in calls {
        let _ = tx.send(Err(Fail::Ended {
            why: why.into(),
            idle,
        }));
    }
    runs
}

/// Child `k` ended (`why`; its reader or [`watch`], whichever comes first): the slot freed and the schedule stepped
/// (not for an idle exit, one on purpose or a retired one) with its end marked, so a call it wakes finds the wait;
/// then what it had told ([`settle`]); said once.
fn over(me: Weak<Me>, k: &Arc<Kid>, why: String) {
    if k.over.swap(true, Relaxed) {
        return;
    }
    let (idle, told, retired) = (
        k.idle.load(Relaxed),
        k.told.load(Relaxed),
        k.retired.load(Relaxed),
    );
    let me = me.upgrade();
    {
        let s = me.as_ref().map(|m| m.slot.lock().unwrap());
        *k.end.lock().unwrap() = Some(why.clone());
        drop(k.tx.lock().unwrap().take());
        if let (Some(me), Some(mut s)) = (&me, s) {
            if s.is(k) {
                s.kid = None;
                *me.gpu.lock().unwrap() = None;
            }
            s.old.retain(|x| !Arc::ptr_eq(x, k));
            match (idle || told, retired) {
                // a newer child's schedule is its own
                (_, true) => {}
                (true, _) => (s.quick, s.wait) = (0, None),
                _ => step(&mut s, k.worked(), &why),
            }
        }
    }
    let runs = settle(k, &why);
    if let Some(me) = me {
        let more = k.err.lock().unwrap().1;
        if more > 0 {
            me.say(format!(
                "x5desk's GPU worker for agents: {more} bytes more of its stderr left out"
            ))
        }
        let n = runs.iter().filter(|m| !m.cut.load(Relaxed)).count();
        match (idle, told, retired && n == 0) {
            (true, _, _) => me.say(
                "x5desk's GPU worker for agents ended, idle (the next GPU call starts it again)"
                    .into(),
            ),
            (_, true, _) => {}
            (_, _, true) => me.say(format!("{why}: another took its place")),
            _ => {
                let w = match n {
                    0 => String::new(),
                    1 => ": a render of it failed".into(),
                    n => format!(": {n} renders of it failed"),
                };
                me.say(format!("{why}{w}; the window's GPU is untouched"))
            }
        }
    }
    let (m, cv) = &k.done;
    *m.lock().unwrap() = true;
    cv.notify_all()
}

/// Child `k`'s stderr into the log, [`STDERR`] at most (the rest counted).
fn errs(me: Weak<Me>, k: Arc<Kid>, err: Option<std::process::ChildStderr>) {
    let Some(e) = err else { return };
    for l in BufReader::new(e).split(b'\n').map_while(Result::ok) {
        let mut n = k.err.lock().unwrap();
        if n.0 + l.len() > STDERR {
            n.1 += l.len() + 1;
            continue;
        }
        n.0 += l.len() + 1;
        drop(n);
        if let Some(me) = me.upgrade() {
            me.say(format!("render-worker: {}", String::from_utf8_lossy(&l)))
        }
    }
}

impl Render for Remote {
    fn catalog(&self) -> Catalog {
        self.cat.clone()
    }

    fn check(&self, r: &Req) -> Result<Plan, String> {
        let v = self.call("check", json!({ "req": arg(r)? }), None)?;
        serde_json::from_value(v).map_err(|e| format!("x5desk's GPU worker's plan: {e}"))
    }

    fn start(&self, s: &Start) -> Result<GpuInfo, String> {
        // halted before it began (the host's sweep): no child for it
        if s.halt.load(Relaxed) {
            return Err("the GPU's start halted: the host ends".into());
        }
        self.me.sink(Some(s.log.clone()));
        *self.me.last.lock().unwrap() = Some((s.cubecl.clone(), s.child.is_some()));
        let a = start_args(&s.cubecl, s.child.is_some());
        loop {
            let k = self.kid(true)?.expect("spawned");
            k.starting.store(true, Relaxed);
            let r = self.on(&k, "start", a.clone(), |_| {}, Some(&s.halt));
            k.starting.store(false, Relaxed);
            match r {
                Err(Fail::Ended { idle: true, .. }) => continue,
                Err(f) => return Err(f.into()),
                Ok(v) => {
                    k.started.store(true, Relaxed);
                    return serde_json::from_value(v)
                        .map_err(|e| format!("x5desk's GPU worker's GPU info: {e}"));
                }
            }
        }
    }

    fn gpu(&self) -> GpuSt {
        let s = self.me.slot.lock().unwrap();
        if let Some((t, why)) = &s.wait {
            let left = t.saturating_duration_since(Instant::now());
            if !left.is_zero() && s.kid.as_ref().is_none_or(|k| k.gone()) {
                return GpuSt::Failed {
                    why: why.clone(),
                    step: None,
                    retry_in: Some(left),
                };
            }
        }
        if s.kid.as_ref().is_none_or(|k| k.gone()) {
            return GpuSt::Off;
        }
        match self.me.gpu.lock().unwrap().clone() {
            None => GpuSt::Off,
            Some((
                GpuSt::Failed {
                    why,
                    step,
                    retry_in,
                },
                at,
            )) => GpuSt::Failed {
                why,
                step,
                retry_in: retry_in.map(|d| d.saturating_sub(at.elapsed())),
            },
            Some((g, _)) => g,
        }
    }

    fn selftest(&self, _: &[Adapter], _: &dyn Fn(&Adapter)) -> Result<GpuInfo, (u8, String)> {
        Err((
            1,
            "x5desk's GPU worker for agents runs its self-test in a gpu-check child of its own"
                .into(),
        ))
    }

    fn probe(&self) -> Result<(), String> {
        // no child, or none with a device: nothing to lose (a child that ended is no lost device, nor a retired one's
        // device the next child's)
        let k = match self.kid(false) {
            Ok(Some(k)) if k.started.load(Relaxed) => k,
            _ => return Ok(()),
        };
        match self.on(&k, "probe", json!({}), |_| {}, None) {
            Ok(_) => Ok(()),
            // its device lost: retired, the next call starts another
            Err(Fail::Said(w)) => {
                retire(&self.me, &k, Retire::Lost(w.clone()));
                Err(w)
            }
            // ended meanwhile: lost if that was why (its state said so first)
            Err(Fail::Ended { .. }) => k.lost.lock().unwrap().clone().map_or(Ok(()), Err),
        }
    }

    fn submit(
        &self,
        r: Req,
        p: &Plan,
        dst: &Path,
        part: media::part::Part,
        lane: Lane,
    ) -> Result<Arc<dyn Run>, String> {
        let a = json!({
            "req": arg(&r)?,
            "plan": arg(p)?,
            "dst": arg(dst)?,
            "part": Wid::from(part.id),
            "lane": lane
        });
        loop {
            let k = self.kid(true)?.expect("spawned");
            match self.started(&k) {
                Err(Fail::Ended { idle: true, .. }) => continue,
                Err(f) => return Err(f.into()),
                Ok(()) => {}
            }
            // the mirror in place before the line goes: the child's first state of it finds it
            let mut made = None;
            let pre = |id: u64| {
                let m = Arc::new(Mirror {
                    st: Mutex::new(RunSt::Queued),
                    cut: AtomicBool::new(false),
                    id,
                    lane,
                    kid: Arc::downgrade(&k),
                    dev: k.n,
                });
                k.runs.lock().unwrap().insert(id, m.clone());
                made = Some(m)
            };
            let got = self.on(&k, "submit", a.clone(), pre, None);
            let Some(m) = made else {
                // ended before the line went
                match got {
                    Err(Fail::Ended { idle: true, .. }) => continue,
                    r => return Err(String::from(r.err().unwrap_or(Fail::Said(ended("?"))))),
                }
            };
            match got {
                Ok(_) => {
                    // the child opened the `.part` by its path: this end of it is closed
                    drop(part);
                    return Ok(m);
                }
                Err(f) => {
                    k.runs.lock().unwrap().remove(&m.id);
                    // a retired child waited for it
                    bury(&k);
                    match f {
                        Fail::Ended { idle: true, .. } => continue,
                        f => return Err(f.into()),
                    }
                }
            }
        }
    }

    /// Wedged in the child with a run on `lane` that a cancel did not end (the host settled it stuck; that child is
    /// then retired as it reports the lane); none with one (it ended, taking its stuck thread along): nothing, a new
    /// child's lanes are whole.
    fn wedge(&self, lane: Lane, why: &str) {
        let ks: Vec<Arc<Kid>> = {
            let s = self.me.slot.lock().unwrap();
            s.kid.iter().chain(&s.old).cloned().collect()
        };
        let stuck = |k: &Kid| {
            let live = k.end.lock().unwrap().is_none();
            live && (k.runs.lock().unwrap().values()).any(|m| m.lane == lane && m.stuck())
        };
        if let Some(k) = ks.into_iter().find(|k| stuck(k)) {
            let _ = self.on(
                &k,
                "wedge",
                json!({ "lane": lane, "why": why }),
                |_| {},
                None,
            );
        }
    }

    fn trim(&self) {
        if let Ok(Some(k)) = self.kid(false)
            && k.started.load(Relaxed)
        {
            let _ = self.on(&k, "trim", json!({}), |_| {}, None);
        }
    }

    fn end(&self, bound: Duration) {
        Remote::end(self, bound)
    }

    fn reopen(&self) {
        Remote::reopen(self)
    }

    fn log(&self, sink: Option<Arc<dyn Fn(String) + Send + Sync>>) {
        self.me.sink(sink)
    }

    fn epoch(&self) -> u64 {
        self.me.slot.lock().unwrap().epoch
    }

    /// Its runs are in its children: one stuck in a driver call there ends with its child, never with the host.
    fn isolated(&self) -> bool {
        true
    }
}

impl Drop for Remote {
    /// The children that still run (the slot's and the retired ones) killed and reaped (their reader threads wait for
    /// nothing more).
    fn drop(&mut self) {
        let ks = self.me.slot.lock().unwrap().all();
        for k in ks {
            k.told.store(true, Relaxed);
            let mut p = k.proc.lock().unwrap();
            let _ = p.kill();
            let _ = p.wait();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;

//! Bluetooth and Wi-Fi in the Camera place. One click connects ([`Cmd::Go`]): what this system wants allowed for a join
//! asked for (macOS: the location, once), the X5 nearby found, connected, paired (the camera asks its user to allow
//! this computer, once), its own Wi-Fi switched on and read, this computer taken there (`ble::wlan`); the camera worker
//! then connects over it (`link::Camera::wifi`) and Disconnect brings the network before back. The panel has the same
//! steps one by one (crate ble), with a wake from standby. The X5 ignores Bluetooth while it is connected by USB in app
//! mode (2026-10-24): the panel says so and offers USB first. An X5 that joined the user's network can't be used there:
//! it takes connections and never answers (2026-12-26).
//!
//! A worker thread owns the adapter (opened on first use) and the camera handle and runs one flow at a time; commands
//! that come meanwhile wait for it. The UI sends commands and draws the state the worker reports.

use crate::l10n::t;
use ble::{
    Ble, Camera, Dev, Error, Event, Pending, Step, code, msg, pb,
    wlan::{self, Wlan},
};
use eframe::egui;
use prost::Message;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub type Open = Box<dyn FnMut() -> ble::Result<(Ble, Receiver<Event>)> + Send>;

pub enum Cmd {
    Scan(bool),
    Connect(Dev),
    Close,
    /// Authorize this computer: the camera asks its user.
    Pair,
    /// Ends the pairing, or the one click where it is.
    Cancel,
    /// Wake the camera with this serial or token from standby, connect and authorize, until its Wi-Fi is up.
    Wake(String),
    /// Read the access point's name and password.
    Ap,
    /// The one click: all of it up to this computer on the camera's network ([`St::net`]).
    Go,
    /// Back to the network before.
    Leave,
    /// A step of the wake-up, from its thread (boxed: the identity step carries the camera's options).
    Step(Box<Step>),
    Quit,
}

/// An X5 the scan saw.
#[derive(Clone, Debug)]
pub struct Seen {
    pub dev: Dev,
    /// the serial's last six characters, from its `X5 <token>` name
    pub token: String,
    pub rssi: Option<i16>,
    pub ap: Option<ble::ApState>,
    pub at: Instant,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Conn {
    #[default]
    Off,
    Connecting,
    On,
}

/// What the worker reports.
#[derive(Clone, Debug, Default)]
pub struct St {
    /// the adapter could not be opened, is off or may not be used: the scan row's words
    pub err: Option<String>,
    pub scan: bool,
    pub seen: Vec<Seen>,
    pub conn: Conn,
    /// the camera connected or being connected
    pub dev: Option<Dev>,
    pub link: Option<ble::Link>,
    /// what the running flow does
    pub busy: Option<&'static str>,
    /// commands waiting for it
    pub queued: usize,
    pub paired: bool,
    pub ap: Option<(String, String)>,
    /// the one click runs; this computer is on the camera's network through it; how often it got there
    pub going: bool,
    pub joined: bool,
    pub net: u32,
    /// the wake-up's steps so far
    pub steps: Vec<String>,
    pub note: Option<(String, bool)>,
}

enum Flow {
    /// the system's question to the user before a join, on a thread since then
    May(Receiver<wlan::Result<()>>, Instant),
    Pair(Pending<()>),
    Wake(Pending<Camera>),
    Ap(Pending<pb::settings::Wifi>),
    /// this computer joins the camera's network, on a thread
    Net(Receiver<wlan::Result<()>>),
}

/// The one click's next step, taken once the flow before it is done.
enum Go {
    /// have the user allow what this system wants for a join, before the camera's user is asked anything
    May,
    /// look for the camera since then
    Find(Instant),
    Pair,
    /// asleep: wake it, which pairs too
    Wake,
    Ap,
    Join,
    There,
}

/// How long the camera's user gets to allow the connection, how long a wake-up and this computer's join may take (the
/// first one with macOS's question about the local network).
const ASK: Duration = Duration::from_secs(60);
const WAKE: Duration = Duration::from_secs(30);
const JOIN: Duration = Duration::from_secs(60);
/// How long the one click looks for a camera, and at least, so that a second one shows too.
const FIND: Duration = Duration::from_secs(if cfg!(test) { 4 } else { 20 });
const LOOK: Duration = Duration::from_secs(2);
/// The one click while the system's question is open.
const QUESTION: &str = "Waiting for your answer to macOS's question about your location";

struct W {
    up: Sender<St>,
    wake: Box<dyn Fn() + Send>,
    tx: Sender<Cmd>,
    open: Open,
    /// the client id the camera authorizes (shared with the Wi-Fi link)
    id: String,
    ble: Option<(Ble, Receiver<Event>)>,
    cam: Option<Camera>,
    conn: Option<Pending<Camera>>,
    flow: Option<Flow>,
    todo: VecDeque<Cmd>,
    st: St,
    dirty: bool,
    /// a scan asked for and refused while Bluetooth was off, resetting or not allowed: it starts once Bluetooth is back
    again: bool,
    wlan: Arc<Mutex<Box<dyn Wlan>>>,
    go: Option<Go>,
    /// the one click switched the scan on
    looks: bool,
    /// the join running is no longer wanted: its thread goes back once it is there
    off: Arc<AtomicBool>,
}

/// `AuthorizeReply::status` and `AuthNote::outcome` as the user reads them.
fn why(e: &Error) -> String {
    match e {
        Error::Unauthorized(2) | Error::Refused(3) => t("the camera is busy").into(),
        Error::Unauthorized(3..=6) => {
            t("another phone, watch or remote holds the camera's connection").into()
        }
        Error::Unauthorized(7) => t("the camera is asleep").into(),
        Error::Refused(1) => t("refused on the camera").into(),
        Error::Refused(2) => t("the camera's prompt timed out").into(),
        Error::Timeout => t("no answer in time").into(),
        Error::Status(505, _) => {
            t("the camera is still switching its Wi-Fi: try again in a moment").into()
        }
        e => e.to_string(),
    }
}

/// The scan row's words for an adapter that is off, may not be used, or could not be opened.
fn down(e: &Error) -> String {
    match e {
        Error::Off => t("Bluetooth is off.").into(),
        // btleplug reports an adapter that is resetting or has no LE as one that may not be used
        Error::Denied => t(
            "Bluetooth is not available: allow X5Desk (or the terminal that started it) in System \
                            Settings > Privacy & Security > Bluetooth.",
        )
        .into(),
        e => tr!("Bluetooth: {e}", e),
    }
}

/// Why this computer isn't on the camera's network, as the user reads it.
fn why_net(e: &wlan::Error) -> String {
    match e {
        wlan::Error::Off => t("this computer's Wi-Fi is off").into(),
        wlan::Error::NotFound => t("the camera's network isn't in range").into(),
        wlan::Error::Location => t(
            "allow X5Desk in System Settings > Privacy & Security > Location Services, then try again: macOS tells \
             only apps with that permission the names of Wi-Fi networks. X5Desk doesn't read your location. Without \
             it, go step by step under Bluetooth and Wi-Fi at the side.",
        )
        .into(),
        wlan::Error::Unreachable if cfg!(target_os = "macos") => t(
            "the camera can't be reached on its network: allow X5Desk in System Settings > Privacy & Security > \
             Local Network",
        )
        .into(),
        wlan::Error::Unreachable => t("the camera can't be reached on its network").into(),
        wlan::Error::Failed => t("this computer could not join the camera's network").into(),
        wlan::Error::Unsupported => t("X5Desk can't join networks on this system").into(),
        wlan::Error::Os(s) => s.clone(),
    }
}

impl W {
    fn note(&mut self, s: impl Into<String>, err: bool) {
        let s = s.into();
        if err {
            eprintln!("x5desk: bluetooth: {s}");
        }
        (self.st.note, self.dirty) = (Some((s, err)), true);
    }

    fn adapter(&mut self) -> Option<Ble> {
        if self.ble.is_none() {
            match (self.open)() {
                Ok(b) => (self.ble, self.st.err) = (Some(b), None),
                Err(e) => {
                    self.st.err = Some(down(&e));
                    return None;
                }
            }
        }
        self.ble.as_ref().map(|b| b.0.clone())
    }

    /// A command refused because Bluetooth is off or may not be used: the scan row says so until it is back.
    fn refused(&mut self, e: &Error) {
        if matches!(e, Error::Off | Error::Denied) {
            (self.st.err, self.dirty) = (Some(down(e)), true)
        }
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        loop {
            let busy =
                self.flow.is_some() || self.conn.is_some() || self.go.is_some() || self.st.scan;
            match rx.recv_timeout(Duration::from_millis(if busy { 30 } else { 200 })) {
                Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(c) => self.todo.push_back(c),
                Err(RecvTimeoutError::Timeout) => {}
            }
            // a step, a cancel or a disconnect goes at once; the rest waits for the running flow
            while let Some(c) = self.todo.front() {
                let now = matches!(c, Cmd::Step(_) | Cmd::Cancel | Cmd::Close | Cmd::Scan(_));
                if !now && (self.flow.is_some() || self.conn.is_some()) {
                    break;
                }
                let c = self.todo.pop_front().unwrap();
                self.cmd(c);
                self.dirty = true
            }
            self.poll();
            self.events();
            self.step();
            if self.dirty || self.st.queued != self.todo.len() {
                self.st.queued = self.todo.len();
                self.dirty = false;
                let _ = self.up.send(self.st.clone());
                (self.wake)()
            }
        }
        self.off.store(true, Relaxed);
        self.leave();
        // the last handle's drop waits until the link is down
        drop(self.cam.take());
    }

    /// Back to the network before the one click's join.
    fn leave(&mut self) {
        if std::mem::take(&mut self.st.joined) {
            self.dirty = true;
            let r = self.wlan.lock().unwrap().leave();
            if let Err(e) = r {
                self.note(tr!("Wi-Fi: {e}", e = why_net(&e)), true)
            }
        }
    }

    /// The one click is over, there or not.
    fn halt(&mut self) {
        self.go = None;
        if std::mem::take(&mut self.looks) && self.st.scan {
            self.cmd(Cmd::Scan(false))
        }
        (self.st.going, self.st.busy, self.dirty) = (false, None, true)
    }

    fn fail(&mut self, s: impl Into<String>) {
        self.halt();
        self.note(s, true)
    }

    /// The one click's next step, unless one is running.
    fn step(&mut self) {
        if self.flow.is_some() || self.conn.is_some() {
            return;
        }
        let Some(g) = self.go.take() else { return };
        self.go = match g {
            Go::May => {
                let (w, (tx, rx)) = (self.wlan.clone(), mpsc::channel());
                let th = thread::Builder::new().name("x5-wlan".into());
                let r = th.spawn(move || drop(tx.send(w.lock().unwrap().allowed(ASK))));
                if let Err(e) = r {
                    return self.fail(e.to_string());
                }
                self.flow = Some(Flow::May(rx, Instant::now()));
                Some(Go::Find(Instant::now()))
            }
            Go::Find(_) if self.cam.is_some() => Some(Go::Pair),
            Go::Find(at) => {
                let near = |x: &&Seen| x.at.elapsed() < Duration::from_secs(5);
                let v: Vec<Dev> = (self.st.seen.iter().filter(near))
                    .map(|x| x.dev.clone())
                    .collect();
                match &v[..] {
                    [d] if at.elapsed() >= LOOK => {
                        if std::mem::take(&mut self.looks) {
                            self.cmd(Cmd::Scan(false))
                        }
                        self.cmd(Cmd::Connect(d.clone()));
                        self.st.busy = Some("Connecting over Bluetooth");
                        Some(Go::Pair)
                    }
                    [_, _, ..] if at.elapsed() >= LOOK => {
                        return self.fail(tr!(
                            "{n} cameras nearby: connect to yours under Bluetooth at the side, then press this again",
                            n = v.len()
                        ));
                    }
                    [] if at.elapsed() >= FIND => {
                        return self.fail(t(
                            "no X5 found nearby: turn the camera on, unplug its USB cable and try again",
                        ));
                    }
                    _ => Some(Go::Find(at)),
                }
            }
            Go::Pair if self.st.paired => Some(Go::Ap),
            Go::Pair => {
                self.cmd(Cmd::Pair);
                Some(Go::Ap)
            }
            Go::Wake => {
                let d = self.st.dev.clone();
                let x = self.st.seen.iter().find(|x| Some(&x.dev) == d.as_ref());
                let Some(k) = x.map(|x| x.token.clone()).filter(|k| k != "?") else {
                    return self.fail(t("the camera is asleep"));
                };
                self.cmd(Cmd::Wake(k));
                Some(Go::Ap)
            }
            Go::Ap => {
                self.cmd(Cmd::Ap);
                Some(Go::Join)
            }
            Go::Join => {
                let Some((ssid, pw)) = self.st.ap.clone() else {
                    return self.fail(t("the camera did not report its Wi-Fi."));
                };
                self.off = Default::default();
                let (w, off) = (self.wlan.clone(), self.off.clone());
                let (tx, rx) = mpsc::channel();
                let th = thread::Builder::new().name("x5-wlan".into());
                let r = th.spawn(move || {
                    let mut w = w.lock().unwrap();
                    let r = w.join(&ssid, &pw, JOIN);
                    let ok = r.is_ok();
                    // sent first: a cancel sets `off`, then looks for what was sent, so one of the two goes back
                    let sent = tx.send(r).is_ok();
                    if ok && (!sent || off.load(Relaxed)) {
                        let _ = w.leave();
                    }
                });
                if let Err(e) = r {
                    return self.fail(e.to_string());
                }
                self.flow = Some(Flow::Net(rx));
                self.st.busy = Some("Joining the camera's Wi-Fi");
                Some(Go::There)
            }
            Go::There => {
                self.st.net += 1;
                self.halt();
                None
            }
        };
        self.dirty = true
    }

    fn need(&mut self) -> Option<Camera> {
        let c = self.cam.clone();
        if c.is_none() {
            self.note(t("connect to a camera first"), true)
        }
        c
    }

    fn cmd(&mut self, c: Cmd) {
        match c {
            Cmd::Scan(on) => {
                let Some(b) = self.adapter() else { return };
                match b.scan(on).wait() {
                    Ok(()) => {
                        if on {
                            (self.st.seen, self.st.err) = Default::default()
                        }
                        (self.st.scan, self.again) = (on, false)
                    }
                    Err(e) => {
                        self.again = on && matches!(e, Error::Off | Error::Denied);
                        self.refused(&e);
                        self.note(tr!("scan: {e}", e), true)
                    }
                }
            }
            Cmd::Connect(d) => {
                let Some(b) = self.adapter() else { return };
                self.close();
                self.conn = Some(b.connect(&d));
                (self.st.conn, self.st.dev) = (Conn::Connecting, Some(d));
            }
            Cmd::Close => {
                self.close();
                self.note(t("disconnected"), false)
            }
            Cmd::Pair => {
                if let Some(c) = self.need() {
                    self.flow = Some(Flow::Pair(c.authorize(&self.id, ASK)));
                    self.st.busy = Some("Pairing: allow this computer on the camera's screen");
                }
            }
            Cmd::Cancel => {
                if matches!(self.flow, Some(Flow::Pair(_))) {
                    // withdraws the prompt; the flow's own wait ends on its time
                    if let Some(c) = &self.cam {
                        drop(c.deauthorize())
                    }
                    (self.flow, self.st.busy) = (None, None);
                    self.note(t("pairing canceled"), false)
                }
                if self.go.is_some() {
                    self.off.store(true, Relaxed);
                    if let Some(Flow::Net(p)) = self.flow.take()
                        && let Ok(Ok(())) = p.try_recv()
                    {
                        self.st.joined = true;
                        self.leave()
                    }
                    if self.conn.is_some() {
                        self.close()
                    }
                    self.halt();
                    self.note(t("connection canceled"), false)
                }
            }
            Cmd::Go => {
                if self.go.is_some() {
                    return;
                }
                self.st.note = None;
                self.leave();
                if self.cam.is_none() && !self.st.scan {
                    self.cmd(Cmd::Scan(true));
                    self.looks = self.st.scan;
                    if !self.st.scan {
                        // no adapter, off or not allowed
                        let e = self.st.err.clone();
                        if let Some(e) = e {
                            self.note(e, true)
                        }
                        return;
                    }
                }
                self.go = Some(Go::May);
                (self.st.going, self.st.busy) = (true, Some("Looking for the camera"));
            }
            Cmd::Leave => self.leave(),
            Cmd::Wake(s) => {
                let Some(b) = self.adapter() else { return };
                self.close();
                let tx = self.tx.clone();
                let p = b.wake_up(&s, &self.id, Duration::ZERO, WAKE, move |x| {
                    let _ = tx.send(Cmd::Step(Box::new(x)));
                });
                self.flow = Some(Flow::Wake(p));
                self.st.steps.clear();
                self.st.busy = Some("Waking the camera");
            }
            Cmd::Step(x) => {
                let s = match *x {
                    Step::Beacon(None) => t("wake advertisement on").into(),
                    Step::Beacon(Some(e)) => {
                        tr!("no wake advertisement ({e}): looking for the camera", e)
                    }
                    Step::Seen(a) => match a.rssi {
                        Some(r) => tr!("camera seen at {r} dBm", r),
                        None => t("camera seen").into(),
                    },
                    Step::Retry(e) => tr!("connect failed ({e}), trying again", e),
                    Step::Connected(_) => t("connected").into(),
                    Step::Ident(o) => tr!("camera answers: {model}", model = o.model),
                    Step::Synced(_) => t("settings read").into(),
                    Step::Auth(0) => t("authorized").into(),
                    Step::Auth(1) => t("allow this computer on the camera's screen").into(),
                    Step::Auth(7) => t("camera asleep, asking again").into(),
                    Step::Auth(s) => tr!("authorization status {s}", s),
                    Step::OpenWifi => t("switching the camera's Wi-Fi on").into(),
                    Step::Ready => t("camera ready, its Wi-Fi is up").into(),
                };
                self.st.steps.push(s)
            }
            Cmd::Ap => {
                if let Some(c) = self.need() {
                    self.flow = Some(Flow::Ap(c.own_wifi(WAKE)));
                    self.st.busy = Some("Reading the access point");
                }
            }
            Cmd::Quit => {}
        }
    }

    fn close(&mut self) {
        (self.conn, self.flow) = (None, None);
        if let Some(c) = self.cam.take() {
            let _ = c.close().wait();
        }
        let s = &mut self.st;
        (s.conn, s.dev, s.link, s.busy, s.paired, s.ap) = Default::default();
        self.dirty = true
    }

    fn connected(&mut self, c: Camera) {
        let l = c.link().clone();
        if l.first.is_none() {
            self.note(
                t("connected, but the camera sent nothing: it ignores Bluetooth while it is connected by USB"),
                true,
            )
        }
        (self.st.conn, self.st.link, self.st.err) = (Conn::On, Some(l), None);
        self.st.dev = Some(c.dev().clone());
        self.cam = Some(c);
        self.dirty = true
    }

    fn poll(&mut self) {
        if let Some(r) = self.conn.as_ref().and_then(Pending::poll) {
            self.conn = None;
            match r {
                Ok(c) => {
                    let mute = c.link().first.is_none();
                    self.connected(c);
                    if mute && self.go.is_some() {
                        self.halt()
                    }
                    if self.st.note.as_ref().is_none_or(|n| !n.1) {
                        self.note(t("connected"), false)
                    }
                }
                Err(e) => {
                    (self.st.conn, self.st.dev) = (Conn::Off, None);
                    self.refused(&e);
                    if self.go.is_some() {
                        self.halt()
                    }
                    self.note(tr!("connect: {e}", e), true)
                }
            }
        }
        let Some(f) = self.flow.take() else { return };
        let mut asleep = false;
        let done = match &f {
            Flow::May(p, at) => match p.try_recv() {
                Err(TryRecvError::Empty) => {
                    // an answer given before comes at once
                    if at.elapsed() > Duration::from_millis(500) && self.st.busy != Some(QUESTION) {
                        (self.st.busy, self.dirty) = (Some(QUESTION), true)
                    }
                    None
                }
                Ok(Ok(())) => {
                    self.go = Some(Go::Find(Instant::now()));
                    (self.st.busy, self.dirty) = (Some("Looking for the camera"), true);
                    return;
                }
                Ok(Err(e)) => Some((tr!("Wi-Fi: {e}", e = why_net(&e)), true)),
                // its thread died
                Err(TryRecvError::Disconnected) => {
                    Some((tr!("Wi-Fi: {e}", e = why_net(&wlan::Error::Failed)), true))
                }
            },
            Flow::Pair(p) => p.poll().map(|r| match r {
                Ok(()) => {
                    self.st.paired = true;
                    (t("this computer is allowed on the camera").into(), false)
                }
                Err(e) => {
                    asleep = matches!(e, Error::Unauthorized(7));
                    (tr!("pairing: {e}", e = why(&e)), true)
                }
            }),
            Flow::Wake(p) => p.poll().map(|r| match r {
                Ok(c) => {
                    self.connected(c);
                    self.st.paired = true;
                    (t("camera awake, its Wi-Fi is up").into(), false)
                }
                Err(e) => {
                    self.refused(&e);
                    (tr!("wake-up: {e}", e = why(&e)), true)
                }
            }),
            Flow::Ap(p) => p.poll().map(|r| match r {
                Ok(w) => {
                    self.st.ap = Some((w.ssid, w.password));
                    (t("access point read").into(), false)
                }
                Err(e) => (tr!("access point: {e}", e = why(&e)), true),
            }),
            Flow::Net(p) => match p.try_recv() {
                Err(TryRecvError::Empty) => None,
                Ok(Ok(())) => {
                    self.st.joined = true;
                    Some((t("on the camera's Wi-Fi").into(), false))
                }
                Ok(Err(e)) => Some((tr!("Wi-Fi: {e}", e = why_net(&e)), true)),
                // its thread died
                Err(TryRecvError::Disconnected) => {
                    Some((tr!("Wi-Fi: {e}", e = why_net(&wlan::Error::Failed)), true))
                }
            },
        };
        match done {
            Some((s, e)) => {
                self.st.busy = None;
                if asleep && self.go.is_some() && ble::WAKES {
                    self.go = Some(Go::Wake);
                    return;
                }
                if e && self.go.is_some() {
                    self.halt()
                }
                self.note(s, e)
            }
            None => self.flow = Some(f),
        }
    }

    fn events(&mut self) {
        let Some((_, ev)) = &self.ble else { return };
        let mut lost = None;
        while let Ok(e) = ev.try_recv() {
            match e {
                Event::Seen(a) if a.x5 => {
                    let s = Seen {
                        token: a.token().unwrap_or("?").into(),
                        rssi: a.rssi,
                        ap: a.ap_state(),
                        at: Instant::now(),
                        dev: a.dev,
                    };
                    match self.st.seen.iter_mut().find(|x| x.dev == s.dev) {
                        Some(x) => *x = s,
                        None => self.st.seen.push(s),
                    }
                    self.dirty = true
                }
                Event::Closed(d, e) if self.st.dev.as_ref() == Some(&d) => lost = Some(e),
                // macOS: Bluetooth switched off or on, or allowed or not
                Event::Adapter(e) => {
                    if e.is_none() && std::mem::take(&mut self.again) {
                        self.todo.push_back(Cmd::Scan(true));
                    }
                    (self.st.err, self.dirty) = (e.as_ref().map(down), true)
                }
                _ => {}
            }
        }
        if let Some(e) = lost {
            // this computer on its way to the camera's network needs Bluetooth no more
            let net = self.flow.take_if(|f| matches!(f, Flow::Net(_)));
            self.cam = None;
            self.close();
            if net.is_some() {
                (self.flow, self.st.busy) = (net, Some("Joining the camera's Wi-Fi"));
                return;
            }
            if self.go.is_some() {
                self.halt()
            }
            self.note(tr!("Bluetooth link lost: {e}", e), true)
        }
    }
}

/// What Bluetooth and Wi-Fi ask of the Camera place.
pub enum Act {
    /// Show the camera over USB.
    Usb,
    /// This computer joined the camera's network by hand: connect the camera worker over it.
    Wifi,
}

pub struct Bt {
    tx: Sender<Cmd>,
    rx: Receiver<St>,
    th: Option<JoinHandle<()>>,
    pub st: St,
    show: bool,
    /// the one click got this computer to the camera's network: [`Bt::entered`]
    here: bool,
}

impl Drop for Bt {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        if let Some(h) = self.th.take() {
            let _ = h.join();
        }
    }
}

impl Bt {
    /// `id`: the client id the camera authorizes; `wlan`: this computer's Wi-Fi; `first`: commands to run at once (test
    /// hook).
    pub fn new(
        ctx: &egui::Context,
        open: Open,
        id: String,
        wlan: Box<dyn Wlan>,
        first: Vec<Cmd>,
    ) -> Bt {
        let (tx, crx) = mpsc::channel();
        let (utx, rx) = mpsc::channel();
        let c = ctx.clone();
        let w = W {
            up: utx,
            wake: Box::new(move || c.request_repaint()),
            tx: tx.clone(),
            open,
            id,
            ble: None,
            cam: None,
            conn: None,
            flow: None,
            todo: first.into(),
            st: St::default(),
            dirty: false,
            again: false,
            wlan: Arc::new(Mutex::new(wlan)),
            go: None,
            looks: false,
            off: Default::default(),
        };
        let th = thread::Builder::new()
            .name("x5-bt".into())
            .spawn(move || w.run(crx))
            .expect("bluetooth thread");
        Bt {
            tx,
            rx,
            th: Some(th),
            st: St::default(),
            show: false,
            here: false,
        }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    /// Once for each time the one click got this computer to the camera's network.
    pub fn entered(&mut self) -> bool {
        std::mem::take(&mut self.here)
    }

    pub fn tick(&mut self) {
        while let Ok(s) = self.rx.try_recv() {
            self.here |= s.net != self.st.net;
            self.st = s
        }
    }

    /// Nothing running or waiting (test hook).
    pub fn idle(&self) -> bool {
        let s = &self.st;
        s.busy.is_none() && s.queued == 0 && s.conn != Conn::Connecting && !s.going
    }

    /// Bluetooth and Wi-Fi in a column of the Camera place's panel; `usb`: an X5 is plugged in in app mode.
    pub fn ui(&mut self, ui: &mut egui::Ui, usb: bool) -> Option<Act> {
        use crate::{theme::*, viewer};
        let mut act = None;
        let (s, tx) = (&self.st, self.tx.clone());
        let send = |c| drop(tx.send(c));
        let quiet = |ui: &mut egui::Ui, s: &str| viewer::text(ui, s, 12.0, QUIET);
        let head = |ui: &mut egui::Ui, s: &str| {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(t(s)).font(semibold(13.0)).color(TEXT));
        };
        if usb {
            viewer::text(
                ui,
                "The X5 is connected by USB. While the cable is in it ignores Bluetooth: it accepts what is sent and \
                 never answers. Use USB: it is faster and needs no pairing. To use Bluetooth or Wi-Fi, unplug the cable.",
                12.0,
                DANGER,
            );
            if ui.button(t("Use USB")).clicked() {
                act = Some(Act::Usb);
            }
        }
        let free = s.busy.is_none();
        let on = s.conn == Conn::On;
        head(ui, "Bluetooth");
        if viewer::row(ui, "Scan for cameras", s.scan, "Look for X5s nearby") {
            send(Cmd::Scan(!s.scan));
        }
        match (&s.err, s.scan, s.seen.len()) {
            (Some(e), ..) => viewer::text(ui, e, 12.0, DANGER),
            (_, true, 0) => {
                ui.horizontal(|ui| {
                    quiet(ui, "Looking for cameras…");
                    ui.spinner();
                });
            }
            (_, true, n) => quiet(ui, &trn!(n, "{n} camera found", "{n} cameras found", n)),
            _ => quiet(ui, "Switch Scan on to look for cameras nearby."),
        }
        for x in &s.seen {
            let age = x.at.elapsed().as_secs();
            let sig = match (age, x.rssi) {
                (5.., _) => tr!("seen {age} s ago", age),
                (_, Some(r)) => tr!("{r} dBm", r),
                _ => "".into(),
            };
            let wifi = match x.ap.map(|p| p.wifi) {
                None | Some(0) => t("Wi-Fi off").into(),
                Some(255) => t("Wi-Fi not started").into(),
                Some(n) => tr!("Wi-Fi on for {n} s more", n),
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(format!("X5 {}", x.token)).font(semibold(13.0)));
                ui.label(
                    egui::RichText::new(format!("{sig} · {wifi}"))
                        .size(12.0)
                        .color(QUIET),
                )
                .on_hover_text(t("Signal strength, and the camera's own Wi-Fi"));
            });
            ui.horizontal(|ui| {
                let me = s.dev.as_ref() == Some(&x.dev);
                if ui
                    .add_enabled(free && !(me && on), egui::Button::new(t("Connect")))
                    .clicked()
                {
                    send(Cmd::Connect(x.dev.clone()));
                }
                if ble::WAKES
                    && ui
                    .add_enabled(free && x.token != "?", egui::Button::new(t("Wake")))
                    .on_hover_text(
                        t("Connect to a camera in standby (screen dark after a short press of its power button), pair \
                         and switch its Wi-Fi on. Needs the camera's Bluetooth wake-up setting on. The X5's screen \
                         stays dark."),
                    )
                    .clicked()
                {
                    send(Cmd::Wake(x.token.clone()));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            match (s.conn, &s.dev) {
                (Conn::On, Some(d)) => {
                    let tok = s.seen.iter().find(|x| x.dev == *d).map_or("", |x| &x.token);
                    ui.label(
                        egui::RichText::new(tr!("Connected to X5 {tok}", tok)).font(semibold(13.0)),
                    );
                    if let Some(l) = &s.link {
                        ui.label(
                            egui::RichText::new(format!("MTU {}", l.mtu))
                                .size(12.0)
                                .color(QUIET),
                        );
                    }
                    if ui.button(t("Disconnect")).clicked() {
                        send(Cmd::Close);
                    }
                }
                (Conn::Connecting, _) => {
                    ui.label(t("Connecting…"));
                    ui.spinner();
                }
                _ => quiet(ui, "Not connected over Bluetooth."),
            }
            if let Some(b) = s.busy {
                ui.label(t(b));
                ui.spinner();
                if b.starts_with("Pairing") && ui.button(t("Cancel")).clicked() {
                    send(Cmd::Cancel);
                }
            }
        });
        if let Some((n, e)) = &s.note {
            viewer::text(ui, n, 12.0, if *e { DANGER } else { SECOND });
        }
        if !s.steps.is_empty() {
            ui.collapsing(t("Wake-up steps"), |ui| {
                for x in &s.steps {
                    ui.label(format!("· {x}"));
                }
            });
        }
        if ui
            .add_enabled(
                on && free,
                egui::Button::new(t(if s.paired { "Paired ✔" } else { "Pair…" })),
            )
            .clicked()
        {
            send(Cmd::Pair);
        }
        quiet(
            ui,
            "Allows this computer on the camera: the camera asks on its screen, confirm there. It remembers the \
             computer for Bluetooth and Wi-Fi.",
        );
        if ui
            .add_enabled(on && free, egui::Button::new(t("Read access point")))
            .clicked()
        {
            send(Cmd::Ap);
        }
        match &s.ap {
            Some((ssid, pw)) => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(t("Name"));
                    ui.monospace(ssid);
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(t("Password"));
                    ui.monospace(if self.show {
                        pw.clone()
                    } else {
                        "•".repeat(pw.chars().count())
                    });
                    ui.toggle_value(&mut self.show, t("Show"));
                });
            }
            None => quiet(
                ui,
                "The name and password of the camera's own Wi-Fi network, which this switches on if it is off.",
            ),
        }
        if s.ap.is_some() {
            quiet(
                ui,
                "Join this network in the system's Wi-Fi settings, then connect. Without another connection, such as \
                 Ethernet, this computer is offline meanwhile.",
            );
            if ui.button(t("Connect on the camera's network")).clicked() {
                act = Some(Act::Wifi);
            }
        }
        act
    }
}

/// A simulated adapter with one X5 that answers like the camera unplugged from USB ([`answer`]; the `ble=sim` hook).
pub fn sim() -> Open {
    Box::new(move || {
        let mut m = msg::AP;
        let (b, ev, _) = Ble::sim(vec![adv()], move |c, q, s| answer(c, q, s, &mut m))?;
        Ok((b, ev))
    })
}

/// No adapter: a test-hook run without `realcam` opens none, the scan row saying why.
pub fn off() -> Open {
    let e = format!("{} (ble=sim simulates one)", crate::camera::NOREAL);
    Box::new(move || Err(Error::Os(e.clone())))
}

/// The simulated X5's advertisement, both of its kinds merged as BlueZ shows them.
fn adv() -> ble::Adv {
    ble::Adv {
        dev: Dev("sim/X5 SIM001".into()),
        addr: "00:00:00:00:00:00".into(),
        name: Some("X5 SIM001".into()),
        rssi: Some(-58),
        services: vec![ble::Uuid::from_u128(
            0xbe80 << 96 | 0x0000_1000_8000_0080_5f9b_34fb,
        )],
        mfr: vec![(0x1A2B, vec![0, 120, 1])],
        x5: false,
        x5name: None,
    }
}

/// The simulated X5: identity and access point, an authorization its user allows after a second, its Wi-Fi
/// mode `m`, an access point switched back on after a second.
fn answer(c: u16, q: &[u8], s: &ble::Sim, m: &mut i32) -> (u16, Vec<u8>) {
    let later = |c: u16, b: Vec<u8>| {
        let s = s.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(1));
            s.note(c, &b)
        });
    };
    match c {
        code::READ_SETTINGS => {
            let o = pb::Settings {
                model: "Insta360 X5".into(),
                wifi: Some(pb::settings::Wifi {
                    ssid: "X5 SIM001.OSC".into(),
                    password: "88888888".into(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let r = pb::ReadSettingsReply {
                keys: vec![],
                settings: Some(o),
            };
            (200, r.encode_to_vec())
        }
        code::AUTHORIZE => {
            // OUTCOME_GRANTED for AUTH_OP_BLE with the zero spelled out: the X5 sends a non-empty 8209
            later(code::AUTH_NOTE, vec![8, 0]);
            let r = pb::AuthorizeReply { status: 1 };
            (200, r.encode_to_vec())
        }
        code::WRITE_WIFI_MODE => {
            *m = msg::WriteWifiMode::decode(q).map_or(*m, |x| x.mode);
            if *m == msg::AP {
                later(code::WIFI_UP, vec![])
            }
            (200, vec![])
        }
        code::READ_WIFI_MODE => (200, msg::WifiModeReply { mode: *m }.encode_to_vec()),
        _ => (200, vec![]),
    }
}

#[cfg(test)]
mod tests;

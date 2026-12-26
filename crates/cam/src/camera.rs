//! The camera worker: the X5 over USB or Wi-Fi. A worker thread owns the link: it follows USB hotplug, connects
//! (automatically if wanted; the sync runs on the link's thread and a disconnect or quit cancels it), reads identity,
//! battery, storage, Wi-Fi and clock, sets the camera clock (on every connect asked to, the app's own ones, its answers
//! not waited for; an agent's connect leaves it), lists the album, fetches thumbnails (disk cache first, the ones on
//! screen first), runs the download queue and the camera commands (no delete while the camera records), and follows the
//! camera's notifications. A host (the app's Camera screen) sends it commands and shows what it reports. The capture
//! worker shares the session through [`Tap`]: the handle, and the live-preview packets and notifications, which the
//! events thread hands it directly.
//!
//! The album can show a mounted card instead (`disk`: the X5 in USB mass-storage mode, or its card in a reader): the
//! worker watches the mount table, lists the card's DCIM with the same grouping, reads thumbnails from the trailers,
//! and imports through the download queue. A camera that joined the user's network (station mode) connects over
//! Wi-Fi.
//!
//! Another host on the same worker (an agents' host beside the app's screens) gets copies of every report
//! ([`Cmd::Tee`]), runs its own download queue beside the app's ([`Cmd::Lane`]; one camera transfer at a time across
//! both), and gets its deletes' and favourite flags' outcomes by number ([`Cmd::Ask`], [`Up::Acted`]), not from the
//! notes. A delete runs in passes (an asked one's beside the app's queue of a few files), the worker's other commands
//! and the downloads between them; a relist the camera's notifications ask for waits for its end.

use crate::{
    album::{self, Cache, Item},
    capture, disk, dl,
};
use link::{Camera, Error, Event, Note, Plug, pb};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub type Connect = Box<dyn FnMut() -> link::Opening + Send>;

/// Why a test-hook run reaches no real camera: without its token `realcam` the USB bus, a connect over USB or Wi-Fi,
/// Bluetooth, Webcam Mode's UVC device and (`x5desk mcp`) the mount table are off.
pub const NOREAL: &str = "X5DESK_TEST without realcam reaches no real camera";

/// A connect that opens no device: it fails with [`NOREAL`] and `alt`, what simulates a camera instead.
pub fn none(alt: &str) -> Connect {
    let e = format!("{NOREAL} ({alt} simulates one)");
    Box::new(move || Err(Error::Io(std::io::Error::other(e.clone()))).into())
}

/// What the Capture screen takes from the session: the handle and its session number, and where the events thread
/// hands the live-preview packets (a full channel drops them, counted before any later packet is sent: the receiver
/// sees the count rise before it takes a packet sent after the loss) and copies of the notifications.
#[derive(Default)]
pub struct Tap {
    pub cam: Option<Camera>,
    pub sid: u32,
    pub frames: Option<mpsc::SyncSender<link::Frame>>,
    pub lost: Arc<AtomicU64>,
    pub notes: Option<NoteFn>,
    /// X5Desk's window waits for its agents' host to take the endpoint over (`mcp::window`): a camera plugged in for
    /// the app is not connected on its own meanwhile; once this is cleared the worker connects it as the plug would
    /// have (its clock set), if still wanted
    pub defer: bool,
}

pub type NoteFn = Box<dyn Fn(&Note) + Send>;

pub type Taps = Arc<Mutex<Tap>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Conn {
    #[default]
    Off,
    Connecting,
    On,
}

/// What the worker knows about the camera.
#[derive(Clone, Debug, Default)]
pub struct Info {
    /// none before the first look at the bus
    pub plug: Option<Plug>,
    pub conn: Conn,
    /// the session, or the connection opening, runs over Wi-Fi, not USB: the bus is no guide, a camera gone from it
    /// keeps its session until the link ends
    pub net: bool,
    pub id: Option<link::Ident>,
    pub battery: Option<pb::Battery>,
    pub storage: Option<pb::Storage>,
    /// SSID and password of the camera's access point
    pub wifi: Option<(String, String)>,
    /// camera clock minus the computer's, s
    pub skew: Option<i64>,
    /// capturing: the files are off limits
    pub busy: bool,
    /// something of the app's own runs that a Disconnect would cut off: a connect of its own opening (it sets the
    /// clock: an agent's never does, nor its reconnects), its clock sync until answered (the connect's notes wait for
    /// it) or Sync time's, its delete (in passes; an asked one, an agents' host's, does not count)
    pub acting: bool,
    /// connection attempts that finished; when the one running began
    pub tries: u32,
    pub since: Option<Instant>,
    /// mounted camera disks and cards
    pub disk: Vec<disk::Vol>,
    /// the album shows this card (its mount point) instead of the camera
    pub src: Option<PathBuf>,
    /// the last connect failed because another process holds the camera's USB interface ([`Error::in_use`]); cleared
    /// when the next one begins
    pub held: bool,
}

/// One album load: listing (files, file info, favourites) and thumbnails (from the camera, from the disk cache).
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub list_ms: f64,
    pub cam: usize,
    pub bytes: usize,
    pub cached: usize,
    pub secs: f64,
}

pub enum Cmd {
    Plug(Plug),
    /// Connect over USB; `clock`: set the camera clock once connected (the app's own connects, by hand or automatic; an
    /// agent's never). Retries of this connection, and reconnects after a lost link (the 2 s timer, or the camera back
    /// on the bus), do the same.
    Connect {
        clock: bool,
    },
    /// X5Desk's window's look at the camera's USB claim (`mcp::window`): a [`Cmd::Connect`] with the clock that says
    /// nothing until it got past the claim ([`SHY`]: no Connecting before), nor notes a refusal because another
    /// process holds the camera ([`Info::held`]; the window says why); any other outcome is a connect's.
    Claim,
    Disconnect,
    Refresh,
    /// Item keys whose thumbnails go first.
    Want(Vec<String>),
    /// Not while the camera records. In passes, the worker's other commands and the downloads between them; a
    /// Disconnect or the worker's end stops it after the pass running, a lost link, the camera's shutdown or a
    /// recording begun meanwhile too. The camera changes sent while it runs wait for its end; a stop that ends the
    /// session refuses them (not connected) before the delete's own end, although they were sent before what stopped
    /// it; the app's delete's stop note counts the app's.
    Delete(Vec<String>),
    Fav(Vec<(String, bool)>),
    Format,
    Time,
    /// Command `c` ([`Cmd::Delete`], [`Cmd::Fav`]) with its outcome in [`Up::Acted`] under number `n` instead of a
    /// note (an agent's). A delete beside the app's queue (a [`Cmd::Lane`]) is refused when it starts if the app's
    /// queue has one of its files queued, running or paused.
    Ask {
        n: u64,
        c: Box<Cmd>,
    },
    /// Every report to this sender too (another host), the current [`Info`] and the last album first; dropped once
    /// its receiver is gone.
    Tee(Sender<Up>),
    /// The agents' download queue beside the app's (`None`: none), acked once taken. One camera transfer at a time
    /// across both, the app's queue first; its finished files go to the tees only. The one before is let go of
    /// first: its running download stopped back into it (its end waited for up to 2 s, as at the worker's end),
    /// then saved.
    Lane(Option<dl::Shared>, Sender<()>),
    Ev(u32, Event),
    /// Watch for mounted cards.
    Watch(disk::Watch),
    /// The album's source: a mounted card, or the camera.
    Source(Option<PathBuf>),
    /// Connect over Wi-Fi to the camera at `ip` with client id `id` (station mode); `clock` as for
    /// [`Cmd::Connect`].
    Wifi {
        ip: IpAddr,
        id: String,
        clock: bool,
    },
    Quit,
}

#[derive(Clone)]
pub enum Up {
    Info(Info),
    /// The album, and when its listing began: one begun after a capture's answer holds all its files.
    Album(Vec<Item>, Instant),
    /// An item's thumbnail (RGBA), none when it has none: shared, so a tee's copy costs no pixels.
    Thumb(String, Option<(u32, u32, Arc<Vec<u8>>)>),
    /// A download finished.
    Done(PathBuf),
    Note(String, bool),
    Stats(Stats),
    /// What an asked command ([`Cmd::Ask`]) came to, under its number; refused, nothing sent: why
    Acted(u64, Result<Acted, String>),
}

/// What an asked [`Cmd::Delete`] or [`Cmd::Fav`] did, by camera URI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Acted {
    /// deleted (a fresh listing no longer has it, or the camera answered its request: a round of one file and a
    /// stopped delete's last round are not looked up again), or flagged
    pub done: Vec<String>,
    /// tried and not done, and why
    pub failed: Vec<(String, String)>,
    /// not tried: the command ended before them, `stopped` says why
    pub left: Vec<String>,
    pub stopped: Option<String>,
}

/// Copies of a worker's reports for other hosts: each gets every one; one whose receiver is gone is dropped. Nothing
/// is cloned while there are none.
pub(crate) struct Tees<T>(Vec<Sender<T>>);

impl<T> Default for Tees<T> {
    fn default() -> Self {
        Tees(vec![])
    }
}

impl<T: Clone> Tees<T> {
    pub(crate) fn add(&mut self, t: Sender<T>) {
        self.0.push(t)
    }

    pub(crate) fn send(&mut self, u: &T) {
        self.0.retain(|t| t.send(u.clone()).is_ok())
    }
}

pub struct Worker {
    pub tx: Sender<Cmd>,
    pub rx: Receiver<Up>,
    th: Option<JoinHandle<()>>,
}

impl Worker {
    /// `usb`: follow the bus (otherwise only [`Cmd::Connect`] connects); `auto`: connect a camera that appears on it
    /// (setting the clock, as the app's own connects do; one back after a lost link or while a retry waits as its
    /// session did), and try again after a busy camera or a lost link; `wake`: something arrived.
    pub fn spawn(
        connect: Connect,
        q: dl::Shared,
        cache: Cache,
        auto: Arc<AtomicBool>,
        usb: bool,
        tap: Taps,
        wake: impl Fn() + Send + 'static,
    ) -> Worker {
        let (tx, crx) = mpsc::channel();
        let (utx, rx) = mpsc::channel();
        let mut scan = None;
        if usb {
            let t = tx.clone();
            if let Err(e) = link::watch(move |p| t.send(Cmd::Plug(p)).is_ok()) {
                let _ = utx.send(Up::Note(
                    format!("no USB hotplug ({e}): looking every 2 s"),
                    true,
                ));
                scan = Some(Instant::now());
            }
        }
        let w = W {
            tx: tx.clone(),
            up: utx,
            wake: Box::new(wake),
            connect,
            auto,
            cam: None,
            opening: None,
            tap,
            sid: 0,
            info: Info::default(),
            sent: HashSet::new(),
            cache,
            keys: HashMap::new(),
            todo: VecDeque::new(),
            fly: vec![],
            stats: Stats::default(),
            t0: None,
            q,
            cur: None,
            relist: None,
            retry: None,
            scan,
            watch: None,
            look: None,
            clk: None,
            sync: true,
            due: false,
            lost: false,
            told: false,
            tees: RefCell::default(),
            album: None,
            deferred: false,
            quiet: false,
            shy: None,
            lane: None,
            lane_cur: None,
            del: None,
            wait: VecDeque::new(),
        };
        let th = thread::Builder::new()
            .name("x5-camera".into())
            .spawn(move || w.run(crx))
            .expect("camera thread");
        Worker {
            tx,
            rx,
            th: Some(th),
        }
    }

    /// No thread: the commands go to `tx`, the reports come from `rx` (a test standing in for the worker).
    #[cfg(any(test, feature = "sim"))]
    pub fn fake(tx: Sender<Cmd>, rx: Receiver<Up>) -> Worker {
        Worker { tx, rx, th: None }
    }
}

impl Drop for Worker {
    /// Closes the session cleanly before the app goes.
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        if let Some(h) = self.th.take() {
            let _ = h.join();
        }
    }
}

/// Thumbnails in flight.
const FLY: usize = 3;

/// URIs a DELETE_FILES carries at most: the app's delete (and a headless host's asked one, on a worker of its own), and
/// an asked one beside the app's queue (an agent's on the app's worker: a few, so the app's Disconnect waits for a
/// short request at most).
const BATCH: usize = 200;
const ASKED: usize = 10;

/// How often the bus is looked at when there are no hotplug events.
const SCAN: Duration = Duration::from_secs(2);

/// How long a [`Cmd::Claim`] opens before its Connecting is said: a claim another process holds is refused sooner.
pub const SHY: Duration = Duration::from_millis(300);

/// Capture states that put the files off limits: the video ones (wire 1 `RECORDING` is one). Photos, the self-timer and
/// pre-recording leave the files alone.
fn rec(state: i32) -> bool {
    matches!(state, 1 | 2 | 7 | 9 | 11..=13 | 17 | 18 | 20..=24 | 29..=31 | 33)
}

struct W {
    tx: Sender<Cmd>,
    up: Sender<Up>,
    wake: Box<dyn Fn() + Send>,
    connect: Connect,
    auto: Arc<AtomicBool>,
    cam: Option<Camera>,
    /// a connection syncing (dropping it cancels the sync)
    opening: Option<link::Opening>,
    tap: Taps,
    /// session number: events of an earlier session are dropped
    sid: u32,
    info: Info,
    /// thumbnails sent this session
    sent: HashSet<String>,
    cache: Cache,
    /// the album's items: key → thumbnail URI and cache file
    keys: HashMap<String, (String, Option<PathBuf>)>,
    /// thumbnails to get by item key
    todo: VecDeque<String>,
    fly: Vec<(String, Option<PathBuf>, link::Pending<Vec<u8>>)>,
    stats: Stats,
    t0: Option<Instant>,
    q: dl::Shared,
    cur: dl::Cur,
    relist: Option<Instant>,
    retry: Option<Instant>,
    /// next look at the bus, without hotplug events
    scan: Option<Instant>,
    /// where cards get mounted; the next look at the mount table
    watch: Option<disk::Watch>,
    look: Option<Instant>,
    clk: Option<Clk>,
    /// the connection opening, or the session up, sets the camera clock (its retries and reconnects do too)
    sync: bool,
    /// the session just up sets the clock once its settings and capture state are read ([`Info::acting`] meanwhile)
    due: bool,
    /// the last session's link was lost, not closed: the next automatic connect is its reconnect
    lost: bool,
    /// said once that the camera clock is left alone (no IANA zone known here)
    told: bool,
    /// copies of every report ([`Cmd::Tee`])
    tees: RefCell<Tees<Up>>,
    /// the album sent last and when its listing began: a new tee's first
    album: Option<(Vec<Item>, Instant)>,
    /// a camera plugged in for the app while [`Tap::defer`] was set: connected once it is cleared, unless a connect
    /// began meanwhile
    deferred: bool,
    /// the connection opening is a [`Cmd::Claim`]: a refusal by another process's claim is not noted; its Connecting
    /// not said yet, since then
    quiet: bool,
    shy: Option<Instant>,
    /// the agents' download queue and its running download ([`Cmd::Lane`])
    lane: Option<dl::Shared>,
    lane_cur: dl::Cur,
    /// the delete running in passes, and the camera changes sent meanwhile
    del: Option<Del>,
    wait: VecDeque<Cmd>,
}

/// A delete running in passes ([`W::pass`]), one request each.
struct Del {
    /// the asked command's number: its outcome in [`Up::Acted`], else a note
    n: Option<u64>,
    all: Vec<String>,
    /// this round's URIs: what a fresh listing still had after the rounds before
    left: Vec<String>,
    /// the next of them, the batch size, the rounds done
    i: usize,
    k: usize,
    round: u32,
    /// the next request not before
    next: Instant,
}

impl Del {
    /// A round's batch size: [`ASKED`] for an asked delete (number `n`) beside the app's queue (`lane`), else
    /// [`BATCH`] (the app's own, and a headless host's on its own worker).
    fn batch(n: Option<u64>, lane: bool) -> usize {
        match n {
            Some(_) if lane => ASKED,
            _ => BATCH,
        }
    }
}

/// How a delete ended: through (its rounds run), a request or a listing failed (the URI a request of one failed
/// for), stopped early (why).
enum Fin {
    Through,
    Failed(Error, Option<String>),
    Stopped(String),
}

/// A clock sync in flight: the answers to come, the first error, whether one did not come or came
/// garbled (a timeout, the link gone, an undecodable reply), the note for success, and a connect's notes, which wait
/// for it.
struct Clk {
    p: Vec<link::Pending<pb::WriteSettingsReply>>,
    err: Option<Error>,
    lost: bool,
    ok: String,
    conn: Vec<(String, bool)>,
}

/// Unix time, the favourite timestamp (unix + the zone's standard offset, no DST), offset from UTC in s, IANA zone (TZ,
/// else the /etc/localtime link), local time as text.
#[cfg(unix)]
pub fn clock() -> (u64, i64, i32, String, String) {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let at = |t: u64| {
        // SAFETY: localtime_r only writes the tm it is given.
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&(t as libc::time_t), &mut tm);
            tm
        }
    };
    let tm = at(t);
    let off = tm.tm_gmtoff as i32;
    // DST adds to the standard offset and lasts under 9 months: one of four samples a quarter apart is outside it
    let std = (0..4)
        .map(|q| at(t + q * 91 * 86400).tm_gmtoff)
        .min()
        .unwrap_or(0);
    let tz = std::env::var("TZ")
        .ok()
        .map(|s| s.trim_start_matches(':').to_owned())
        .filter(|s| s.contains('/'))
        .or_else(|| {
            let p = std::fs::read_link("/etc/localtime").ok()?;
            Some(p.to_str()?.split_once("zoneinfo/")?.1.to_owned())
        })
        .unwrap_or_else(|| "UTC".into());
    let s = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    );
    (t, t as i64 + std, off, tz, s)
}

/// Unix time, the favourite timestamp (unix + standard offset), offset from UTC in s, both from the system's zone
/// rules (Windows: `GetTimeZoneInformation`; none known: UTC), IANA zone, local time as text (unix time + offset).
/// Windows names its zone in its own terms; its calendar (WinRT) gives the IANA name. Without one (that call failed,
/// or not Windows) the zone is empty, as none is made up, and the worker leaves the camera clock alone.
#[cfg(not(unix))]
pub fn clock() -> (u64, i64, i32, String, String) {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    #[cfg(windows)]
    let ((std, off), tz) = (zone(), iana_time_zone::get_timezone().unwrap_or_default());
    #[cfg(not(windows))]
    let ((std, off), tz) = ((0, 0), String::new());
    (
        t,
        t as i64 + std as i64,
        off,
        tz,
        stamp(t as i64 + off as i64),
    )
}

/// Seconds since 1970 as a date and time, `YYYY-MM-DD hh:mm:ss`, proleptic Gregorian (no libc to ask outside unix).
#[cfg(any(not(unix), test))]
fn stamp(t: i64) -> String {
    let (d, s) = (t.div_euclid(86400), t.rem_euclid(86400));
    // days from 0000-03-01 in 400-year eras, so the leap day ends a year (H. Hinnant's civil_from_days)
    let z = d + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let (h, mi, se) = (s / 3600, s / 60 % 60, s % 60);
    format!("{y:04}-{m:02}-{day:02} {h:02}:{mi:02}:{se:02}")
}

/// The standard and the current offset from UTC in s: UTC = local + bias (minutes), the standard or daylight bias
/// added to it; (0, 0) when the call fails.
#[cfg(windows)]
fn zone() -> (i32, i32) {
    /// TIME_ZONE_INFORMATION; the dates are SYSTEMTIMEs, 8 u16 each.
    #[repr(C)]
    struct Tzi {
        bias: i32,
        std_name: [u16; 32],
        std_date: [u16; 8],
        std_bias: i32,
        dst_name: [u16; 32],
        dst_date: [u16; 8],
        dst_bias: i32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTimeZoneInformation(tzi: *mut Tzi) -> u32;
    }
    // SAFETY: the call only writes the struct it is given, which is plain data of the documented layout.
    let (id, z) = unsafe {
        let mut z: Tzi = std::mem::zeroed();
        (GetTimeZoneInformation(&mut z), z)
    };
    let s = -(z.bias + z.std_bias) * 60;
    match id {
        0xffff_ffff => (0, 0),
        2 => (s, -(z.bias + z.dst_bias) * 60),
        _ => (s, s),
    }
}

/// The note of a lost link: the camera disconnected, and why as far as the link can tell.
fn lost(e: &Error) -> String {
    let why = match e {
        // a packet out it did not take (5 s over USB), as an X5 did before it left app mode
        Error::Io(x) if x.kind() == std::io::ErrorKind::TimedOut => {
            "it stopped taking data (timed out)".into()
        }
        Error::Timeout => "nothing came from it for 30 s".into(),
        Error::NoDevice => "it left USB".into(),
        e => e.to_string(),
    };
    format!("link lost: the camera disconnected, {why}")
}

/// Level in % (the X5 reports 0..100 with scale 0) and whether it charges.
pub fn level(b: &pb::Battery) -> (u32, bool) {
    let l = match b.scale {
        0 => b.level,
        s => b.level * 100 / s,
    };
    (l, b.power == pb::battery::Power::Adapter as i32)
}

/// Low enough to warn, on every screen: 20 % or less and not charging. The X5 shut down at level 9 (2026-10-23), so
/// its gauge's last tenth is not to be trusted; twice that leaves time to stop or plug it in.
pub fn low(b: &pb::Battery) -> bool {
    let (l, c) = level(b);
    l <= 20 && !c
}

/// Too low to start a recording or timelapse: 5 % or less and not charging.
pub fn empty(b: &pb::Battery) -> bool {
    let (l, c) = level(b);
    l <= 5 && !c
}

pub fn battery(b: &pb::Battery) -> String {
    let (l, c) = level(b);
    match (c, low(b)) {
        (true, _) => format!("{l} %, charging"),
        (_, true) => format!("{l} %, low"),
        _ => format!("{l} %"),
    }
}

impl W {
    /// A report, to the tees too.
    fn send(&self, u: Up) {
        self.tee(&u);
        let _ = self.up.send(u);
        (self.wake)()
    }

    /// A report to the tees only.
    fn tee(&self, u: &Up) {
        self.tees.borrow_mut().send(u)
    }

    fn info(&mut self) {
        self.info.acting = self.acts();
        self.send(Up::Info(self.info.clone()))
    }

    /// Whether something of the app's own runs that a Disconnect would cut off ([`Info::acting`]).
    fn acts(&self) -> bool {
        self.sync && self.info.conn == Conn::Connecting
            || self.due
            || self.clk.is_some()
            || self.del.as_ref().is_some_and(|d| d.n.is_none())
    }

    /// Reports [`Info::acting`] if it changed (a delete of the app's or a clock sync begun or ended).
    fn acting(&mut self) {
        if self.acts() != self.info.acting {
            self.info()
        }
    }

    fn note(&self, s: impl Into<String>, err: bool) {
        self.send(Up::Note(s.into(), err))
    }

    /// The album, kept for a tee that comes later.
    fn albums(&mut self, v: Vec<Item>, t: Instant) {
        self.album = Some((v.clone(), t));
        self.send(Up::Album(v, t))
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        self.cache.trim(self.cache.cap);
        'run: loop {
            let busy = !self.fly.is_empty()
                || self.opening.is_some()
                || (self.cam.is_some() || self.info.src.is_some()) && !self.todo.is_empty()
                || self.cur.is_some()
                || self.lane_cur.is_some()
                || self.del.is_some()
                || self.relist.is_some()
                || self.retry.is_some()
                || self.clk.is_some();
            let t = Duration::from_millis(if busy { 15 } else { 250 });
            match rx.recv_timeout(t) {
                Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(c) => self.cmd(c),
                Err(RecvTimeoutError::Timeout) => {}
            }
            // between a delete's passes: every command waiting
            while self.del.is_some() {
                match rx.try_recv() {
                    Ok(Cmd::Quit) | Err(TryRecvError::Disconnected) => break 'run,
                    Ok(c) => self.cmd(c),
                    Err(TryRecvError::Empty) => break,
                }
            }
            self.tick();
        }
        self.del_end(Fin::Stopped("the camera worker ended".into()));
        for c in std::mem::take(&mut self.wait) {
            if let Cmd::Ask { n, .. } = c {
                self.send(Up::Acted(n, Err("the camera worker ended".into())))
            }
        }
        // the running downloads back in their queues, stopped (a card import's copy would go on writing its `.part`)
        self.q.lock().unwrap().quit();
        if let Some(l) = &self.lane {
            l.lock().unwrap().quit()
        }
        self.close();
        // the ends of the running downloads go into their queues before they are saved; nothing new starts
        for _ in 0..200 {
            if self.cur.is_none() && self.lane_cur.is_none() {
                break;
            }
            dl::end(&mut self.q.lock().unwrap(), &mut self.cur);
            if let Some(l) = &self.lane {
                dl::end(&mut l.lock().unwrap(), &mut self.lane_cur);
            }
            thread::sleep(Duration::from_millis(10));
        }
        self.q.lock().unwrap().save();
        if let Some(l) = &self.lane {
            l.lock().unwrap().save()
        }
    }

    fn tick(&mut self) {
        if let Some(r) = self.opening.as_mut().and_then(link::Opening::poll) {
            self.opening = None;
            self.opened(r);
        }
        // a look at the claim that got past it: its Connecting said now
        if self.shy.is_some_and(|t| t.elapsed() >= SHY) {
            self.shy = None;
            self.info()
        }
        if let Some(k) = &mut self.clk {
            k.p.retain(|p| {
                p.poll()
                    .map(|r| {
                        k.lost |= r.as_ref().is_err_and(|e| !matches!(e, Error::Status(..)));
                        k.err = k.err.take().or(r.err())
                    })
                    .is_none()
            });
            if k.p.is_empty() {
                let Clk {
                    err,
                    lost,
                    ok,
                    mut conn,
                    ..
                } = self.clk.take().unwrap();
                self.acting();
                // the clock as set, for the Clock row (the connect read the settings before the sync), also after a
                // refusal: one of the zone alone leaves the clock set. Not after an answer that never came or came
                // garbled: on a silent camera READ_SETTINGS would hold the worker until its own timeout
                if !lost {
                    self.opts()
                }
                match (err, conn.first_mut()) {
                    (Some(e), _) => conn.push((format!("time sync: {e}"), true)),
                    (None, Some(c)) => c.0 = format!("{}; {ok}", c.0),
                    (None, None) => conn.push((ok, false)),
                }
                for (s, e) in conn {
                    self.note(s, e)
                }
            }
        }
        let now = Instant::now();
        if self.scan.is_some_and(|t| now >= t) {
            self.scan = Some(now + SCAN);
            let p = link::scan();
            if self.info.plug != Some(p) {
                self.cmd(Cmd::Plug(p))
            }
        }
        if let Some(w) = &self.watch
            && self.look.is_none_or(|t| now >= t)
        {
            self.look = Some(now + SCAN);
            let v = w.vols();
            if v != self.info.disk {
                let gone =
                    (self.info.src.as_ref()).is_some_and(|r| !v.iter().any(|x| x.root == *r));
                // a card that appears while no camera is connected and no other card shown: the album shows it
                let new = if self.cam.is_none() && self.info.src.is_none() {
                    v.iter()
                        .find(|x| !self.info.disk.contains(x) && x.auto_show())
                        .map(|x| x.root.clone())
                } else {
                    None
                };
                self.info.disk = v;
                match (gone, new) {
                    (true, _) => {
                        self.source(None);
                        self.note("the card was removed", false)
                    }
                    (_, Some(r)) => {
                        self.note(format!("card mounted at {path}", path = r.display()), false);
                        self.source(Some(r))
                    }
                    _ => self.info(),
                }
            }
        }
        if self.retry.is_some_and(|t| now >= t) {
            self.retry = None;
            if self.info.plug == Some(Plug::App) && self.auto.load(Relaxed) {
                self.connect(self.sync)
            }
        }
        // the connect the plug would have made, once X5Desk's window's takeover no longer defers it
        if self.deferred && !self.tap.lock().unwrap().defer {
            self.deferred = false;
            if self.info.plug == Some(Plug::App) && self.auto.load(Relaxed) {
                self.plugged()
            }
        }
        // not while a delete runs: its end lists
        if self.del.is_none() && self.relist.is_some_and(|t| now >= t) {
            self.album()
        }
        self.thumbs();
        // no new download while the camera captures; one camera transfer at a time across both queues, the app's
        // first: a queue starts one only while the other runs nothing, and the lane's end is collected before the
        // app's turn, so a download of the app's waiting goes before the lane's next
        let c = self.cam.as_ref().filter(|_| !self.info.busy);
        let lane =
            (self.lane.as_ref()).and_then(|l| dl::end(&mut l.lock().unwrap(), &mut self.lane_cur));
        if let Some(p) = lane {
            self.tee(&Up::Done(p))
        }
        let c1 = c.filter(|_| self.lane_cur.is_none());
        if let Some(p) = dl::step(&self.q, c1, &self.info.disk, &mut self.cur) {
            self.send(Up::Done(p))
        }
        if let Some(l) = &self.lane {
            let c2 = c.filter(|_| self.cur.is_none());
            // the agents' files: never in the app's own reports
            if let Some(p) = dl::step(l, c2, &self.info.disk, &mut self.lane_cur) {
                self.tee(&Up::Done(p))
            }
        }
        self.pass();
        // the camera changes that waited for a delete's end
        while self.del.is_none()
            && let Some(c) = self.wait.pop_front()
        {
            self.act(c)
        }
    }

    /// The camera captures: the running downloads of both queues go back to them with what arrived.
    fn hold(&self) {
        self.q.lock().unwrap().hold();
        if let Some(l) = &self.lane {
            l.lock().unwrap().hold()
        }
    }

    /// Lets go of the agents' queue: its running download stopped back into it, its end waited for up to 2 s (as at
    /// the worker's end; one that does not end by then was told to stop), then saved.
    fn unlane(&mut self) {
        let Some(l) = self.lane.take() else { return };
        l.lock().unwrap().quit();
        for _ in 0..200 {
            if let Some(p) = dl::end(&mut l.lock().unwrap(), &mut self.lane_cur) {
                self.tee(&Up::Done(p))
            }
            if self.lane_cur.is_none() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        self.lane_cur = None;
        l.lock().unwrap().save();
    }

    fn cmd(&mut self, c: Cmd) {
        match c {
            Cmd::Plug(p) => {
                self.info.plug = Some(p);
                self.deferred &= p == Plug::App;
                self.info();
                if p == Plug::App && self.cam.is_none() && self.auto.load(Relaxed) {
                    if self.tap.lock().unwrap().defer {
                        // X5Desk's window's agents' host takes the endpoint over first: the camera may be held by
                        // the host it takes over from, which lets go of it then (a refused claim is not retried);
                        // a connect opening stands for this one, as the plug's would not start beside it
                        self.deferred |= self.opening.is_none()
                    } else {
                        self.plugged()
                    }
                }
            }
            Cmd::Connect { clock } => self.connect(clock),
            Cmd::Claim => self.open(true, true),
            Cmd::Disconnect => {
                if self.opening.take().is_some() {
                    (self.lost, self.shy) = (false, None);
                    (self.info.conn, self.info.since) = (Conn::Off, None);
                    self.info();
                    self.note("connection canceled", false)
                } else if self.cam.is_some() {
                    self.close();
                    self.note("disconnected", false);
                    self.del_end(Fin::Stopped("disconnected".into()))
                }
            }
            Cmd::Refresh => {
                self.opts();
                self.album()
            }
            // first, also ones sent before that the UI let go of
            Cmd::Want(ks) => {
                self.todo.retain(|k| !ks.contains(k));
                for k in ks.into_iter().rev() {
                    if self.keys.contains_key(&k) && !self.fly.iter().any(|f| f.0 == k) {
                        self.todo.push_front(k)
                    }
                }
            }
            Cmd::Ev(s, e) if s == self.sid => self.event(e),
            Cmd::Ev(..) | Cmd::Quit => {}
            Cmd::Watch(w) => (self.watch, self.look) = (Some(w), None),
            Cmd::Source(r) => self.source(r),
            Cmd::Wifi { ip, id, clock } => {
                if self.cam.is_some() || self.opening.is_some() {
                    return self.note("disconnect the camera first", true);
                }
                (self.retry, self.sync, self.quiet) = (None, clock, false);
                let i = &mut self.info;
                (i.conn, i.since, i.net, i.held) =
                    (Conn::Connecting, Some(Instant::now()), true, false);
                self.info();
                self.note(format!("connecting over Wi-Fi to {ip}"), false);
                self.opening = Some(Camera::wifi(ip, &id));
            }
            Cmd::Tee(t) => {
                let _ = t.send(Up::Info(self.info.clone()));
                if let Some((v, at)) = &self.album {
                    let _ = t.send(Up::Album(v.clone(), *at));
                }
                self.tees.get_mut().add(t)
            }
            Cmd::Lane(l, ack) => {
                self.unlane();
                self.lane = l;
                let _ = ack.send(());
            }
            c => self.act(c),
        }
    }

    /// A camera plugged in for the app is the app's to connect, with the clock; one back on the bus after a lost link
    /// (a glitch re-enumerates it), or while a retry waits, is that session's reconnect.
    fn plugged(&mut self) {
        let re = self.lost || self.retry.is_some();
        self.connect(!re || self.sync)
    }

    /// Starts a connection, which sets the camera clock if `clock`; [`W::tick`] takes it once the camera synced.
    fn connect(&mut self, clock: bool) {
        self.open(clock, false)
    }

    /// [`W::connect`]; `quiet`: a [`Cmd::Claim`]. Any connect begun stands for a deferred plug's.
    fn open(&mut self, clock: bool, quiet: bool) {
        self.deferred = false;
        if self.cam.is_some() || self.opening.is_some() {
            return;
        }
        (self.retry, self.sync, self.quiet) = (None, clock, quiet);
        let i = &mut self.info;
        (i.conn, i.since, i.net, i.held) = (Conn::Connecting, Some(Instant::now()), false, false);
        match quiet {
            true => self.shy = Some(Instant::now()),
            false => self.info(),
        }
        self.opening = Some((self.connect)());
    }

    fn opened(&mut self, r: link::Result<(Camera, Receiver<Event>)>) {
        let t = self.info.since.take().unwrap_or_else(Instant::now);
        self.shy = None;
        match r.and_then(|(c, ev)| Ok((c.identify().wait()?, c, ev))) {
            Ok((id, c, ev)) => {
                self.sid += 1;
                let (tx, s, tap) = (self.tx.clone(), self.sid, self.tap.clone());
                let _ = thread::Builder::new()
                    .name("x5-events".into())
                    .spawn(move || {
                        for e in ev {
                            // the live preview's packets go straight to the Capture screen, a copy of each note too
                            let e = match e {
                                Event::Frame(f) => {
                                    let t = tap.lock().unwrap();
                                    if let Some(x) = &t.frames
                                        && x.try_send(f).is_err()
                                    {
                                        t.lost.fetch_add(1, Relaxed);
                                    }
                                    continue;
                                }
                                Event::Note(n) => {
                                    if let Some(f) = &tap.lock().unwrap().notes {
                                        f(&n)
                                    }
                                    Event::Note(n)
                                }
                                e => e,
                            };
                            if tx.send(Cmd::Ev(s, e)).is_err() {
                                break;
                            }
                        }
                    });
                let ms = t.elapsed().as_secs_f64() * 1e3;
                let ms = format_args!("{ms:.0}");
                let mut conn = vec![(
                    format!("connected to {model} in {ms} ms", model = id.model),
                    false,
                )];
                if let Some(b) = id.battery.as_ref().filter(|b| low(b)) {
                    conn.push((
                        format!("{level}: charge the camera", level = battery(b)),
                        true,
                    ))
                }
                (self.info.battery, self.info.id) = (id.battery, Some(id));
                // the app's connect goes on until its clock sync is answered
                (self.info.conn, self.due) = (Conn::On, self.sync);
                self.info.tries += 1;
                self.cam = Some(c.clone());
                // on every USB and Wi-Fi connect: settings and capture status, then the clock (its answers not waited
                // for, a refusal leaves the session up), then the Capture screen and the listing. A connect that leaves
                // the clock has its notes after the listing
                self.opts();
                let st = c.capture_status().wait();
                let conn = match self.sync {
                    true => self.time(&c, conn),
                    false => conn,
                };
                {
                    let mut tp = self.tap.lock().unwrap();
                    (tp.cam, tp.sid) = (Some(c), self.sid);
                }
                self.list(Some(st));
                for (s, e) in conn {
                    self.note(s, e)
                }
            }
            Err(e) => {
                self.info.conn = Conn::Off;
                self.info.tries += 1;
                self.info.held = e.in_use();
                self.info();
                // another client holds the session: it may let go
                if matches!(e, Error::Busy) && self.auto.load(Relaxed) {
                    self.retry = Some(Instant::now() + Duration::from_secs(5))
                }
                let m = match e {
                    Error::Silent(_) if self.info.net => {
                        format!("the camera took the Wi-Fi connection but does not answer ({e})")
                    }
                    Error::Silent(_) => format!(
                        "the X5 is in app mode but does not answer ({e}): it may be asleep or hung. Wake it with \
                         its power button, or unplug and replug it, then press Connect"
                    ),
                    e => format!("connect: {e}"),
                };
                // a look at the claim: the window says why
                if !(self.quiet && self.info.held) {
                    self.note(m, true)
                }
            }
        }
    }

    /// Ends the session cleanly (or cancels the connection syncing): a running download keeps its partial data and
    /// goes back to the queue.
    fn close(&mut self) {
        (self.opening, self.lost, self.shy) = (None, false, None);
        if let Some(c) = self.cam.take() {
            let _ = c.close().wait();
        }
        self.reset()
    }

    /// The session gone. A delete running is the caller's to stop after its own note ([`W::del_end`]).
    fn reset(&mut self) {
        (self.cam, self.clk, self.due) = (None, None, false);
        {
            let mut t = self.tap.lock().unwrap();
            t.cam = None;
            t.sid = t.sid.max(self.sid) + 1;
        }
        self.sid += 1;
        // a card's album stays
        if self.info.src.is_none() {
            (self.todo, self.fly, self.relist, self.t0) = Default::default();
            self.sent.clear();
            self.keys.clear();
            self.album = None;
        }
        let i = &mut self.info;
        *i = Info {
            plug: i.plug,
            tries: i.tries,
            disk: std::mem::take(&mut i.disk),
            src: i.src.take(),
            ..Default::default()
        };
        self.info();
    }

    /// Shows a card's album (its mount point) or the camera's.
    fn source(&mut self, r: Option<PathBuf>) {
        (self.todo, self.fly, self.relist, self.t0) = Default::default();
        self.sent.clear();
        self.keys.clear();
        self.album = None;
        self.info.src = r;
        self.info();
        self.album()
    }

    /// Battery, storage, Wi-Fi and clock.
    fn opts(&mut self) {
        let Some(c) = &self.cam else { return };
        use pb::Setting::*;
        match c.settings(&[Battery, Storage, Wifi, Clock]).wait() {
            Ok(o) => {
                let i = &mut self.info;
                i.battery = o.battery.or(i.battery.take());
                i.storage = o.storage;
                i.wifi = o.wifi.map(|w| (w.ssid, w.password));
                i.skew = (o.clock > 0).then(|| (o.clock as i64).saturating_sub(clock().0 as i64));
            }
            Err(e) => self.note(format!("settings: {e}"), true),
        }
        self.info();
    }

    /// Sets the camera clock and zone to this computer's with two WRITE_SETTINGS, its answers not waited for:
    /// [`W::tick`] notes them, after `conn` and the notes of a sync still in flight, and reads the settings again once
    /// the camera answered both, a refusal too (not after a garbled answer). Without an IANA zone ([`clock`]: none)
    /// the camera keeps its clock, said once: then `conn` comes back for the caller to note.
    fn time(&mut self, c: &Camera, mut conn: Vec<(String, bool)>) -> Vec<(String, bool)> {
        self.due = false;
        let (t, _, off, tz, s) = clock();
        if tz.is_empty() {
            if !std::mem::replace(&mut self.told, true) {
                let s = "camera clock not set: no IANA time zone known on this system";
                conn.push((s.into(), false))
            }
            self.acting();
            return conn;
        }
        let mut v = self.clk.take().map_or(vec![], |k| k.conn);
        v.extend(conn);
        self.clk = Some(Clk {
            p: c.set_time(t, off, &tz).into(),
            err: None,
            lost: false,
            ok: format!("camera clock set to {s} ({tz})"),
            conn: v,
        });
        self.acting();
        vec![]
    }

    /// Lists the card's or the camera's files (not while it records) and queues the thumbnails not sent yet. Camera
    /// files whose names are no safe file names ([`album::safe`]) are left out, in a note.
    fn album(&mut self) {
        self.list(None)
    }

    /// [`W::album`] with the camera's capture status if it was just read.
    fn list(&mut self, st: Option<link::Result<pb::CaptureStatus>>) {
        self.relist = None;
        let t = Instant::now();
        if let Some(r) = self.info.src.clone() {
            match disk::list(&r) {
                Ok(v) => self.show(v, t),
                Err(e) => self.note(format!("{}: {e}", r.display()), true),
            }
            return;
        }
        let Some(c) = self.cam.clone() else {
            return self.albums(vec![], t);
        };
        let r = (|| {
            if rec(st.unwrap_or_else(|| c.capture_status().wait())?.state) {
                return Ok(None);
            }
            use pb::{Media as M, Volume::Camera as L};
            let mut u = c.files(M::VideoPhoto, L).wait()?;
            u.extend(c.files(M::Raw, L).wait()?);
            // a host joins the names to its download folder: one that is no safe file name stays out of the album
            let bad: Vec<String> = u.extract_if(.., |u| !album::safe(album::name(u))).collect();
            let fi = c.file_infos(L).wait()?;
            // not part of every firmware
            let ed = c.favorites().wait().unwrap_or_default();
            Ok::<_, Error>(Some((album::group(&u, &fi, &ed), bad)))
        })();
        match r {
            Ok(None) => {
                self.info.busy = true;
                self.hold();
                self.info();
                self.note(
                    "the camera is recording: its files are listed once it stops",
                    false,
                )
            }
            Ok(Some((v, bad))) => {
                if !bad.is_empty() {
                    let n = bad.len();
                    let s = &bad[..n.min(3)];
                    self.note(
                        format!(
                            "album: {n} files left out, their names are no safe file names: {s:?}"
                        ),
                        true,
                    )
                }
                if self.info.busy {
                    self.info.busy = false;
                    self.info()
                }
                self.show(v, t)
            }
            Err(e) => self.note(format!("album: {e}"), true),
        }
    }

    /// Hands a listing listed since `t` to the UI and queues the thumbnails it does not have yet: a card's from
    /// its files (keyed by their path), the camera's by URI.
    fn show(&mut self, v: Vec<Item>, t: Instant) {
        self.stats = Stats {
            list_ms: t.elapsed().as_secs_f64() * 1e3,
            ..Default::default()
        };
        let (sn, r) = match &self.info.src {
            // cards have no serial: the cache key's path, size and date tell their files apart
            Some(r) => ("card", Some(r)),
            None => (self.info.id.as_ref().map_or("", |i| &i.serial[..]), None),
        };
        self.keys = v
            .iter()
            .map(|it| {
                let u = match r {
                    Some(r) => r.join(&it.uris[0][1..]).to_string_lossy().into_owned(),
                    None => it.uris[0].clone(),
                };
                (it.key.clone(), (u, self.cache.path(sn, it)))
            })
            .collect();
        self.todo = v
            .iter()
            .filter(|it| !self.sent.contains(&it.key) && !self.fly.iter().any(|f| f.0 == it.key))
            .map(|it| it.key.clone())
            .collect();
        self.t0 = Some(Instant::now());
        self.albums(v, t);
    }

    /// Cache hits (a batch per turn), then the camera with [`FLY`] requests in flight.
    fn thumbs(&mut self) {
        let mut n = 0;
        while self.fly.len() < FLY && n < 16 {
            let Some(k) = self.todo.pop_front() else {
                break;
            };
            let Some((u, p)) = self.keys.get(&k) else {
                continue;
            };
            if let Some(t) = p.as_deref().and_then(Cache::get) {
                self.stats.cached += 1;
                n += 1;
                self.sent.insert(k.clone());
                self.send(Up::Thumb(k, Some((t.0, t.1, Arc::new(t.2)))));
            } else if self.info.src.is_some() {
                // a card: the trailer's picture, read here (a few ms), four a turn
                let t = disk::thumb(Path::new(u));
                if let (Some((w, h, px)), Some(p)) = (&t, p) {
                    Cache::put(p, *w, *h, px)
                }
                self.stats.cam += 1;
                n += 4;
                self.sent.insert(k.clone());
                self.send(Up::Thumb(k, t.map(|(w, h, px)| (w, h, Arc::new(px)))));
            } else if let Some(c) = &self.cam {
                self.fly.push((k, p.clone(), c.thumbnail(u)));
            } else {
                self.todo.push_front(k);
                break;
            }
        }
        let mut i = 0;
        while i < self.fly.len() {
            let Some(r) = self.fly[i].2.poll() else {
                i += 1;
                continue;
            };
            let (k, p, _) = self.fly.swap_remove(i);
            let t = r.ok().and_then(|b| {
                self.stats.cam += 1;
                self.stats.bytes += b.len();
                album::thumb(&b)
            });
            if let (Some((w, h, px)), Some(p)) = (&t, &p) {
                Cache::put(p, *w, *h, px)
            }
            self.sent.insert(k.clone());
            self.send(Up::Thumb(k, t.map(|(w, h, px)| (w, h, Arc::new(px)))));
        }
        if self.todo.is_empty()
            && self.fly.is_empty()
            && let Some(t) = self.t0.take()
        {
            self.stats.secs = t.elapsed().as_secs_f64();
            self.send(Up::Stats(self.stats));
        }
    }

    fn event(&mut self, e: Event) {
        let soon = Some(Instant::now() + Duration::from_millis(800));
        match e {
            Event::Note(Note::Battery(b)) => {
                self.info.battery = Some(b);
                self.info()
            }
            Event::Note(Note::BatteryLow(b)) => {
                self.note(
                    format!(
                        "{}: charge the camera, it shuts down when empty",
                        battery(&b)
                    ),
                    true,
                );
                self.info.battery = Some(b);
                self.info()
            }
            Event::Note(Note::Card(_) | Note::CardFull | Note::Volume(_)) => {
                self.opts();
                self.relist = soon
            }
            // new, deleted or re-flagged files (8284: favourite change)
            Event::Note(
                Note::Delete(_)
                | Note::Stopped(_)
                | Note::Photo(_)
                | Note::Split(_)
                | Note::Other(8284, _),
            ) => self.relist = soon,
            Event::Note(Note::Capture(s)) => {
                let b = rec(s.state);
                if self.info.busy && !b {
                    self.relist = soon
                }
                if b {
                    self.hold()
                }
                self.info.busy = b;
                self.info()
            }
            Event::Note(Note::Shutdown(_)) => {
                self.close();
                self.note("the camera shut down", false);
                self.del_end(Fin::Stopped("the camera shut down".into()))
            }
            Event::Closed(e) => {
                self.reset();
                self.lost = true;
                let s = lost(&e);
                self.note(s.clone(), true);
                self.del_end(Fin::Stopped(s));
                if self.info.plug == Some(Plug::App) && self.auto.load(Relaxed) {
                    self.retry = Some(Instant::now() + Duration::from_secs(2))
                }
            }
            _ => {}
        }
    }

    /// The commands that change the camera (the app's screen asks the user first), one at a time: one sent while a
    /// delete runs waits for its end. An asked one ([`Cmd::Ask`]) answers in [`Up::Acted`] instead of a note.
    fn act(&mut self, c: Cmd) {
        if self.del.is_some() {
            return self.wait.push_back(c);
        }
        let (n, c) = match c {
            Cmd::Ask { n, c } => (Some(n), *c),
            c => (None, c),
        };
        // refused, nothing sent
        let no = |w: &W, s: String| match n {
            Some(n) => w.send(Up::Acted(n, Err(s))),
            None => w.note(s, true),
        };
        if n.is_some() && !matches!(c, Cmd::Delete(_) | Cmd::Fav(_)) {
            return no(self, "not a command to ask for".into());
        }
        let Some(cam) = self.cam.clone() else {
            return no(self, "not connected".into());
        };
        // an agents' host's delete beside the app's queue (a lane): never of what the app downloads, also when its
        // user queued it while the delete waited for another's end
        if let (Some(_), Some(_), Cmd::Delete(u)) = (n, &self.lane, &c) {
            let busy: Vec<&str> = {
                let q = self.q.lock().unwrap();
                let st = |x: &String| {
                    use dl::St::*;
                    (q.v.iter()).any(|d| d.uri == *x && matches!(d.st, Queued | Running | Paused))
                };
                u.iter().filter(|x| st(x)).map(|x| album::name(x)).collect()
            };
            if !busy.is_empty() {
                let s = format!(
                    "delete: X5Desk's window is downloading {busy:?} (its user's downloads): delete them once they \
                     are done there; nothing deleted"
                );
                return no(self, s);
            }
        }
        // noted once the camera answered, the settings read again if it took both
        if let Cmd::Time = c {
            if clock().3.is_empty() {
                return self.note("time sync: no IANA time zone known on this system", true);
            }
            return drop(self.time(&cam, vec![]));
        }
        // the files are off limits while it records, the album shows what it had. The camera is asked too: the note of
        // a capture just started can still be on its way, a card's album left the connect's status unread; a timelapse,
        // interval or starlapse running counts as well
        if let Cmd::Delete(_) = c {
            let st = match self.info.busy {
                true => Ok(None),
                false => cam.capture_status().wait().map(|s| Some(s.state)),
            };
            match st {
                Ok(Some(s)) if !capture::running(s) => {}
                Ok(s) => {
                    if s.is_some_and(rec) {
                        self.info.busy = true;
                        self.hold();
                        self.info()
                    }
                    return no(
                        self,
                        "delete: the camera is recording; delete once it stops".into(),
                    );
                }
                Err(e) => return no(self, format!("delete: capture status: {e}")),
            }
        }
        let r: link::Result<String> = match c {
            // its first pass from the tick, after the commands waiting in the channel: a Disconnect or Quit there stops
            // it with nothing sent (one that waited behind another delete starts in a tick: the next turn's then)
            Cmd::Delete(u) => {
                let next = Instant::now();
                let (all, left) = (u.clone(), u);
                let d = Del {
                    n,
                    all,
                    left,
                    i: 0,
                    k: Del::batch(n, self.lane.is_some()),
                    round: 0,
                    next,
                };
                self.del = Some(d);
                return self.acting();
            }
            // at most 100 per request; the newer timestamp wins on the camera; a failure ends it. `k` flags set
            Cmd::Fav(v) => {
                let ts = clock().1;
                let (mut k, mut err) = (0, None);
                for ch in v.chunks(100) {
                    let f = ch.iter().map(|(u, f)| pb::FavoriteFlag {
                        on: *f as u32,
                        path: u.clone(),
                        modified: ts,
                    });
                    match cam.set_favorites(f.collect()).wait() {
                        Ok(_) => k += ch.len(),
                        Err(e) => {
                            err = Some(e);
                            break;
                        }
                    }
                }
                let Some(n) = n else {
                    match err {
                        None => self.note(
                            format!("favorite flag set on {n} files", n = v.len()),
                            false,
                        ),
                        Some(e) => self.note(format!("favorites: {e}"), true),
                    }
                    self.opts();
                    return self.album();
                };
                let u: Vec<String> = v.into_iter().map(|x| x.0).collect();
                let mut a = Acted {
                    done: u[..k].to_vec(),
                    ..Default::default()
                };
                if let Some(e) = err {
                    let j = (k + 100).min(u.len());
                    let why = format!("favorites: {e}");
                    a.failed = (u[k..j].iter()).map(|x| (x.clone(), why.clone())).collect();
                    (a.left, a.stopped) = (u[j..].to_vec(), Some(why));
                }
                self.send(Up::Acted(n, Ok(a)));
                self.opts();
                return self.album();
            }
            Cmd::Format => cam
                .format(pb::Volume::Camera)
                .wait()
                .map(|_| "SD card formatted".into()),
            _ => return,
        };
        match r {
            Ok(s) => self.note(s, false),
            Err(e) => self.note(format!("format: {e}"), true),
        }
        self.opts();
        self.album();
    }

    /// One pass of the running delete once its time came: a batch of up to [`BATCH`] URIs ([`ASKED`] for an asked
    /// delete beside a lane) 150 ms after the request before, one by one from a batch that fails on (a failure of one
    /// ends it); at a round's end, in a pass of its own (a command sent during the round's last request goes first),
    /// the leftovers of a fresh listing go again, five rounds at most. A recording begun meanwhile stops it.
    fn pass(&mut self) {
        let Some(d) = &self.del else { return };
        if Instant::now() < d.next {
            return;
        }
        let Some(cam) = self.cam.clone() else {
            return self.del_end(Fin::Stopped("not connected".into()));
        };
        if self.info.busy {
            return self.del_end(Fin::Stopped("the camera started recording".into()));
        }
        let d = self.del.as_mut().unwrap();
        if d.i < d.left.len() {
            let ch = d.left[d.i..(d.i + d.k).min(d.left.len())].to_vec();
            match cam.delete(ch.clone()).wait() {
                Ok(_) => d.i += ch.len(),
                Err(e) if d.k == 1 => return self.del_end(Fin::Failed(e, Some(ch[0].clone()))),
                Err(_) => d.k = 1,
            }
            d.next = Instant::now() + Duration::from_millis(150);
            if d.i < d.left.len() {
                return;
            }
            // a single file's answer is trusted
            if d.left.len() == 1 {
                d.left.clear();
                return self.del_end(Fin::Through);
            }
            // the listing at once, in the next pass
            d.next = Instant::now();
            return;
        }
        let l = match listed(&cam) {
            Ok(l) => l,
            Err(e) => return self.del_end(Fin::Failed(e, None)),
        };
        let d = self.del.as_mut().unwrap();
        d.left.retain(|x| l.contains(x));
        d.round += 1;
        if d.left.is_empty() || d.round == 5 {
            return self.del_end(Fin::Through);
        }
        (d.i, d.k, d.next) = (0, Del::batch(d.n, self.lane.is_some()), Instant::now());
    }

    /// The running delete's end: its note, or its outcome under its number; a fresh album after it unless it stopped.
    /// What stops it from outside (a disconnect, the camera's shutdown, a lost link) calls this after its own note:
    /// the Camera pane shows the last note, the app's delete's stop note then. A stop's files answered this round
    /// count as done, not looked up again (the session may be gone; a host compares its next album).
    fn del_end(&mut self, f: Fin) {
        let Some(d) = self.del.take() else { return };
        self.acting();
        // the session gone with it: the camera changes that waited are refused first (not connected), so the stop
        // note stays the last, and counts the app's (the pane shows only the last note)
        let mut refused = 0;
        if matches!(f, Fin::Stopped(..)) && self.cam.is_none() {
            for c in std::mem::take(&mut self.wait) {
                refused += !matches!(c, Cmd::Ask { .. }) as usize;
                self.act(c)
            }
        }
        let all = d.all.len();
        let (stop, through) = (matches!(f, Fin::Stopped(..)), matches!(f, Fin::Through));
        let Some(n) = d.n else {
            let (s, e) = match f {
                Fin::Through => (
                    format!("deleted {} of {} files", all - d.left.len(), all),
                    false,
                ),
                Fin::Failed(e, _) => (format!("delete: {e}"), true),
                Fin::Stopped(why) => {
                    let k = all - d.left.len() + d.i;
                    let mut s = format!("delete: stopped after {k} of {all} files: {why}");
                    match refused {
                        0 => {}
                        1 => s += "; 1 camera change not sent",
                        r => s += &format!("; {r} camera changes not sent"),
                    }
                    (s, true)
                }
            };
            self.note(s, e);
            if !stop {
                self.opts();
                self.album();
            }
            return;
        };
        // gone after the rounds before; this round's: answered, failed, not tried
        let mut a = Acted {
            done: (d.all.iter())
                .filter(|x| !d.left.contains(x))
                .cloned()
                .collect(),
            ..Default::default()
        };
        let mut ans = match through {
            true => vec![],
            false => d.left[..d.i].to_vec(),
        };
        match f {
            Fin::Through => {
                let why = "still on the camera after five tries".to_string();
                a.failed = (d.left.iter()).map(|x| (x.clone(), why.clone())).collect();
            }
            Fin::Failed(e, Some(u)) => {
                a.failed = vec![(u, e.to_string())];
                a.left = d.left[d.i + 1..].to_vec();
                a.stopped = Some(format!("delete: {e}"));
            }
            // the listing after the round failed: its files answered, not seen gone
            Fin::Failed(e, None) => {
                let why = format!("its delete was answered; the listing after it failed: {e}");
                a.failed = ans.drain(..).map(|x| (x, why.clone())).collect();
            }
            Fin::Stopped(why) => {
                a.left = d.left[d.i..].to_vec();
                a.stopped = Some(why);
            }
        }
        a.done.extend(ans);
        self.send(Up::Acted(n, Ok(a)));
        if !stop {
            self.opts();
            self.album();
        }
    }
}

/// The camera's files, of every media type.
fn listed(c: &Camera) -> link::Result<HashSet<String>> {
    use pb::{Media as M, Volume::Camera as L};
    let mut l: HashSet<String> = c.files(M::VideoPhoto, L).wait()?.into_iter().collect();
    l.extend(c.files(M::Raw, L).wait()?);
    Ok(l)
}

#[cfg(test)]
mod tests;

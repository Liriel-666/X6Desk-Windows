//! The Insta360 X5's Bluetooth LE side: scan and identify cameras, wake one from standby, connect over GATT, and the
//! packet session on it: authorization, Wi-Fi mode and access-point credentials, station mode, any other request,
//! notifications.
//!
//! [`Ble`] owns one thread per adapter with a private tokio runtime (btleplug is async); nothing async leaves the
//! crate. Calls return [`Pending`], which the caller blocks on or polls. Advertisements, notifications, lost links and
//! (macOS) Bluetooth going off and on arrive on the [`Event`] receiver returned by [`Ble::open`]. A [`Camera`] is a
//! cheap, cloneable handle; the link closes on [`Camera::close`] or when the last handle is dropped, and that drop
//! waits (up to 5 s) until BlueZ has the link down: a process that exits right after an error must not leave the LE
//! link up.
//!
//! Waking a sleeping camera: [`Ble::wake_up`]. Its first part is the phone advertising, not a GATT operation ([`wake`],
//! BlueZ only); the rest is the BLE session up to the camera's Wi-Fi (8215).
//!
//! Status on real hardware (2026-10-24): scans find the X5 (it alternates two advertisements on one address, see
//! [`Adv`]). Connects go over LE, also after a dual-mode scan (`bluez`), and find the camera's pipe (`be80`: `be81`
//! read / write, `be82` notify, `be83` read), MTU 517. While the camera is attached over USB in app mode it
//! acknowledges every write and sends nothing. Unplugged, its first notification (a heartbeat, `07 00 00 00 05 00 00`)
//! comes at once, `READ_SETTINGS` and the Wi-Fi query answer, authorization succeeds and `ble_wake` can be set. In
//! standby (short press, screen dark) it keeps advertising `X5 <token>` and answers `READ_SETTINGS`. [`Ble::wake_up`]
//! (2026-10-25, camera asleep with Wi-Fi off): found at once, the connect takes about 35 s (the camera turns its Wi-Fi
//! on just before it completes, against under 1 s while its Wi-Fi still counts down), then authorized on the first ask
//! (never 7) and 8215; request 56 (standby mode, wake up) answers 400. The screen stays dark throughout: on an X5 the
//! wake-up brings up its radios and the session, never the display.

#[cfg(target_os = "linux")]
mod bluez;
mod io;
mod sess;
#[cfg(feature = "sim")]
mod sim;
#[cfg(target_os = "linux")]
mod wake;
mod wire;

pub use proto as pb;
#[cfg(feature = "sim")]
pub use sim::Sim;
pub use uuid::Uuid;
pub use wire::{ApState, Beacon};

use prost::Message;
use sess::Op;
use std::{
    fmt,
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// Message codes used on BLE: requests below 8192, notifications from 8192.
pub mod code {
    pub const WRITE_SETTINGS: u16 = 7;
    pub const READ_SETTINGS: u16 = 8;
    pub const OPEN_WIFI: u16 = 33;
    pub const CLOSE_WIFI: u16 = 34;
    pub const AUTHORIZE: u16 = 39;
    pub const DEAUTHORIZE: u16 = 40;
    pub const JOIN_STATION: u16 = 112;
    pub const READ_STATION: u16 = 113;
    pub const WRITE_WIFI_MODE: u16 = 147;
    pub const SCAN_WIFI: u16 = 148;
    pub const READ_WIFI_MODE: u16 = 150;
    pub const PHONE: u16 = 220;

    pub const AUTH_NOTE: u16 = 8209;
    /// The camera's access point is up (empty body).
    pub const WIFI_UP: u16 = 8215;
    /// Station-mode join result.
    pub const STATION_NOTE: u16 = 8232;
    pub const WIFI_MODE_NOTE: u16 = 8247;
    pub const NETWORKS_NOTE: u16 = 8249;
    pub const WIFI_CLOSED: u16 = 8300;
}

/// Camera messages only the BLE session uses: Wi-Fi mode, station mode, scans.
pub mod msg {
    use prost::Message;

    /// Wi-Fi modes (also `Settings.wifi.mode`).
    pub const AP: i32 = 0;
    pub const STA: i32 = 1;

    #[derive(Clone, PartialEq, Message)]
    pub struct WifiModeReply {
        #[prost(int32, tag = "1")]
        pub mode: i32,
    }

    /// `marker`: always 1.
    #[derive(Clone, PartialEq, Message)]
    pub struct WriteWifiMode {
        #[prost(uint32, tag = "1")]
        pub marker: u32,
        #[prost(int32, tag = "2")]
        pub mode: i32,
        #[prost(string, tag = "3")]
        pub country: String,
    }

    /// Notification 8247.
    #[derive(Clone, PartialEq, Message)]
    pub struct WifiModeNote {
        #[prost(int32, tag = "1")]
        pub mode: i32,
        #[prost(int32, tag = "2")]
        pub error: i32,
    }

    #[derive(Clone, PartialEq, Message)]
    pub struct RestartWifi {
        #[prost(uint32, tag = "1")]
        pub channel: u32,
    }

    /// The camera's station-mode (home network) connection. `result`: 0 success, 1 timeout, 2 connect failed,
    /// 3 wrong password, 4 no IP, 5 connected, 6 not found, … 11 channel forbidden.
    #[derive(Clone, PartialEq, Message)]
    pub struct Station {
        #[prost(string, tag = "1")]
        pub ssid: String,
        #[prost(string, tag = "2")]
        pub bssid: String,
        #[prost(string, tag = "3")]
        pub password: String,
        #[prost(string, tag = "4")]
        pub ip: String,
        #[prost(int32, tag = "5")]
        pub result: i32,
        #[prost(int32, tag = "6")]
        pub auth: i32,
    }

    #[derive(Clone, PartialEq, Message)]
    pub struct JoinStation {
        #[prost(message, optional, tag = "1")]
        pub station: Option<Station>,
    }

    /// The same layout.
    pub type StationReply = JoinStation;

    /// Notification 8232.
    #[derive(Clone, PartialEq, Message)]
    pub struct StationNote {
        #[prost(int32, tag = "1")]
        pub result: i32,
        #[prost(message, optional, tag = "2")]
        pub station: Option<Station>,
    }

    /// Notification 8300; `cause` 0 normal, 1 shutdown, 2 firmware update.
    #[derive(Clone, PartialEq, Message)]
    pub struct WifiClosedNote {
        #[prost(int32, tag = "1")]
        pub cause: i32,
    }

    #[derive(Clone, PartialEq, Message)]
    pub struct ScanWifi {
        #[prost(int32, tag = "1")]
        pub interval: i32,
        #[prost(int32, tag = "2")]
        pub count: i32,
    }

    #[derive(Clone, PartialEq, Message)]
    pub struct WifiNetwork {
        #[prost(string, tag = "1")]
        pub bssid: String,
        #[prost(uint32, tag = "2")]
        pub frequency: u32,
        #[prost(int32, tag = "3")]
        pub signal: i32,
        #[prost(string, tag = "4")]
        pub flags: String,
        #[prost(string, tag = "5")]
        pub ssid: String,
    }

    /// Notification 8249.
    #[derive(Clone, PartialEq, Message)]
    pub struct WifiNetworks {
        #[prost(message, repeated, tag = "1")]
        pub networks: Vec<WifiNetwork>,
        #[prost(int32, tag = "2")]
        pub count: i32,
    }
}

#[derive(Debug)]
pub enum Error {
    /// The Bluetooth stack (btleplug, BlueZ over D-Bus), as text.
    Os(String),
    Io(std::io::Error),
    NoAdapter,
    /// The adapter does not know the device (not seen by a scan or remembered by the OS).
    NoDevice,
    /// No Insta360 service (`be80`) with a notify and a read / write characteristic.
    NoService,
    Timeout,
    Closed,
    /// The byte stream lost its framing.
    Desync,
    /// A response status other than 200, with the camera's error body if it sent one. 505: busy switching Wi-Fi.
    Status(u16, Option<pb::Error>),
    Decode(prost::DecodeError),
    /// `AUTHORIZE` answered neither 0 (granted) nor 1 (not authorized) (`AuthorizeReply::status`: 2 busy,
    /// 3–6 held by another phone / watch / bike computer / remote, 7 asleep).
    Unauthorized(i32),
    /// The answer on the camera's screen (`AuthNote::outcome`: 1 rejected, 2 timed out, 3 busy).
    Refused(i32),
    /// Wake advertising needs BlueZ, and a serial suffix of at most 6 bytes.
    Unsupported,
    /// Bluetooth is off (macOS; BlueZ's own errors say so on Linux).
    Off,
    /// This app may not use Bluetooth (macOS: Privacy & Security > Bluetooth; btleplug reports an adapter that is
    /// resetting or has no LE alike).
    Denied,
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Os(e) => f.write_str(e),
            Error::Io(e) => write!(f, "{e}"),
            Error::NoAdapter => f.write_str("no Bluetooth adapter"),
            Error::NoDevice => f.write_str("device not known to the adapter"),
            Error::NoService => f.write_str("no Insta360 GATT service"),
            Error::Timeout => f.write_str("timeout"),
            Error::Closed => f.write_str("link closed"),
            Error::Desync => f.write_str("stream desync"),
            Error::Status(s, Some(e)) => write!(f, "status {s}: {:?} {}", e.code(), e.text),
            Error::Status(s, None) => write!(f, "status {s}"),
            Error::Decode(e) => write!(f, "{e}"),
            Error::Unauthorized(s) => write!(f, "not authorized ({s})"),
            Error::Refused(r) => write!(f, "refused on the camera ({r})"),
            Error::Unsupported => f.write_str("not supported here"),
            Error::Off => f.write_str("Bluetooth is off"),
            Error::Denied => f.write_str("not allowed to use Bluetooth"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<prost::DecodeError> for Error {
    fn from(e: prost::DecodeError) -> Self {
        Error::Decode(e)
    }
}

pub(crate) fn os(e: impl fmt::Display) -> Error {
    Error::Os(e.to_string())
}

/// The result of a call, delivered by the BLE thread or a helper thread.
pub struct Pending<T>(Receiver<Result<T>>);

impl<T> Pending<T> {
    pub fn wait(self) -> Result<T> {
        self.0.recv().unwrap_or(Err(Error::Closed))
    }

    /// Non-blocking: `None` while the call runs.
    pub fn poll(&self) -> Option<Result<T>> {
        match self.0.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Error::Closed)),
        }
    }
}

pub(crate) fn pend<T>() -> (SyncSender<Result<T>>, Pending<T>) {
    let (tx, rx) = mpsc::sync_channel(1);
    (tx, Pending(rx))
}

pub(crate) type Done = Box<dyn FnOnce(Result<Vec<u8>>) + Send>;

/// A peripheral as the adapter names it (BlueZ: `hci0/dev_AA_BB_CC_DD_EE_FF`; macOS: a UUID). It stays valid while
/// the OS remembers the device, so it can be stored to reconnect without a scan (macOS: btleplug forgets a device at
/// every disconnect; a connect asks CoreBluetooth for it by its UUID).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Dev(pub String);

impl fmt::Display for Dev {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One advertisement (merged with the scan response by the OS), with what the scan knows about its address.
///
/// An X5 alternates two advertisements on one address: `My BSA Bluetooth Device` with the `be80` service and
/// manufacturer record `000f: 00 00 00` (Broadcom's company id and its stack's default name), and `X5 <token>` with
/// record `1a2b: 00 tt vv`, its Wi-Fi state ([`Adv::ap_state`]). BlueZ's name follows whichever came last, so a single
/// advertisement does not identify the camera: use [`Adv::x5`], [`Adv::token`] and [`Adv::is`], which cover the whole
/// scan. Nothing in either says whether the camera sleeps.
#[derive(Debug, Clone)]
pub struct Adv {
    pub dev: Dev,
    /// Bluetooth address; zero on macOS.
    pub addr: String,
    /// The name as of this advertisement.
    pub name: Option<String>,
    pub rssi: Option<i16>,
    pub services: Vec<Uuid>,
    /// Manufacturer records by company id, lowest first.
    pub mfr: Vec<(u16, Vec<u8>)>,
    /// Some advertisement from this address during this scan marked it as an X5 ([`Adv::mark`]).
    pub x5: bool,
    /// The last `X5 <token>` name this address advertised during this scan.
    pub x5name: Option<String>,
}

fn x5name(n: &str) -> bool {
    wire::model(n).is_some_and(|m| m.0 == "X5")
}

impl Adv {
    /// Advertises the Insta360 camera service: a UUID whose text contains `be80`.
    pub fn insta(&self) -> bool {
        self.services.iter().any(|u| u.to_string().contains("be80"))
    }

    /// This advertisement alone marks its address as an X5: the name `X5 <token>`, the `be80` service or a
    /// manufacturer record with company id `1a2b`. The last two are not X5-specific (every Insta360 camera has
    /// `be80`).
    pub fn mark(&self) -> bool {
        self.name.as_deref().is_some_and(x5name)
            || self.insta()
            || self.mfr.iter().any(|m| m.0 == wire::INSTA)
    }

    /// The serial token (the serial's last six characters) of the last `X5 <token>` name; `None` until the scan saw
    /// one from this address.
    pub fn token(&self) -> Option<&str> {
        wire::model(self.x5name.as_deref()?).map(|m| m.1)
    }

    /// Whether this is the X5 with this serial (or serial suffix), by the last `X5 <token>` name of the scan.
    pub fn is(&self, serial: &str) -> bool {
        self.x5name.as_deref().is_some_and(|n| wire::is(n, serial))
    }

    /// The Wi-Fi state in the `X5 <token>` advertisement's `1a2b` record (BlueZ keeps the last record per company, so
    /// it survives the BSA advertisements in between).
    pub fn ap_state(&self) -> Option<ApState> {
        self.mfr
            .iter()
            .find(|m| m.0 == wire::INSTA)
            .and_then(|m| ApState::parse(&m.1))
    }

    /// The iBeacon in Apple's manufacturer record: an X5 asking for a transfer ([`Beacon::X5`]), or a phone waking a
    /// camera (major 0, UUID starting `\tORBIT`).
    pub fn beacon(&self) -> Option<Beacon> {
        self.mfr
            .iter()
            .find(|m| m.0 == wire::APPLE)
            .and_then(|m| Beacon::parse(&m.1))
    }
}

/// Notifications the BLE flows use, decoded; anything else arrives as `Other` (`link::Note::new` decodes most of
/// those: the schemas are the same on every link).
#[derive(Debug)]
pub enum Note {
    Auth(pb::AuthNote),
    WifiUp,
    WifiMode(msg::WifiModeNote),
    Station(msg::StationNote),
    Networks(msg::WifiNetworks),
    WifiClosed(msg::WifiClosedNote),
    Other(u16, Vec<u8>),
}

impl Note {
    pub fn new(code: u16, b: &[u8]) -> Note {
        fn d<M: Message + Default>(b: &[u8], f: fn(M) -> Note) -> Option<Note> {
            M::decode(b).ok().map(f)
        }
        match code {
            code::AUTH_NOTE => d(b, Note::Auth),
            code::WIFI_UP => Some(Note::WifiUp),
            code::WIFI_MODE_NOTE => d(b, Note::WifiMode),
            code::STATION_NOTE => d(b, Note::Station),
            code::NETWORKS_NOTE => d(b, Note::Networks),
            code::WIFI_CLOSED => d(b, Note::WifiClosed),
            _ => None,
        }
        .unwrap_or_else(|| Note::Other(code, b.to_vec()))
    }
}

pub enum Event {
    /// An advertisement while scanning, from any device: [`Adv::x5`] picks the cameras, [`Adv::is`] one camera.
    Seen(Adv),
    Note(Dev, Note),
    /// The link to this camera is gone (not sent after [`Camera::close`] or dropping the last handle).
    Closed(Dev, Error),
    /// Bluetooth went off or may no longer be used (`Some`), or is back (`None`), when a scan or find that was
    /// running takes up again. macOS only.
    Adapter(Option<Error>),
}

/// Progress of [`Ble::wake_up`], in order.
#[derive(Debug)]
pub enum Step {
    /// The wake advertisement is up, or could not start (the flow goes on without it).
    Beacon(Option<Error>),
    /// The camera advertises ([`Adv::ap_state`]: its Wi-Fi state).
    Seen(Adv),
    /// The connect failed; the flow looks for the camera again.
    Retry(Error),
    Connected(Link),
    /// The identity `READ_SETTINGS[48, 15, 11, 198]`: the camera's software answers.
    Ident(pb::Settings),
    /// The settings read before authorization, `ble_wake` among them.
    Synced(Result<pb::Settings>),
    /// An `AUTHORIZE` answer: 0 authorized, 1 waits for the user, 7 asleep (asked again every 2 s).
    Auth(i32),
    /// No 8215 within the time: `OPEN_WIFI` sent.
    OpenWifi,
    /// 8215, the camera's Wi-Fi is up: the camera is ready. The wake advertisement stops next.
    Ready,
}

/// The GATT pipe a [`Camera`] runs on.
#[derive(Debug, Clone, Default)]
pub struct Link {
    pub service: Uuid,
    /// Read / write characteristic, written with Write Requests.
    pub tx: Uuid,
    /// Notify characteristic.
    pub rx: Uuid,
    /// ATT MTU as the OS reports it (23 when unknown); writes are chunked at `min(206, mtu − 3)`.
    pub mtu: u16,
    /// wrapped framing instead of plain packets (expected: plain).
    pub wrap: bool,
    /// The camera's first notification after subscribing and how long it took; `None` if
    /// nothing came within 5 s.
    pub first: Option<(Duration, Vec<u8>)>,
}

/// Handle to the adapter's thread. Clones share it; the thread ends when the last clone is dropped and every
/// camera is closed.
#[derive(Clone)]
pub struct Ble(UnboundedSender<io::Cmd>);

impl Ble {
    /// The first Bluetooth adapter. macOS: [`Error::Denied`] when this app may not use Bluetooth; one that is off
    /// opens, and a scan, find or connect fails with [`Error::Off`] until it is on.
    pub fn open() -> Result<(Ble, Receiver<Event>)> {
        let (tx, rx) = unbounded_channel();
        let (etx, erx) = mpsc::channel();
        let (rtx, rrx) = pend();
        thread::Builder::new()
            .name("x5-ble".into())
            .spawn(move || io::run(rx, etx, rtx))?;
        rrx.wait()?;
        Ok((Ble(tx), erx))
    }

    /// Starts or stops scanning (no filter; BlueZ: LE only). Every advertisement arrives as
    /// [`Event::Seen`]. macOS: a scan that runs while Bluetooth goes off takes up again when it is back
    /// ([`Event::Adapter`]).
    pub fn scan(&self, on: bool) -> Pending<()> {
        let (tx, p) = pend();
        let _ = self.0.send(io::Cmd::Scan(on, tx));
        p
    }

    /// Connects (20 s), finds the camera service and characteristics, subscribes, and picks the framing from the
    /// first notification (up to 5 s). No pairing: an X5 needs no bond. BlueZ: a cached record of the camera's
    /// classic side, which would make BlueZ connect over BR/EDR, is dropped first and the camera found again (≤ 10 s).
    pub fn connect(&self, d: &Dev) -> Pending<Camera> {
        let (tx, p) = pend();
        let _ = self.0.send(io::Cmd::Connect(d.clone(), tx));
        p
    }

    /// Scans until the X5 with this serial (or its token, the last six characters) advertises, at most `t`. The scan
    /// stops afterwards unless [`Ble::scan`] asked for one.
    pub fn find(&self, serial: &str, t: Duration) -> Pending<Adv> {
        let (tx, p) = pend();
        let _ = self
            .0
            .send(io::Cmd::Find(serial.into(), Instant::now() + t, tx));
        p
    }

    /// Wakes the X5 with this serial (or token) and connects, calling `step` with each [`Step`] on the flow's thread
    /// (the flow waits while it runs):
    ///
    /// 1. The wake advertisement for the token ([`wake`]); without it (not BlueZ) the flow goes on.
    /// 2. Find the camera, wait `hold` with only the advertisement up, connect. A failed connect looks for the camera
    ///    again until `t` is over.
    /// 3. The BLE session up to the camera's Wi-Fi, with the advertisement still up: identity `READ_SETTINGS`, the
    ///    settings read before authorization, `AUTHORIZE` with the client's `uuid` (asked again every 2 s while the
    ///    camera answers 7, asleep; 1, not authorized, waits up to `t` for the user, as [`Camera::authorize`]), then
    ///    8215 within `t`: one seen earlier counts, else `OPEN_WIFI` once and another `t`.
    /// 4. 8215: the camera is up. The advertisement stops and the camera is returned, ready for [`Camera::ap`].
    ///
    /// A sleeping X5 still advertises, so its advertisements do not tell whether it sleeps: this flow always
    /// advertises, which costs an awake camera nothing. Dropping the result does not cut the flow short: it ends after
    /// at most about `4 t`, a few response timeouts (10 s), the connects and the user's answer.
    pub fn wake_up(
        &self,
        serial: &str,
        uuid: &str,
        hold: Duration,
        t: Duration,
        mut step: impl FnMut(Step) + Send + 'static,
    ) -> Pending<Camera> {
        let (tx, p) = pend();
        let (b, s, u) = (self.clone(), serial.to_string(), uuid.to_string());
        let t2 = tx.clone();
        if let Err(e) = thread::Builder::new()
            .name("x5-ble-wake".into())
            .spawn(move || drop(t2.send(woken(&b, &s, &u, hold, t, &mut step))))
        {
            let _ = tx.send(Err(e.into()));
        }
        p
    }
}

/// [`Ble::wake_up`] on this thread.
fn woken(
    b: &Ble,
    serial: &str,
    uuid: &str,
    mut hold: Duration,
    t: Duration,
    step: &mut dyn FnMut(Step),
) -> Result<Camera> {
    let end = Instant::now() + t;
    let token = serial
        .get(serial.len().saturating_sub(6)..)
        .unwrap_or(serial);
    let w = match wake(token) {
        Ok(w) => {
            step(Step::Beacon(None));
            Some(w)
        }
        Err(e) => {
            step(Step::Beacon(Some(e)));
            None
        }
    };
    let c = loop {
        let a = b
            .find(serial, end.saturating_duration_since(Instant::now()))
            .wait()?;
        let d = a.dev.clone();
        step(Step::Seen(a));
        thread::sleep(std::mem::take(&mut hold));
        match b.connect(&d).wait() {
            Ok(c) => break c,
            Err(e) if Instant::now() < end => step(Step::Retry(e)),
            Err(e) => return Err(e),
        }
    };
    step(Step::Connected(c.link().clone()));
    session(&c, uuid, t, step)?;
    drop(w);
    Ok(c)
}

/// The settings read on BLE before authorization, by number: firmware (30), `ble_wake` (97), the firmware versions
/// (110, 114), in-camera stitching (135), battery (11) and storage (20) among them.
const SYNC: [i32; 26] = [
    30, 19, 37, 22, 67, 97, 89, 116, 115, 114, 110, 85, 156, 135, 103, 150, 149, 11, 147, 167, 157,
    158, 180, 20, 181, 165,
];
/// How often the wake-up asks again while the camera answers 7 (asleep).
const ASLEEP: Duration = Duration::from_secs(2);

/// The BLE session up to the camera's Wi-Fi (8215), on this thread.
fn session(c: &Camera, uuid: &str, t: Duration, step: &mut dyn FnMut(Step)) -> Result<()> {
    step(Step::Ident(c.settings(&[48, 15, 11, 198]).wait()?));
    // For waking only a lost link matters here.
    let o = c.settings(&SYNC).wait();
    if let Err(Error::Closed) = o {
        return Err(Error::Closed);
    }
    step(Step::Synced(o));
    let end = Instant::now() + t;
    loop {
        match auth(c, uuid, t, step) {
            Err(Error::Unauthorized(7)) if Instant::now() < end => thread::sleep(ASLEEP),
            r => break r?,
        }
    }
    match c.note(code::WIFI_UP, t, false).wait() {
        Err(Error::Timeout) => {
            step(Step::OpenWifi);
            let w = c.note(code::WIFI_UP, T + t, true);
            c.open_wifi(0).wait()?;
            w.wait()?;
        }
        r => drop(r?),
    }
    step(Step::Ready);
    Ok(())
}

/// [`Camera::authorize`] on this thread, reporting the camera's status.
fn auth(c: &Camera, uuid: &str, t: Duration, step: &mut dyn FnMut(Step)) -> Result<()> {
    let end = Instant::now() + t;
    let mut w = c.note(code::AUTH_NOTE, t, true);
    let s = c.ask_auth(uuid).wait()?.status;
    step(Step::Auth(s));
    match s {
        0 => return Ok(()),
        1 => {}
        s => return Err(Error::Unauthorized(s)),
    }
    loop {
        let n = pb::AuthNote::decode(&w.wait()?[..])?;
        match (n.op, n.outcome) {
            (0, 0) => return Ok(()),
            (0, r) if r != 4 => return Err(Error::Refused(r)),
            _ => {}
        }
        let left = end.saturating_duration_since(Instant::now());
        w = c.note(code::AUTH_NOTE, left, false)
    }
}

struct Inner {
    tx: UnboundedSender<Op>,
    dev: Dev,
    link: Link,
    /// The caller's handles own the link; a flow's helper thread gets one that does not, so that neither an
    /// abandoned flow nor a helper finishing after its caller keeps the link up.
    own: bool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let (tx, rx) = mpsc::sync_channel(1);
        // On the BLE thread (a connect whose caller stopped waiting) the link task closes after this returns.
        if self.own && self.tx.send(Op::Close(Some(tx))).is_ok() && !io::BLE.get() {
            let _ = rx.recv_timeout(BYE);
        }
    }
}

/// A connected camera. Dropping the last handle disconnects and waits for it ([`Camera::close`]); a flow still
/// running ([`Camera::authorize`], [`Camera::ap`], …) does not keep the link and ends with [`Error::Closed`].
#[derive(Clone)]
pub struct Camera(Arc<Inner>);

/// Default response timeout.
const T: Duration = Duration::from_secs(10);
/// How long dropping the last [`Camera`] waits for the disconnect. BlueZ answers `Disconnect` once the link is down;
/// a link task stuck in a write to a hung camera only gets there after the ATT timeout (30 s).
const BYE: Duration = Duration::from_secs(5);
/// How long the camera may be busy switching its Wi-Fi mode (505), and the pause before it is asked again.
const SWITCH: Duration = Duration::from_secs(50);
const AGAIN: Duration = Duration::from_secs(1);

/// `f`'s request, sent again until `end` while the camera is busy switching its Wi-Fi.
fn switched<R>(end: Instant, mut f: impl FnMut() -> Result<R>) -> Result<R> {
    loop {
        match f() {
            Err(Error::Status(505, _)) if Instant::now() + AGAIN < end => thread::sleep(AGAIN),
            r => return r,
        }
    }
}

fn dec<M: Message + Default>(b: Vec<u8>) -> Result<M> {
    Ok(M::decode(&b[..])?)
}

fn unit(_: Vec<u8>) -> Result<()> {
    Ok(())
}

impl Camera {
    pub(crate) fn new(tx: UnboundedSender<Op>, dev: Dev, link: Link) -> Camera {
        Camera(Arc::new(Inner {
            tx,
            dev,
            link,
            own: true,
        }))
    }

    pub fn dev(&self) -> &Dev {
        &self.0.dev
    }

    pub fn link(&self) -> &Link {
        &self.0.link
    }

    fn send<R: Send + 'static>(
        &self,
        code: u16,
        body: Vec<u8>,
        t: Duration,
        f: fn(Vec<u8>) -> Result<R>,
    ) -> Pending<R> {
        let (tx, p) = pend();
        let _ = self.0.tx.send(Op::Req(
            code,
            body,
            t,
            Box::new(move |r| drop(tx.send(r.and_then(f)))),
        ));
        p
    }

    /// Any request; the raw response body.
    pub fn raw(&self, code: u16, body: Vec<u8>, t: Duration) -> Pending<Vec<u8>> {
        self.send(code, body, t, Ok)
    }

    /// Any request with a protobuf response.
    pub fn call<R: Message + Default + Send + 'static>(
        &self,
        code: u16,
        q: &impl Message,
    ) -> Pending<R> {
        self.send(code, q.encode_to_vec(), T, dec::<R>)
    }

    /// The body of the next notification `code` within `t`. Without `fresh`, one that arrived earlier and nobody took
    /// counts (an 8215 from any time means the AP is up).
    pub fn note(&self, code: u16, t: Duration, fresh: bool) -> Pending<Vec<u8>> {
        let (tx, p) = pend();
        let _ = self.0.tx.send(Op::Note(
            code,
            t,
            fresh,
            Box::new(move |r| drop(tx.send(r))),
        ));
        p
    }

    /// Runs `f` on a helper thread.
    fn flow<R: Send + 'static>(
        &self,
        f: impl FnOnce(&Camera) -> Result<R> + Send + 'static,
    ) -> Pending<R> {
        let (tx, p) = pend();
        let i = &self.0;
        let c = Camera(Arc::new(Inner {
            tx: i.tx.clone(),
            dev: i.dev.clone(),
            link: i.link.clone(),
            own: false,
        }));
        let t = tx.clone();
        if let Err(e) = thread::Builder::new()
            .name("x5-ble-flow".into())
            .spawn(move || drop(t.send(f(&c))))
        {
            let _ = tx.send(Err(e.into()));
        }
        p
    }

    /// `READ_SETTINGS`: the camera's [`pb::Settings`] with the given [`pb::Setting`]s filled (identity: `[48, 15, 11, 198]`).
    pub fn settings(&self, types: &[i32]) -> Pending<pb::Settings> {
        let q = pb::ReadSettings { keys: types.into() };
        self.send(code::READ_SETTINGS, q.encode_to_vec(), T, |b| {
            Ok(dec::<pb::ReadSettingsReply>(b)?
                .settings
                .unwrap_or_default())
        })
    }

    /// `WRITE_SETTINGS`, e.g. `ble_wake` (97) = 1 so that [`wake`] works once the camera sleeps.
    pub fn set_settings(&self, types: &[i32], o: pb::Settings) -> Pending<()> {
        let q = pb::WriteSettings {
            keys: types.into(),
            settings: Some(o),
        };
        self.send(code::WRITE_SETTINGS, q.encode_to_vec(), T, unit)
    }

    /// `AUTHORIZE` with the client's persistent id (the same one the Wi-Fi session uses), as an Android
    /// phone like `link`. Status 1 (not authorized) means the camera asks its user.
    pub fn ask_auth(&self, uuid: &str) -> Pending<pb::AuthorizeReply> {
        let q = pb::Authorize {
            client: uuid.into(),
            initiator: 2,
        };
        self.call(code::AUTHORIZE, &q)
    }

    /// Authorization: `AUTHORIZE`; on status 1 (not authorized) wait up to `t` for the user's answer on the camera
    /// (8209 for AUTH_OP_BLE; outcome 4, pending, keeps waiting; an empty body is OUTCOME_GRANTED).
    pub fn authorize(&self, uuid: &str, t: Duration) -> Pending<()> {
        let uuid = uuid.to_string();
        self.flow(move |c| auth(c, &uuid, t, &mut |_| {}))
    }

    /// `DEAUTHORIZE`: withdraws the prompt on the camera.
    pub fn deauthorize(&self) -> Pending<()> {
        self.send(code::DEAUTHORIZE, vec![], T, unit)
    }

    /// The access point's SSID, password (plaintext on the X5), channel, mode and state: `READ_SETTINGS[36, 37, 43]`.
    pub fn wifi(&self) -> Pending<pb::settings::Wifi> {
        let q = pb::ReadSettings {
            keys: vec![36, 37, 43],
        };
        self.send(code::READ_SETTINGS, q.encode_to_vec(), T, |b| {
            let o = dec::<pb::ReadSettingsReply>(b)?
                .settings
                .unwrap_or_default();
            Ok(o.wifi.unwrap_or_default())
        })
    }

    /// `READ_WIFI_MODE`: [`msg::AP`], [`msg::STA`], …
    pub fn wifi_mode(&self) -> Pending<i32> {
        self.send(code::READ_WIFI_MODE, vec![], T, |b| {
            Ok(dec::<msg::WifiModeReply>(b)?.mode)
        })
    }

    /// `WRITE_WIFI_MODE`; `country` (ISO code) may be empty. The camera then sends 8247 and, for AP, 8215.
    pub fn set_wifi_mode(&self, mode: i32, country: &str) -> Pending<()> {
        let q = msg::WriteWifiMode {
            marker: 1,
            mode,
            country: country.into(),
        };
        self.send(code::WRITE_WIFI_MODE, q.encode_to_vec(), T, unit)
    }

    /// `OPEN_WIFI`, on `channel` if not 0.
    pub fn open_wifi(&self, channel: u32) -> Pending<()> {
        let q = msg::RestartWifi { channel };
        let b = if channel > 0 {
            q.encode_to_vec()
        } else {
            vec![]
        };
        self.send(code::OPEN_WIFI, b, T, unit)
    }

    /// `READ_STATION`: the camera's station-mode connection (SSID, address), not its own AP.
    pub fn read_station(&self) -> Pending<msg::Station> {
        self.send(code::READ_STATION, vec![], T, |b| {
            Ok(dec::<msg::StationReply>(b)?.station.unwrap_or_default())
        })
    }

    /// The hand-over to Wi-Fi, after [`Camera::authorize`]: wait up to `t` for 8215 (AP up; one seen earlier counts,
    /// else `OPEN_WIFI` once and wait again), make sure the mode is AP (`WRITE_WIFI_MODE` and a new 8215, at least 50 s
    /// when the camera is busy switching), then read the credentials. Join the SSID and use `link::Camera::wifi` with
    /// the same UUID.
    pub fn ap(&self, t: Duration) -> Pending<pb::settings::Wifi> {
        self.flow(move |c| {
            match c.note(code::WIFI_UP, t, false).wait() {
                Err(Error::Timeout) => {
                    let w = c.note(code::WIFI_UP, T + t, true);
                    c.open_wifi(0).wait()?;
                    w.wait()?;
                }
                r => drop(r?),
            }
            if c.wifi_mode().wait()? != msg::AP {
                let w = c.note(code::WIFI_UP, T + t.max(Duration::from_secs(50)), true);
                match c.set_wifi_mode(msg::AP, "").wait() {
                    Err(Error::Status(505, _)) | Ok(()) => drop(w.wait()?),
                    Err(e) => return Err(e),
                }
            }
            c.wifi().wait()
        })
    }

    /// The access point's credentials ([`Camera::wifi`]); on a camera in another mode (station mode, after
    /// [`Camera::station`]) its access point comes back first: `WRITE_WIFI_MODE{AP}`, then 8215 within `t`, or the
    /// mode read back where that doesn't come.
    pub fn own_wifi(&self, t: Duration) -> Pending<pb::settings::Wifi> {
        self.flow(move |c| {
            // a mode that cannot be read is left alone
            if c.wifi_mode().wait().is_ok_and(|m| m != msg::AP) {
                let w = switched(Instant::now() + SWITCH, || {
                    let w = c.note(code::WIFI_UP, T + t, true);
                    c.set_wifi_mode(msg::AP, "").wait()?;
                    Ok(w)
                })?;
                match w.wait() {
                    Err(Error::Timeout) if c.wifi_mode().wait()? == msg::AP => {}
                    r => drop(r?),
                }
            }
            c.wifi().wait()
        })
    }

    /// Station mode: `WRITE_WIFI_MODE{STA}`, `PHONE`, `JOIN_STATION{ssid, password}`, then the camera's join result
    /// (8232) within `t`. `PHONE` says maker "x5desk", the OS as version (whether the camera cares is unknown).
    /// The camera answers the mode before it has switched and refuses what follows with 505 until then: each request
    /// is sent again for up to [`SWITCH`].
    pub fn station(&self, ssid: &str, password: &str, t: Duration) -> Pending<msg::StationNote> {
        let q = msg::JoinStation {
            station: Some(msg::Station {
                ssid: ssid.into(),
                password: password.into(),
                ..Default::default()
            }),
        };
        self.flow(move |c| {
            let end = Instant::now() + SWITCH;
            switched(end, || c.set_wifi_mode(msg::STA, "").wait())?;
            let p = pb::Phone {
                maker: "x5desk".into(),
                os: std::env::consts::OS.into(),
            };
            let p = p.encode_to_vec();
            switched(end, || c.send(code::PHONE, p.clone(), T, unit).wait())?;
            let q = q.encode_to_vec();
            let w = switched(end, || {
                let w = c.note(code::STATION_NOTE, T + t, true);
                c.send(code::JOIN_STATION, q.clone(), T, unit).wait()?;
                Ok(w)
            })?;
            dec(w.wait()?)
        })
    }

    /// `SCAN_WIFI` (interval 0, count 1): the networks the camera sees, from 8249 within `t`.
    pub fn wifi_scan(&self, t: Duration) -> Pending<msg::WifiNetworks> {
        self.flow(move |c| {
            let w = c.note(code::NETWORKS_NOTE, T + t, true);
            let q = msg::ScanWifi {
                interval: 0,
                count: 1,
            };
            c.send(code::SCAN_WIFI, q.encode_to_vec(), T, unit).wait()?;
            dec(w.wait()?)
        })
    }

    /// Disconnects, whatever other handles exist; pending calls end with [`Error::Closed`]. Answers once BlueZ has the
    /// link down.
    pub fn close(&self) -> Pending<()> {
        let (tx, p) = pend();
        let _ = self.0.tx.send(Op::Close(Some(tx)));
        p
    }
}

/// The phone-side wake advertisement for a sleeping camera, running until dropped. The camera needs `ble_wake` on.
/// Meanwhile a scan for `X5 <suffix>` finds the camera, and the advertisement stays up through the BLE session;
/// [`Ble::wake_up`] does all of it.
pub struct Wake {
    stop: Arc<AtomicBool>,
    t: Option<JoinHandle<()>>,
}

impl Drop for Wake {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(t) = self.t.take() {
            let _ = t.join();
        }
    }
}

/// Starts the wake advertisement for the camera whose serial ends in `suffix` (its BLE name's token); returns once
/// the adapter advertises.
#[cfg(target_os = "linux")]
pub fn wake(suffix: &str) -> Result<Wake> {
    wake::start(suffix)
}

/// Starts the wake advertisement. Not available here: btleplug only scans and connects, CoreBluetooth cannot
/// advertise manufacturer data, and the Windows publisher is not wired up yet.
#[cfg(not(target_os = "linux"))]
pub fn wake(_: &str) -> Result<Wake> {
    Err(Error::Unsupported)
}

#[cfg(test)]
impl Dev {
    pub(crate) fn test() -> Dev {
        Dev("hci0/dev_00_00_00_00_00_00".into())
    }
}

#[cfg(test)]
impl Adv {
    pub(crate) fn test(name: &str) -> Adv {
        Adv {
            dev: Dev::test(),
            addr: "00:00:00:00:00:00".into(),
            name: Some(name.into()),
            rssi: Some(-60),
            services: vec![],
            mfr: vec![],
            x5: false,
            x5name: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn adv() {
        let mut a = Adv::test("X5 ABCDEF");
        a.services = vec![Uuid::from_u128(0x0000be80_0000_1000_8000_00805f9b34fb)];
        assert!(a.insta() && a.mark());
        // Token and serial match come from the scan's record, not from this advertisement's name.
        assert_eq!((a.token(), a.is("ABCDEF")), (None, false));
        a.x5name = Some("X5 ABCDEF".into());
        assert_eq!(a.token(), Some("ABCDEF"));
        assert!(a.is("IAHxx00ABCDEF") && !a.is("IAHxx00ABCDEG"));
        assert!(a.beacon().is_none());
        a.name = Some("X4 Air ABCDEF".into());
        assert!(a.mark());
        a.services.clear();
        assert!(!a.insta() && !a.mark());
        a.name = None;
        a.mfr = vec![(wire::INSTA, vec![0, 0x78, 1])];
        assert!(a.mark());
        assert_eq!(a.ap_state(), Some(ApState { wifi: 120, pwd: 1 }));
        // BlueZ's merged view of both advertisements: the `1a2b` record, not the lowest company's.
        a.mfr = vec![(0x000F, vec![0, 0, 0]), (wire::INSTA, vec![0, 0x52, 1])];
        assert_eq!(a.ap_state(), Some(ApState { wifi: 82, pwd: 1 }));
        a.mfr = vec![(wire::APPLE, wire::wake("ABCDEF").unwrap().to_vec())];
        assert!(!a.mark());
        assert_eq!(a.ap_state(), None);
        assert_eq!(a.beacon().unwrap().major, 0);
    }

    /// A link task that answers `Close` after `t`, or never (holding the reply) when `t` is `None`.
    fn fake(t: Option<Duration>) -> (Camera, Arc<AtomicBool>, thread::JoinHandle<()>) {
        let (tx, mut ops) = unbounded_channel();
        let down = Arc::new(AtomicBool::new(false));
        let d = down.clone();
        let j = thread::spawn(move || {
            // Requests and waits stay unanswered (their callbacks alive) until the task ends.
            let mut held = vec![];
            while let Some(o) = ops.blocking_recv() {
                let Op::Close(Some(c)) = o else {
                    held.push(o);
                    continue;
                };
                match t {
                    Some(t) => {
                        thread::sleep(t);
                        d.store(true, Relaxed);
                        let _ = c.send(Ok(()));
                        return;
                    }
                    None => held.push(Op::Close(Some(c))),
                }
            }
        });
        (Camera::new(tx, Dev::test(), Link::default()), down, j)
    }

    #[test]
    fn close_on_drop() {
        // The last handle's drop returns only after the disconnect; other handles' drops do not wait.
        let (c, down, j) = fake(Some(Duration::from_millis(300)));
        let t0 = Instant::now();
        drop(c.clone());
        assert!(t0.elapsed() < Duration::from_millis(100) && !down.load(Relaxed));
        drop(c);
        assert!(down.load(Relaxed));
        assert!(t0.elapsed() >= Duration::from_millis(300));
        j.join().unwrap();

        // An explicit close answers once the link is down; the later drop finds the task gone and returns at once.
        let (c, down, j) = fake(Some(Duration::from_millis(100)));
        c.close().wait().unwrap();
        assert!(down.load(Relaxed));
        j.join().unwrap();
        let t0 = Instant::now();
        drop(c);
        assert!(t0.elapsed() < Duration::from_millis(100));

        // A flow running on its helper thread does not hold the link: the caller's drop closes it, and the flow
        // ends with `Closed`.
        let (c, down, j) = fake(Some(Duration::from_millis(300)));
        let a = c.ap(Duration::from_secs(30));
        thread::sleep(Duration::from_millis(50));
        let t0 = Instant::now();
        drop(c);
        assert!(down.load(Relaxed) && t0.elapsed() >= Duration::from_millis(300));
        j.join().unwrap();
        assert!(matches!(a.wait(), Err(Error::Closed)));

        // A link task that never answers: the drop gives up after `BYE`.
        let (c, down, _j) = fake(None);
        let t0 = Instant::now();
        drop(c);
        let e = t0.elapsed();
        assert!(e >= BYE && e < BYE + Duration::from_secs(1), "{e:?}");
        assert!(!down.load(Relaxed));

        // On the BLE thread (a connect nobody waited for) the drop only queues the close.
        let (c, down, j) = fake(Some(Duration::from_millis(300)));
        let t0 = Instant::now();
        thread::spawn(move || {
            io::BLE.set(true);
            drop(c)
        })
        .join()
        .unwrap();
        assert!(t0.elapsed() < Duration::from_millis(100) && !down.load(Relaxed));
        j.join().unwrap();
        assert!(down.load(Relaxed));
    }

    #[test]
    fn notes() {
        assert!(matches!(Note::new(code::WIFI_UP, &[]), Note::WifiUp));
        // Empty 8209: the proto3 encoding of {OUTCOME_GRANTED, AUTH_OP_BLE}.
        let Note::Auth(a) = Note::new(code::AUTH_NOTE, &[]) else {
            panic!()
        };
        assert_eq!((a.outcome, a.op), (0, 0));
        let Note::WifiMode(m) = Note::new(code::WIFI_MODE_NOTE, &[8, 1]) else {
            panic!()
        };
        assert_eq!(m.mode, msg::STA);
        assert!(matches!(
            Note::new(code::AUTH_NOTE, &[0xFF]),
            Note::Other(8209, _)
        ));
        assert!(matches!(Note::new(8195, &[]), Note::Other(8195, _)));
    }
}

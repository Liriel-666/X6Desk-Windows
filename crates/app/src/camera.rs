//! The Camera place: the X5 over USB or Wi-Fi. The camera worker (`cam::camera`) owns the link: it follows USB hotplug,
//! connects (automatically if wanted; the sync runs on the link's thread and a disconnect or quit cancels it), reads
//! identity, battery, storage, Wi-Fi and clock, sets the camera clock (on every connect of the app's own, its answers
//! not waited for), lists the album, fetches thumbnails (disk cache first, the ones on screen first), runs the download
//! queue and the camera commands, and follows the camera's notifications. The UI sends it commands and draws what it
//! reports. The capture side (`capture.rs`) shares the session through [`cam::camera::Tap`]: the handle, and the
//! live-preview packets and notifications, which the events thread hands it directly.
//!
//! One screen: the header (the camera's name and state; link, firmware and clock; battery, card, time left; Live
//! preview | Webcam Mode; the camera's details; Disconnect), the picture and one side panel of faces: shooting (the
//! capture side's), the camera's details (identity, clock and Sync time, the capture worker's state, the camera's
//! Wi-Fi, Format), connecting (USB and Auto-connect, Bluetooth and Wi-Fi: `bt`). Connect over Wi-Fi takes this computer
//! to the camera's own network and starts the live preview; the end of that session brings it back. Not connected, the
//! picture's place says what is happening and how to connect, and the panel shows the connecting face. Activity lists
//! the download queue, an item a row ([`Cam::rows`], [`Cam::act`]).
//!
//! The album can show a mounted card instead (`disk`: the X5 in USB mass-storage mode, or its card in a reader): the
//! worker watches the mount table, lists the card's DCIM with the same grouping, reads thumbnails from the trailers,
//! and imports through the download queue. The album shows in the Library's browser (`library::browse`), which draws
//! it through the album's state and actions here: its items, thumbnail textures, download, delete, favorite and the
//! confirmations.
//!
//! While this window hosts agents (unix), the window tells the screen what of theirs it shows: an agent's recording on
//! the window's camera ([`Cam::agent_rec`]: Disconnect then asks first, [`Cam::disc`], and the window stops that
//! recording before it disconnects), while the window waits to take agents over, what for ([`Cam::wait`], said in the
//! not-connected state), an agent's delete on the camera ([`Cam::agent_del`], a chip in the header), and the card an
//! agent's `card_open` showed in the album as the window's host says ([`Cam::agent_card`]: the Library's note while the
//! album shows it; a card the worker shows by itself, mounted while no camera is connected, is none).

use crate::{
    activity::{Act, Row, mmss, short},
    album::{self, Cache, Item, Kind},
    bt,
    capture::{Capture, Src, pills, pills_w},
    conf, disk,
    dl::{self, St},
    l10n::{t, tx},
    theme::*,
    viewer,
};
use ::ble::wlan::Wlan;
pub use cam::camera::{
    Cmd, Conn, Connect, Info, NOREAL, Stats, Taps, Up, Worker, battery, clock, empty, level, low,
};
use eframe::{egui, egui_wgpu::RenderState};
use link::{Camera, Plug, pb};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, SystemTime},
};

/// A thumbnail: width, height, RGBA rows.
pub type Px = (u32, u32, Vec<u8>);

/// Thumbnail textures a [`Shelf`] keeps (320 × 160 RGBA, 200 KB each): the least recently drawn go first.
const TEX: usize = 512;

/// Thumbnail textures by item key (`None`: the item has none) and the frame they were last drawn in: past [`TEX`], one
/// not asked for is not kept, and at the end of a frame the least recently drawn go, never one drawn in it.
#[derive(Default)]
pub struct Shelf {
    map: HashMap<String, (Option<egui::TextureHandle>, Cell<u64>)>,
    frame: u64,
}

impl Shelf {
    /// The texture once its answer came (`Some(None)`: the item has none); counts as drawn in this frame.
    pub fn get(&self, k: &str) -> Option<Option<&egui::TextureHandle>> {
        let t = self.map.get(k)?;
        t.1.set(self.frame);
        Some(t.0.as_ref())
    }

    /// An answer for `k`; past the cap kept only when `asked` (on screen).
    pub fn put(
        &mut self,
        ctx: &egui::Context,
        k: String,
        t: Option<(u32, u32, Arc<Vec<u8>>)>,
        asked: bool,
    ) {
        if t.is_some() && self.map.len() >= TEX && !asked {
            return;
        }
        let t = t.map(|(w, h, px)| {
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
            ctx.load_texture(format!("thumb {k}"), img, egui::TextureOptions::LINEAR)
        });
        self.map.insert(k, (t, Cell::new(self.frame)));
    }

    /// After a frame that drew thumbnails: past the cap the least recently drawn go, down to three quarters of it.
    pub fn end(&mut self) {
        let f = self.frame;
        if self.map.len() > TEX {
            let mut s: Vec<(u64, String)> = (self.map.iter())
                .filter(|t| t.1.1.get() < f)
                .map(|(k, t)| (t.1.get(), k.clone()))
                .collect();
            s.sort_unstable();
            for (_, k) in s.iter().take(self.map.len() - TEX * 3 / 4) {
                self.map.remove(k);
            }
        }
        self.frame += 1;
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.map.len()
    }

    pub fn has(&self, k: &str) -> bool {
        self.map.contains_key(k)
    }

    pub fn clear(&mut self) {
        self.map.clear()
    }
}

/// Destination folder and auto-connect, as `key=value` lines in `<config>/x5desk/camera`.
struct Set {
    dest: PathBuf,
    auto: bool,
    file: Option<PathBuf>,
}

impl Set {
    fn load(file: Option<PathBuf>) -> Set {
        let mut s = Set {
            dest: crate::videos()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("x5desk"),
            auto: true,
            file,
        };
        let t = s
            .file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .unwrap_or_default();
        for l in t.lines() {
            match l.split_once('=') {
                Some(("dest", v)) => s.dest = v.into(),
                Some(("auto", v)) => s.auto = v == "1",
                _ => {}
            }
        }
        s
    }

    fn save(&self) {
        let Some(f) = &self.file else { return };
        let s = format!("dest={}\nauto={}\n", self.dest.display(), self.auto as u8);
        if let Err(e) = f
            .parent()
            .map_or(Ok(()), crate::private)
            .and_then(|_| std::fs::write(f, s))
        {
            eprintln!("{}: {e}", f.display());
        }
    }
}

/// What the `camera=` hook asks to start on: the downloads (Activity showing Downloads), the camera's details, its
/// connection (Bluetooth and Wi-Fi). The album is the Library's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Downloads,
    Settings,
    Wireless,
}

/// The side panel's faces: shooting (the capture controls), the camera's details, connecting (USB, Bluetooth, Wi-Fi).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Shoot,
    Info,
    Link,
}

impl Pane {
    pub fn parse(s: &str) -> Option<Pane> {
        Some(match s {
            "downloads" => Pane::Downloads,
            "settings" => Pane::Settings,
            "wireless" => Pane::Wireless,
            _ => return None,
        })
    }

    /// The panel's face a start on `p` shows: the camera's details for `settings`, Bluetooth and Wi-Fi for `wireless`,
    /// else shooting (the downloads are Activity's).
    pub fn face(p: Option<Pane>) -> Face {
        match p {
            Some(Pane::Settings) => Face::Info,
            Some(Pane::Wireless) => Face::Link,
            _ => Face::Shoot,
        }
    }
}

/// A camera change waiting for the user's confirmation.
enum Ask {
    /// URIs, items, items not downloaded
    Delete(Vec<String>, usize, usize),
    Fav(Vec<(String, bool)>),
    Format,
    Time,
}

pub fn mb(b: u64) -> String {
    match b {
        0..1_000_000_000 => tr!("{n} MB", n = format_args!("{:.1}", b as f64 / 1e6)),
        _ => tr!("{n} GB", n = format_args!("{:.2}", b as f64 / 1e9)),
    }
}

pub fn dur(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..3600 => format!("{}:{:02}", s / 60, s % 60),
        _ => format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
    }
}

/// The Clock row: the camera clock minus this computer's, s.
fn skew(s: i64) -> String {
    match s {
        -2..=2 => t("in sync with this computer").into(),
        s => tr!("{s} s from this computer", s = format_args!("{s:+}")),
    }
}

pub fn storage(s: &pb::Storage) -> String {
    use pb::Card::*;
    match s.card() {
        Ok => tr!(
            "{free} free of {total}",
            free = mb(s.free),
            total = mb(s.total)
        ),
        Missing => t("no SD card").into(),
        Full => t("SD card full").into(),
        Unformatted => t("SD card needs formatting").into(),
        Formatting => t("formatting").into(),
        x => format!("{x:?}"),
    }
}

pub struct Cam {
    w: Worker,
    pub tap: Taps,
    q: dl::Shared,
    auto: Arc<AtomicBool>,
    set: Set,
    pub info: Info,
    items: Vec<Item>,
    /// the album's thumbnail textures
    tex: Shelf,
    /// the picture search, which judges the album's items by their thumbnails: each one handed over as it comes
    pub sink: Option<mpsc::Sender<(String, Px)>>,
    /// items whose files are all in the destination folder
    have: HashSet<String>,
    /// counts changes of the album and of what is downloaded (the Library redoes its tiles)
    pub rev: u64,
    stats: Option<Stats>,
    pub face: Face,
    /// the Library is to show the album (a connect from Bluetooth and Wi-Fi)
    pub show: bool,
    /// test hook: say which camera connected (the runs must never reach the real one)
    log: bool,
    ask: Option<Ask>,
    typed: String,
    pw: bool,
    note: Option<(String, bool)>,
    dlg: Option<Receiver<Option<PathBuf>>>,
    wanted: Vec<String>,
    ctx: egui::Context,
    /// Bluetooth and Wi-Fi (none in tests of the rest)
    pub bt: Option<bt::Bt>,
    /// the session, or the connection opening, over the network the one click joined: once it ends, this computer goes
    /// back (whether the worker began it); the live preview starts once it is up
    own: Option<bool>,
    play: bool,
    /// the client id the camera authorizes
    id: String,
    /// the worker follows the bus
    usb: bool,
    /// a connect over USB or Wi-Fi reaches a real camera (off: a test-hook run without `realcam`)
    real: bool,
    /// test hook: import a card's whole album once it is listed
    pub import: bool,
    /// the queue's entries finished before today, as this start found them (Activity's Earlier while unchanged)
    old: HashMap<PathBuf, St>,
    /// the window sets these: the card an agent's `card_open` showed (its host's word: the Library's note while the
    /// album shows it), an agent's recording runs on its camera (how long since it began), what its takeover waits for
    /// (while the camera is not connected), an agent's delete on the camera ("An agent is deleting 9 files", while
    /// connected); Disconnect pressed while an agent records (the window asks)
    pub agent_card: Option<PathBuf>,
    pub agent_rec: Option<Duration>,
    pub wait: Option<String>,
    pub agent_del: Option<String>,
    pub disc: bool,
    /// the wait text as the not-connected state drew it in the last pass, the delete's as the header did (the test
    /// hook says them); a question of its or Bluetooth's drawn in the last pass (the menus' modal state,
    /// [`Cam::asking`])
    pub drew_wait: Option<String>,
    pub drew_del: Option<String>,
    pub drew_ask: bool,
}

/// The model the panel's header names: the connected camera's own, else the X6 on USB, which the window doesn't connect
/// (it would otherwise read as an X5 beside the X6's status), else the X5 this window is for.
fn header_model(i: &Info) -> &str {
    match (i.conn, &i.id, i.plug) {
        (Conn::On, Some(id), _) => &id.model,
        (Conn::Off, _, Some(Plug::X6)) => "Insta360 X6",
        _ => "Insta360 X5",
    }
}

/// The bar's camera state, and the rail's camera chip's tooltip. A mounted disk of the camera's own is the X5 in U-disk
/// mode (Webcam Mode has no disk), whatever the bus scan says; the scan's [`Plug::Disk`] (`070a:4027`) is the X5 as a
/// disk not mounted (yet), or the first seconds of app mode.
pub fn status(i: &Info) -> String {
    let app = t(
        "choose Android App on its USB menu for the full features (settings, capture, live preview)",
    );
    match (i.conn, i.plug, &i.id) {
        (Conn::On, _, Some(id)) => tr!(
            "{model} · firmware {firmware}",
            model = id.model,
            firmware = id.firmware
        ),
        (Conn::Connecting, ..) => match i.since.map_or(0, |t| t.elapsed().as_secs()) {
            s @ 3.. => tr!("Connecting… no answer for {s} s (gives up at 30 s)", s),
            _ => t("Connecting…").into(),
        },
        (_, Some(Plug::App), _) => t("X5 found").into(),
        (_, Some(Plug::X6), _) => t(
            "Insta360 X6 on USB in app mode: this window does not connect to an X6 yet; use --x6-status to read its status",
        )
        .into(),
        (_, p, _) => match (i.disk.iter().find(|v| v.cam.is_some()), &i.src) {
            (Some(v), Some(r)) if *r == v.root => {
                tr!(
                    "Camera in U-disk mode: the Library shows its card; {app}",
                    app
                )
            }
            (Some(_), _) => tr!(
                "Camera in U-disk mode: pick its card in the Library; {app}",
                app
            ),
            _ if p == Some(Plug::Disk) => tr!(
                "Camera in U-disk mode (or starting): its card shows in the Library once mounted; {app}",
                app
            ),
            _ if p == Some(Plug::Other) => {
                t("Insta360 camera in another USB mode: choose Android App on its USB menu").into()
            }
            _ if p == Some(Plug::X6) => t(
                "Insta360 X6 on USB in app mode: this window doesn't connect to an X6 yet (x5desk --x6-status in a \
                 terminal reads its status)",
            )
            .into(),
            (_, Some(_)) => {
                t("No camera: the Library shows a card; connect the X5 by USB in app mode").into()
            }
            _ => t("No camera: connect the X5 by USB in app mode").into(),
        },
    }
}

impl Cam {
    /// `usb`: follow the bus and connect (off for test-hook runs of other screens); `dls`: camera URIs to queue
    /// (test hook); `sim`: connect to this (a simulated camera) at once instead; `real`: without it a connect over
    /// USB reaches the real camera, and one over Wi-Fi does (off: a test-hook run without `realcam`, where they fail
    /// saying why). `p`: the client id and the
    /// thumbnail cache ([`Prefs::thumbs`](crate::settings::Prefs::thumbs)); `disks`: where to look for mounted cards;
    /// `ble`: the Bluetooth adapter and commands to run at once (test hook); `keep`: the camera settings and the
    /// download queue are the user's (not under the hook: neither read nor written); `defer`: the window takes the
    /// agents' endpoint over first (`mcp::window`), so a camera plugged in (the simulated one too) is connected only
    /// once that clears [`Tap::defer`](cam::camera::Tap::defer).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ctx: &egui::Context,
        pane: Option<Pane>,
        dls: &[String],
        usb: bool,
        sim: Option<Connect>,
        real: bool,
        p: &crate::settings::Prefs,
        disks: Option<disk::Watch>,
        ble: (bt::Open, Box<dyn Wlan>, Vec<bt::Cmd>),
        keep: bool,
        defer: bool,
    ) -> Cam {
        let cfg = crate::xdg("XDG_CONFIG_HOME", ".config").map(|d| d.join("x5desk"));
        let cfg = cfg.filter(|_| keep);
        let set = Set::load(cfg.as_ref().map(|d| d.join("camera")));
        let mut q = dl::Queue::load(cfg.map(|d| d.join("downloads")));
        for u in dls {
            q.add(u, set.dest.join(album::name(u)));
        }
        // a finished one's day: when its file (a stopped one's `.part`) last changed, looked at once
        let off = cam::camera::clock().2 as i64;
        let day = |t| crate::activity::day(t, off);
        let today = day(SystemTime::now());
        let old = (q.v.iter())
            .filter(|d| !matches!(d.st, St::Queued | St::Running))
            .filter(|d| {
                let f = match d.st {
                    St::Done => d.dst.clone(),
                    _ => media::part::of(&d.dst),
                };
                let m = std::fs::metadata(f).and_then(|m| m.modified());
                m.ok().is_none_or(|t| day(t) < today)
            })
            .map(|d| (d.dst.clone(), d.st))
            .collect();
        let q = Arc::new(Mutex::new(q));
        let s = sim.is_some();
        let mut c = Cam::with(
            ctx,
            pane,
            set,
            q,
            sim.unwrap_or_else(|| match real {
                true => Box::new(Camera::usb),
                false => cam::camera::none("replay="),
            }),
            p.thumbs(),
            usb && !s,
            defer,
        );
        if s {
            let _ = c.w.tx.send(Cmd::Plug(Plug::App));
            if !defer {
                let _ = c.w.tx.send(Cmd::Connect { clock: true });
            }
        }
        if let Some(d) = disks {
            let _ = c.w.tx.send(Cmd::Watch(d));
        }
        c.id.clone_from(&p.id);
        c.bt = Some(bt::Bt::new(ctx, ble.0, p.id.clone(), ble.1, ble.2));
        (c.log, c.old, c.real) = (!keep, old, real);
        c
    }

    pub fn dest(&self) -> &Path {
        &self.set.dest
    }

    /// The camera worker's commands (the `cdrop=` hook's bus, an agents' host's).
    pub fn cmds(&self) -> mpsc::Sender<Cmd> {
        self.w.tx.clone()
    }

    /// `save`: also in the camera settings file (not for the test hook's folder).
    pub fn set_dest(&mut self, d: PathBuf, save: bool) {
        self.set.dest = d;
        if save {
            self.set.save()
        } else {
            self.set.file = None
        }
        self.mark();
    }

    /// Asks for another download folder (the portal dialog blocks: off the UI thread); [`Cam::tick`] takes it.
    pub fn pick_dest(&mut self) {
        if self.dlg.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (ctx, d) = (self.ctx.clone(), self.set.dest.clone());
        thread::spawn(move || {
            let _ = tx.send(rfd::FileDialog::new().set_directory(d).pick_folder());
            ctx.request_repaint();
        });
        self.dlg = Some(rx);
    }

    #[allow(clippy::too_many_arguments)]
    fn with(
        ctx: &egui::Context,
        pane: Option<Pane>,
        set: Set,
        q: dl::Shared,
        connect: Connect,
        cache: Cache,
        usb: bool,
        defer: bool,
    ) -> Cam {
        let auto = Arc::new(AtomicBool::new(set.auto));
        let (c, tap) = (ctx.clone(), Taps::default());
        // before the worker hears the bus
        tap.lock().unwrap().defer = defer;
        let w = Worker::spawn(
            connect,
            q.clone(),
            cache,
            auto.clone(),
            usb,
            tap.clone(),
            move || c.request_repaint(),
        );
        Cam {
            w,
            tap,
            q,
            auto,
            set,
            info: Info::default(),
            items: vec![],
            tex: Shelf::default(),
            sink: None,
            have: HashSet::new(),
            rev: 0,
            stats: None,
            face: Pane::face(pane),
            show: false,
            log: false,
            ask: None,
            typed: String::new(),
            pw: false,
            note: None,
            dlg: None,
            wanted: vec![],
            ctx: ctx.clone(),
            bt: None,
            own: None,
            play: false,
            id: String::new(),
            usb,
            real: true,
            import: false,
            old: HashMap::new(),
            agent_card: None,
            agent_rec: None,
            wait: None,
            agent_del: None,
            disc: false,
            drew_wait: None,
            drew_del: None,
            drew_ask: false,
        }
    }

    /// Recordings in the destination folder and finished downloads elsewhere, one file per recording, oldest
    /// first (for the Library: what is there, also after the queue let go of it).
    pub fn done(&self) -> Vec<PathBuf> {
        let q = self.q.lock().unwrap();
        let mut v: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&self.set.dest)
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .chain(
                q.v.iter()
                    .filter(|d| d.st == St::Done)
                    .map(|d| d.dst.clone()),
            )
            .filter(|p| {
                p.extension().is_some_and(|e| {
                    ["insv", "lrv", "mp4"]
                        .iter()
                        .any(|x| e.eq_ignore_ascii_case(x))
                })
            })
            .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
            .collect();
        v.sort_by(|a, b| b.cmp(a));
        let mut seen = HashSet::new();
        v.retain(|x| {
            seen.insert(crate::library::key(
                &x.1.file_name().unwrap_or_default().to_string_lossy(),
            ))
        });
        v.into_iter().rev().map(|x| x.1).collect()
    }

    /// A Camera screen whose worker is the caller: reports go in through the sender, commands come out of the receiver.
    #[cfg(test)]
    pub fn headless(dest: PathBuf, q: dl::Shared) -> (Cam, mpsc::Sender<Up>, Receiver<Cmd>) {
        let set = Set {
            dest,
            auto: false,
            file: None,
        };
        let none: Connect = Box::new(|| Err(link::Error::NoDevice).into());
        let ctx = egui::Context::default();
        let mut c = Cam::with(&ctx, None, set, q, none, Cache::at(None), false, false);
        let ((tx, crx), (utx, rx)) = (mpsc::channel(), mpsc::channel());
        c.w = Worker::fake(tx, rx);
        (c, utx, crx)
    }

    /// The album: the camera's items, or the card's ([`Cam::card`]).
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// The card the album shows (its mount point); none: the camera's album.
    pub fn card(&self) -> Option<&Path> {
        self.info.src.as_deref()
    }

    /// The album's commands that change the camera work: it is connected and the album is its own.
    pub fn on(&self) -> bool {
        self.info.conn == Conn::On && self.info.src.is_none()
    }

    /// All of the item's files are in the download folder.
    pub fn have(&self, k: &str) -> bool {
        self.have.contains(k)
    }

    /// The item's thumbnail once its answer came (`Some(None)`: it has none); counts as drawn in this frame.
    pub fn thumb(&self, k: &str) -> Option<Option<&egui::TextureHandle>> {
        self.tex.get(k)
    }

    /// After a frame that drew the album: the thumbnails it lacked go first (`want`, as shown), and the textures past
    /// the cap go, the least recently drawn first, never one drawn in this frame.
    pub fn drawn(&mut self, want: Vec<String>) {
        self.tex.end();
        if !want.is_empty() && want != self.wanted {
            let _ = self.w.tx.send(Cmd::Want(want.clone()));
            self.wanted = want;
        }
    }

    /// Shows a card's album (its mount point), or the camera's.
    pub fn source(&self, r: Option<PathBuf>) {
        if r != self.info.src {
            let _ = self.w.tx.send(Cmd::Source(r));
        }
    }

    pub fn refresh(&self) {
        let _ = self.w.tx.send(Cmd::Refresh);
    }

    /// Disconnect (the header's, the menus' while the window hosts no agents): while an agent's recording runs on the
    /// camera (`agent_rec`, as the Camera place read it this pass) the window asks first (`disc`, `App::agents_acts`).
    pub fn disconnect(&mut self) {
        match self.agent_rec {
            Some(_) => self.disc = true,
            None => drop(self.w.tx.send(Cmd::Disconnect)),
        }
    }

    /// One of its questions shows: a camera change's (on the Library and the Camera place), as the last pass drew it
    /// (`drew_ask`, which the window clears before each pass's screens): one asked and not drawn (another place shows)
    /// holds no key of the menus'.
    pub fn asking(&self) -> bool {
        self.drew_ask
    }

    /// Copies the items' files into the download folder: from the camera, or a card's imported.
    pub fn download(&self, its: &[&Item]) {
        let mut q = self.q.lock().unwrap();
        for u in its.iter().flat_map(|it| &it.uris) {
            let dst = self.set.dest.join(album::name(u));
            match &self.info.src {
                Some(r) => q.add(&format!("file://{}", r.join(&u[1..]).display()), dst),
                None => q.add(u, dst),
            }
        }
        q.save();
    }

    /// Asks to delete the items from the camera.
    pub fn delete(&mut self, its: &[&Item]) {
        let u: Vec<String> = its.iter().flat_map(|it| it.uris.clone()).collect();
        let not = its.iter().filter(|it| !self.have.contains(&it.key)).count();
        self.ask = Some(Ask::Delete(u, its.len(), not));
    }

    /// Asks to mark the items as favorites on the camera, or to unmark them.
    pub fn fav(&mut self, its: &[&Item], on: bool) {
        self.ask = Some(Ask::Fav(
            its.iter().map(|it| (it.flag().to_owned(), on)).collect(),
        ));
    }

    /// Any of the item's files waits in the download queue or is on its way.
    pub fn queued(&self, it: &Item) -> bool {
        let q = self.q.lock().unwrap();
        let d: Vec<PathBuf> = (it.uris.iter())
            .map(|u| self.set.dest.join(album::name(u)))
            .collect();
        q.v.iter().any(|x| x.st != St::Done && d.contains(&x.dst))
    }

    /// The file an item opens from: the downloaded one, else straight from the card; none for what opens nowhere or
    /// a camera item not downloaded.
    pub fn file(&self, it: &Item) -> Option<PathBuf> {
        let have = self.have.contains(&it.key);
        let ok = it.kind == Kind::Video || crate::photo::is(Path::new(&it.uris[0]));
        match (&self.info.src, have) {
            _ if !ok => None,
            (Some(r), false) => Some(r.join(&it.uris[0][1..])),
            (_, true) => Some(self.set.dest.join(album::name(&it.uris[0]))),
            _ => None,
        }
    }

    /// Nothing pending: the bus was looked at, an automatic connection was tried, an album has its thumbnails, a
    /// card's too, Bluetooth and Wi-Fi's flows are done while shown (test hook).
    pub fn idle(&self) -> bool {
        let i = &self.info;
        let link = self.face == Face::Link || i.conn != Conn::On;
        (i.plug.is_some() || !self.usb)
            && (i.src.is_none() || self.stats.is_some())
            && (!link || self.bt.as_ref().is_none_or(bt::Bt::idle))
            && match i.conn {
                Conn::Connecting => false,
                Conn::On => i.busy || self.stats.is_some(),
                Conn::Off => i.plug != Some(Plug::App) || !self.set.auto || i.tries > 0,
            }
    }

    /// Which items' files are all in the download folder.
    fn mark(&mut self) {
        let d: HashSet<std::ffi::OsString> = std::fs::read_dir(&self.set.dest)
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.file_name()))
            .collect();
        self.have = self
            .items
            .iter()
            .filter(|it| {
                it.uris
                    .iter()
                    .all(|u| d.contains(std::ffi::OsStr::new(album::name(u))))
            })
            .map(|it| it.key.clone())
            .collect();
        self.rev += 1;
    }

    /// Every frame: takes what the worker reported. Returns files that finished downloading.
    pub fn tick(&mut self) -> Vec<PathBuf> {
        let mut done = vec![];
        while let Ok(u) = self.w.rx.try_recv() {
            match u {
                Up::Info(i) => {
                    // a card's album stays when the camera goes, another source's goes
                    if i.conn != Conn::On && self.info.conn == Conn::On && i.src.is_none()
                        || i.src != self.info.src
                    {
                        (self.items, self.stats) = (vec![], None);
                        self.tex.clear();
                        self.wanted.clear();
                        self.rev += 1;
                    }
                    if let Some(id) = i.id.as_ref().filter(|_| self.log && self.info.id.is_none()) {
                        eprintln!("x5desk: camera {} serial {} connected", id.model, id.serial)
                    }
                    if let Some(on) = &mut self.own {
                        match i.conn {
                            Conn::Off if *on => {
                                (self.own, self.play) = (None, false);
                                if let Some(b) = &self.bt {
                                    b.send(bt::Cmd::Leave)
                                }
                            }
                            Conn::Off => {}
                            _ => *on = true,
                        }
                    }
                    self.info = i
                }
                Up::Album(v, _) => {
                    self.items = v;
                    self.mark();
                    if let Some(r) = self.info.src.as_ref().filter(|_| self.import) {
                        self.import = false;
                        let mut q = self.q.lock().unwrap();
                        for u in self.items.iter().flat_map(|it| &it.uris) {
                            let src = format!("file://{}", r.join(&u[1..]).display());
                            q.add(&src, self.set.dest.join(album::name(u)));
                        }
                        q.save();
                    }
                }
                Up::Thumb(k, t) => {
                    if let (Some(s), Some(p)) = (&self.sink, &t)
                        && s.send((k.clone(), (p.0, p.1, p.2.to_vec()))).is_err()
                    {
                        self.sink = None
                    }
                    // a big card: the ones off screen wait until they are shown, the worker sends them again then
                    let w = self.wanted.contains(&k);
                    self.tex.put(&self.ctx, k, t, w)
                }
                Up::Done(p) => {
                    self.mark();
                    done.push(p)
                }
                Up::Note(s, e) => {
                    if e {
                        eprintln!("x5desk: camera: {s}")
                    }
                    self.note = Some((s, e))
                }
                Up::Stats(s) => {
                    eprintln!(
                        "x5desk: album of {} items listed in {:.0} ms; thumbnails: {} from the camera ({}) and {} \
                         from the cache in {:.2} s",
                        self.items.len(),
                        s.list_ms,
                        s.cam,
                        mb(s.bytes as u64),
                        s.cached,
                        s.secs
                    );
                    self.stats = Some(s)
                }
                // an agent's command's outcome: its host's
                Up::Acted(..) => {}
            }
        }
        if let Some(r) = &self.dlg
            && let Ok(p) = r.try_recv()
        {
            self.dlg = None;
            if let Some(p) = p {
                self.set_dest(p, true)
            }
        }
        if self.q.lock().unwrap().v.iter().any(|d| d.st == St::Running) {
            self.ctx.request_repaint_after(Duration::from_millis(250));
        }
        let there = self.bt.as_mut().is_some_and(|b| {
            b.tick();
            b.entered()
        });
        if there {
            match self.wifi() {
                true => (self.own, self.play) = (Some(false), true),
                false => drop(self.bt.as_ref().map(|b| b.send(bt::Cmd::Leave))),
            }
        }
        done
    }

    /// The Camera place: the header; with the camera connected (or Webcam Mode) the picture and the panel's face, without
    /// it the way to connect beside the panel's connection face.
    pub fn ui(&mut self, ui: &mut egui::Ui, rs: &RenderState, cap: &mut Capture) {
        egui::Panel::top("cam head")
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 12)))
            .show(ui, |ui| self.head(ui, cap));
        self.dialog(ui.ctx());
        let on = self.info.conn == Conn::On;
        if on && std::mem::take(&mut self.play) {
            cap.start()
        }
        let web = cap.src == Src::Webcam;
        let face = if on { self.face } else { Face::Link };
        let w = if ui.available_width() >= 1100.0 {
            340.0
        } else {
            300.0
        };
        egui::Panel::right("cam side")
            .resizable(false)
            .exact_size(w)
            .frame(egui::Frame::new().fill(PANEL))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if web {
                            cap.webcam(ui);
                        }
                        if face != Face::Shoot && on {
                            viewer::section(ui, false, |ui| {
                                if viewer::quiet(ui, Some(BACK), "Shooting", false).clicked() {
                                    self.face = Face::Shoot
                                }
                            });
                        }
                        match face {
                            Face::Shoot => cap.shoot(ui),
                            Face::Info => self.info(ui, cap.facts()),
                            Face::Link => self.link(ui),
                        }
                    })
            });
        egui::CentralPanel::no_frame().show(ui, |ui| match on || web {
            true => cap.picture(ui, rs),
            false => self.empty(ui),
        });
    }

    /// The header's second line: link, firmware and clock, or what the bus shows; its tooltip.
    fn line(&self) -> (String, String) {
        let i = &self.info;
        let auto = t(match self.set.auto {
            true => "auto-connect on",
            false => "auto-connect off",
        });
        let s = match (i.conn, &i.id, i.plug) {
            (Conn::On, Some(id), _) => {
                let via = t(if i.net { "Wi-Fi" } else { "USB" });
                let c = i
                    .skew
                    .map_or(t("clock set to this computer's").into(), |s| {
                        tr!("clock {skew}", skew = skew(s))
                    });
                let s = tr!(
                    "{via} · firmware {firmware} · {c}",
                    via,
                    firmware = id.firmware,
                    c
                );
                let tip = t(
                    "X5Desk sets the camera's clock and time zone to this computer's on every connect (Sync \
                             time, in the camera's details, sets it again); the X5 doesn't report its clock back (fw \
                             v1.13.21)",
                );
                return (s, tip.into());
            }
            (Conn::Connecting, ..) => match i.since.map_or(0, |t| t.elapsed().as_secs()) {
                s @ 3.. => tr!("no answer for {s} s (gives up at 30 s)", s),
                _ => t("asking the camera…").into(),
            },
            (_, _, Some(Plug::App)) => tr!("on USB in app mode · {auto}", auto),
            (_, _, Some(Plug::Disk)) => t("on USB in U-disk mode").into(),
            (_, _, Some(Plug::Other)) => t("on USB in another mode").into(),
            (_, _, Some(Plug::X6)) => t("X6 on USB in app mode · status available").into(),
            _ => tr!("not on USB · {auto}", auto),
        };
        (s, status(i))
    }

    /// The header: the camera's name, state and line; battery, card, time left; Live preview | Webcam Mode, the
    /// camera's details, Disconnect (Cancel while connecting).
    fn head(&mut self, ui: &mut egui::Ui, cap: &mut Capture) {
        let (line, tip) = self.line();
        let i = &self.info;
        let (on, web, st) = (i.conn == Conn::On, cap.web_ok(), &cap.st);
        let since = st.since.filter(|_| on && crate::capture::running(st.cap));
        let (state, c) = match i.conn {
            Conn::On => match since {
                Some(s) => (
                    tr!("Recording {t}", t = dur(s.elapsed().as_millis() as u64)),
                    RECORD,
                ),
                None => (t("Connected").into(), GREEN),
            },
            Conn::Connecting => (t("Connecting…").into(), SECOND),
            Conn::Off if i.plug == Some(Plug::App) => (t("Found on USB").into(), SECOND),
            Conn::Off => (t("Not connected").into(), QUIET),
        };
        if i.conn == Conn::Connecting || since.is_some() {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        let model = header_model(i);
        let mut disc = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            tile(ui, 36.0);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(model).font(semibold(15.0)).color(TEXT));
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(7.0, 14.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.5, c);
                    ui.add_space(-3.0);
                    ui.label(egui::RichText::new(state).font(medium(12.0)).color(c));
                });
                ui.label(egui::RichText::new(line).size(12.0).color(QUIET))
                    .on_hover_text(tip);
            });
            ui.add_space(6.0);
            if on {
                if let Some(b) = st.o.battery.as_ref().or(i.battery.as_ref()) {
                    let ((l, chg), lo) = (level(b), low(b));
                    let s = match chg {
                        true => tr!("{l} % · charging", l),
                        false => tr!("{l} %", l),
                    };
                    let tip = match lo {
                        true => "Charge the camera: it shuts down when the battery is empty",
                        false => "The camera's battery",
                    };
                    chip(
                        ui,
                        Lead::Battery(l, lo),
                        &s,
                        if lo { DANGER } else { TEXT },
                        tip,
                    );
                }
                if let Some(s) = st.o.storage.as_ref().or(i.storage.as_ref()) {
                    match s.card() {
                        pb::Card::Ok => {
                            let used = 1.0 - s.free as f32 / s.total.max(1) as f32;
                            let c = if s.free < 2_000_000_000 { DANGER } else { TEXT };
                            let f = tr!("{size} free", size = mb(s.free));
                            chip(
                                ui,
                                Lead::Bar(used),
                                &f,
                                c,
                                &tr!("SD card: {state}", state = storage(s)),
                            )
                        }
                        _ => chip(ui, Lead::No, &storage(s), DANGER, ""),
                    }
                }
                let photo = st.mode.as_deref().is_some_and(conf::photo);
                match (
                    photo,
                    st.o.photos_left,
                    st.o.video_left.max(st.po.time_left),
                ) {
                    (true, n, _) if n > 0 => {
                        chip(ui, Lead::No, &tr!("{n} photos left", n), TEXT, "")
                    }
                    (false, _, x) if x > 0 => {
                        let s = tr!(
                            "{t} h of video left",
                            t = format_args!("{}:{:02}", x / 3600, x / 60 % 60)
                        );
                        chip(ui, Lead::No, &s, TEXT, "At the current resolution")
                    }
                    _ => {}
                }
                if let Some(t) = st
                    .temp
                    .as_ref()
                    .filter(|t| t.level >= pb::Temp::High as i32)
                {
                    let s = tr!("Hot · {c} °C", c = t.celsius);
                    chip(
                        ui,
                        Lead::No,
                        &s,
                        DANGER,
                        "The camera is hot: it may stop recording",
                    )
                }
                if let Some((n, true)) = &self.note {
                    let n = tx(n);
                    let s: String = n.chars().take(40).collect();
                    chip(ui, Lead::No, &s, DANGER, &n)
                }
                // an agent's delete through this window's host (the camera's other writes wait for it)
                if let Some(s) = &self.agent_del {
                    let tip =
                        "Through this window: the camera's other changes wait until it is done";
                    chip(ui, Lead::No, s, AMBER, tip);
                    self.drew_del = Some(s.clone())
                }
            }
            // at the right: on this row, or right-aligned on the next one when it doesn't fit
            let items = ["Live preview", "Webcam Mode"];
            let uvc = "The camera in Webcam Mode (UVC): its own 360° equirect or flat picture";
            let tips = [
                "The camera in app mode (USB): its preview, stitched here",
                if web { uvc } else { crate::webcam::ONLY },
            ];
            // Cancel here only over Webcam Mode: the not-connected state has its own
            let b = match i.conn {
                Conn::On => Some("Disconnect"),
                Conn::Connecting if cap.src == Src::Webcam => Some("Cancel"),
                _ => None,
            };
            let pw = pills_w(ui, &items, 13.0);
            let bw = b.map_or(0.0, |s| {
                ui.painter()
                    .layout_no_wrap(t(s).into(), medium(13.0), TEXT)
                    .size()
                    .x
                    + 36.0
            });
            let w = pw + bw + if on { 42.0 } else { 0.0 };
            if ui.available_size_before_wrap().x < w {
                ui.end_row();
            }
            ui.add_space((ui.available_size_before_wrap().x - w).max(0.0));
            let (r, _) = ui.allocate_exact_size(egui::vec2(pw, 34.0), egui::Sense::hover());
            if let Some(k) = pills(
                ui,
                r,
                "src",
                &items,
                Some(cap.src as usize),
                false,
                &tips,
                // Webcam Mode where it doesn't run: its tip says why, it isn't picked
                &[true, web],
                13.0,
            ) {
                cap.src = [Src::Preview, Src::Webcam][k];
            }
            if on {
                let tip = "This camera: its details, clock, Wi-Fi, SD card, connection";
                if viewer::ghost(ui, INFO, tip, self.face != Face::Shoot).clicked() {
                    self.face = match self.face {
                        Face::Shoot => Face::Info,
                        _ => Face::Shoot,
                    };
                }
            }
            // Disconnect while an agent's recording runs on this camera: the window asks first
            if let Some(s) = b
                && (btn(ui, None, s, false, false, None, true).clicked()
                    || (s == "Disconnect" && crate::press::hit("disconnect")))
            {
                match s {
                    "Disconnect" => disc = true,
                    _ => drop(self.w.tx.send(Cmd::Disconnect)),
                }
            }
        });
        if disc {
            self.disconnect()
        }
    }

    /// Auto-connect's switch.
    fn auto_row(&mut self, ui: &mut egui::Ui) {
        let tip = "Connect as soon as the X5 shows up on USB in app mode";
        if viewer::row(ui, "Auto-connect", self.set.auto, tip) {
            self.set.auto = !self.set.auto;
            self.auto.store(self.set.auto, Relaxed);
            self.set.save();
            // a camera already plugged in gets no plug event
            if self.set.auto && self.info.conn == Conn::Off && self.info.plug == Some(Plug::App) {
                let _ = self.w.tx.send(Cmd::Connect { clock: true });
            }
        }
    }

    /// Not connected: what is happening, the last error, the next step, the ways to connect.
    fn empty(&mut self, ui: &mut egui::Ui) {
        let r = ui.available_rect_before_wrap();
        ui.painter().rect_filled(r, 0.0, VIDEO);
        let i = &self.info;
        let title = t(match (i.conn, i.plug) {
            (Conn::Connecting, _) => "Connecting to the X5…",
            (_, Some(Plug::App)) => "X5 found on USB",
            (_, Some(Plug::Disk)) => "Camera in U-disk mode",
            (_, Some(Plug::Other)) => "Camera in another USB mode",
            (_, Some(Plug::X6)) => "Insta360 X6 on USB",
            _ => "No camera connected",
        });
        let (s, waits) = match (i.conn, i.plug, &self.wait) {
            // this window waits to take agents over: what for
            (Conn::Off, _, Some(w)) => (w.clone(), true),
            (Conn::Off, Some(Plug::App), _) => (
                t("The X5 is on USB in app mode: connect for its live preview, modes and settings.")
                    .into(),
                false,
            ),
            _ => (status(i), false),
        };
        let err = self
            .note
            .clone()
            .filter(|n| n.1)
            .map(|n| (tx(&n.0).into_owned(), n.1));
        let bt = self.bt.as_ref().map(|b| &b.st);
        let going = bt.is_some_and(|b| b.going);
        // the one click: with the cable in the X5 ignores Bluetooth
        let click = i.conn == Conn::Off
            && matches!(i.plug, None | Some(Plug::None))
            && bt.is_some()
            && ::ble::wlan::CAN;
        let (title, s, err) = match bt {
            Some(b) if going => {
                let s = b.busy.map_or(String::new(), |s| format!("{}…", t(s)));
                (t("Connecting to the X5…"), s, None)
            }
            Some(b) if click && err.is_none() => {
                let s = match waits {
                    true => s,
                    false => {
                        t("Turn the camera on, then connect over Wi-Fi or plug it in by USB").into()
                    }
                };
                (title, s, b.note.clone().filter(|n| n.1))
            }
            _ => (title, s, err),
        };
        let act = match (i.conn, i.plug) {
            _ if going => Some(("Cancel", false)),
            (Conn::Off, Some(Plug::App)) => Some(("Connect", true)),
            (Conn::Connecting, _) => Some(("Cancel", false)),
            _ if click => Some(("Connect over Wi-Fi", true)),
            _ => None,
        };
        let cw = (r.width() - 48.0).min(480.0);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.add_space(((r.height() - 400.0) / 2.0).max(24.0));
                ui.horizontal(|ui| {
                    ui.add_space((r.width() - cw) / 2.0);
                    ui.vertical(|ui| {
                        ui.set_width(cw);
                        ui.spacing_mut().item_spacing.y = 8.0;
                        tile(ui, 48.0);
                        ui.label(egui::RichText::new(title).font(semibold(20.0)).color(TEXT));
                        viewer::text(ui, &s, 13.0, SECOND);
                        self.drew_wait = waits.then(|| s.clone());
                        if let Some((e, _)) = &err {
                            viewer::text(ui, e, 13.0, DANGER);
                        }
                        if let Some((a, main)) = act {
                            ui.add_space(4.0);
                            // the test hook's `press=connect` presses Connect as a click on it would
                            if btn(ui, None, a, main, false, None, true).clicked()
                                || (a == "Connect" && crate::press::hit("connect"))
                            {
                                match (a, &self.bt) {
                                    ("Connect over Wi-Fi", Some(b)) => {
                                        self.note = None;
                                        b.send(bt::Cmd::Go)
                                    }
                                    ("Cancel", Some(b)) if going => b.send(bt::Cmd::Cancel),
                                    ("Connect", _) => {
                                        let _ = self.w.tx.send(Cmd::Connect { clock: true });
                                    }
                                    _ => drop(self.w.tx.send(Cmd::Disconnect)),
                                }
                            }
                            if click {
                                let s = "Finds the camera over Bluetooth, joins its own Wi-Fi and starts the live \
                                         preview. This computer leaves its Wi-Fi network until you disconnect: without \
                                         another connection, such as Ethernet, it is offline meanwhile. The first time, \
                                         allow this computer on the camera's screen.";
                                viewer::text(ui, s, 12.0, SECOND);
                            }
                        }
                        ui.add_space(14.0);
                        // the ways below are the X5's: with an X6 on USB they'd point to connections it can't make
                        if i.plug == Some(Plug::X6) && i.conn == Conn::Off {
                            return;
                        }
                        caps(ui, "Ways to connect");
                        for (k, v) in [
                            (
                                "USB",
                                "Plug the X5 in and choose Android App on its USB menu: settings, capture and the live \
                                 preview. With Auto-connect on, X5Desk connects by itself.",
                            ),
                            (
                                "Wi-Fi",
                                "Over the camera's own network, with no cable. Turn the camera on first.",
                            ),
                            (
                                "Bluetooth",
                                match ::ble::WAKES {
                                    true => {
                                        "At the side: the way to Wi-Fi step by step, with a wake-up for a camera in \
                                         standby."
                                    }
                                    false => "At the side: the way to Wi-Fi step by step.",
                                },
                            ),
                        ] {
                            ui.add_space(-4.0);
                            ui.label(egui::RichText::new(t(k)).font(semibold(13.0)).color(TEXT));
                            ui.add_space(-6.0);
                            viewer::text(ui, v, 12.0, SECOND);
                        }
                    });
                });
            });
    }

    /// The panel's connection face: USB with Auto-connect, then Bluetooth and Wi-Fi (`bt`).
    fn link(&mut self, ui: &mut egui::Ui) {
        let usb = self.info.plug == Some(Plug::App);
        viewer::section(ui, false, |ui| {
            caps(ui, "USB");
            // with an X6 on USB, the X5's instructions would have the user switch a camera already in app mode
            if self.info.plug == Some(Plug::X6) && self.info.conn == Conn::Off {
                viewer::text(ui, &status(&self.info), 12.0, SECOND);
                return;
            }
            let s = "Plug the X5 in and choose Android App on its USB menu.";
            viewer::text(ui, s, 12.0, SECOND);
            self.auto_row(ui);
        });
        let mut a = None;
        viewer::section(ui, true, |ui| {
            caps(ui, "Bluetooth and Wi-Fi");
            if let Some(b) = &mut self.bt {
                a = b.ui(ui, usb)
            }
        });
        match a {
            Some(bt::Act::Usb) => {
                self.show = true;
                if self.info.conn == Conn::Off && usb {
                    let _ = self.w.tx.send(Cmd::Connect { clock: true });
                }
            }
            Some(bt::Act::Wifi) => drop(self.wifi()),
            None => {}
        }
    }

    /// Connects to the camera over its own network, unless the run reaches no real camera: then it says so.
    fn wifi(&mut self) -> bool {
        if !self.real {
            let n = format!("Wi-Fi: {NOREAL}");
            eprintln!("x5desk: camera: {n}");
            self.note = Some((n, true));
            return false;
        }
        let (id, clock) = (self.id.clone(), true);
        let ip = ::ble::wlan::CAMERA.into();
        let _ = self.w.tx.send(Cmd::Wifi { ip, id, clock });
        self.show = true;
        true
    }

    /// The panel's face of the camera's details: identity, battery, card, clock (Sync time), what the capture worker
    /// knows, the camera's Wi-Fi, Format, Auto-connect and the way to Bluetooth and Wi-Fi.
    fn info(&mut self, ui: &mut egui::Ui, facts: Vec<(&'static str, String, bool)>) {
        let i = self.info.clone();
        let Some(id) = i.id.as_ref().filter(|_| i.conn == Conn::On) else {
            return;
        };
        viewer::section(ui, false, |ui| {
            caps(ui, "This camera");
            ui.spacing_mut().item_spacing.y = 6.0;
            let unknown = || t("unknown").to_string();
            kv(ui, "Model", &id.model, TEXT);
            kv(ui, "Firmware", &id.firmware, TEXT);
            kv(ui, "Serial number", &id.serial, TEXT);
            kv(
                ui,
                "Battery",
                &i.battery.as_ref().map_or_else(unknown, battery),
                TEXT,
            );
            kv(
                ui,
                "Storage",
                &i.storage.as_ref().map_or_else(unknown, storage),
                TEXT,
            );
            // the X5 leaves the clock out of its answer (fw v1.13.21)
            let c = i.skew.map_or(t("not reported by the camera").into(), skew);
            kv(ui, "Clock", &c, TEXT);
            ui.add_space(4.0);
            if btn(ui, None, "Sync time…", false, false, None, true)
                .on_hover_text(t("Set the camera clock and time zone to this computer's"))
                .clicked()
                || crate::press::hit("sync-time")
            {
                self.ask = Some(Ask::Time);
            }
        });
        if !facts.is_empty() {
            viewer::section(ui, false, |ui| {
                caps(ui, "Capture");
                ui.spacing_mut().item_spacing.y = 6.0;
                for (k, v, w) in facts {
                    kv(ui, k, &v, if w { DANGER } else { TEXT });
                }
            });
        }
        viewer::section(ui, false, |ui| {
            caps(ui, "Camera Wi-Fi");
            ui.spacing_mut().item_spacing.y = 6.0;
            match &i.wifi {
                Some((ssid, pw)) => {
                    kv(ui, "Name", ssid, TEXT);
                    let p = match self.pw {
                        true => pw.clone(),
                        false => "•".repeat(pw.chars().count()),
                    };
                    kv(ui, "Password", &p, TEXT);
                    let s = if self.pw { "Hide" } else { "Show" };
                    if viewer::quiet(ui, None, s, self.pw).clicked() {
                        self.pw = !self.pw;
                    }
                }
                None => viewer::text(ui, "The camera did not report its Wi-Fi.", 12.0, QUIET),
            }
        });
        viewer::section(ui, false, |ui| {
            caps(ui, "SD card");
            if btn(ui, None, "Format SD card…", false, true, None, true).clicked() {
                self.typed.clear();
                self.ask = Some(Ask::Format);
            }
        });
        viewer::section(ui, true, |ui| {
            caps(ui, "Connection");
            self.auto_row(ui);
            if viewer::quiet(ui, Some(NEXT), "Bluetooth and Wi-Fi", false).clicked() {
                self.face = Face::Link;
            }
            if let Some((n, e)) = &self.note {
                viewer::text(ui, &tx(n), 12.0, if *e { DANGER } else { QUIET });
            }
        });
    }

    /// The download queue's items running or waiting: the rail's count.
    pub fn busy(&self) -> usize {
        let q = self.q.lock().unwrap();
        let k: HashSet<String> = (q.v.iter())
            .filter(|d| matches!(d.st, St::Queued | St::Running))
            .map(|d| album::key_of(&d.uri))
            .collect();
        k.len()
    }

    /// The download queue as Activity's rows: one per item (its files by the album's key, `album::key_of`), in the
    /// order they run (the queue's order of each one's first file running or waiting, else of its first file), its
    /// main file (no proxy) its name and index.
    pub fn rows(&self) -> Vec<Row> {
        let q = self.q.lock().unwrap();
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut g: Vec<Vec<usize>> = vec![];
        for (i, d) in q.v.iter().enumerate() {
            let n = g.len();
            match *at.entry(album::key_of(&d.uri)).or_insert(n) {
                k if k < n => g[k].push(i),
                _ => g.push(vec![i]),
            }
        }
        let on = |i: &usize| matches!(q.v[*i].st, St::Running | St::Queued);
        g.sort_by_key(|fs| *fs.iter().find(|i| on(i)).unwrap_or(&fs[0]));
        let (on, vols) = (self.info.conn == Conn::On, &self.info.disk);
        let from = match (on, self.info.net) {
            (false, _) => t("From the X5"),
            (_, false) => t("From the X5 over USB"),
            _ => t("From the X5 over Wi-Fi"),
        };
        let mut prev: Option<&str> = None;
        let mut v = vec![];
        for fs in &g {
            let m = *(fs.iter().find(|&&i| !q.v[i].name().starts_with("LRV_"))).unwrap_or(&fs[0]);
            let d0 = &q.v[m];
            let ds = || fs.iter().map(|&i| &q.v[i]);
            let any = |s: St| ds().any(|d| d.st == s);
            let st = [St::Running, St::Queued, St::Failed, St::Paused]
                .into_iter()
                .find(|s| any(*s))
                .unwrap_or(St::Done);
            // a finished file's bytes as its size; a file not started counts nothing yet
            let (n, all) = ds().fold((0, 0), |(n, a), d| {
                let (k, m) = (d.prog.done.load(Relaxed), d.prog.total.load(Relaxed));
                match d.st {
                    St::Done => (n + m.max(k), a + m.max(k)),
                    _ => (n + k, a + m),
                }
            });
            let name = d0
                .name()
                .rsplit_once('.')
                .map_or(d0.name(), |s| s.0)
                .to_string();
            let folder = (d0.dst.parent().and_then(|p| p.file_name()))
                .map_or(String::new(), |n| n.to_string_lossy().into());
            let src = match dl::local(&d0.uri) {
                Some(_) => t("From the card"),
                None => from,
            };
            let sub = tr!(
                "{from} · {files} → {folder}",
                from = src,
                files = trn!(fs.len(), "{n} file", "{n} files", n = fs.len()),
                folder = tr!("{name} folder", name = folder)
            );
            let err = ds()
                .map(|d| &d.err)
                .find(|e| !e.is_empty())
                .map(|e| tx(e).into_owned());
            let f = (all > 0).then(|| n as f32 / all as f32);
            let (mut bar, mut bad, mut why) = (None, false, None);
            let (s1, mut s2, acts) = match st {
                St::Running => {
                    bar = f.or(Some(0.0));
                    let r = ds().find(|d| d.st == St::Running).map_or(0.0, |d| d.rate);
                    let s1 = match all {
                        0 => t("Starting").into(),
                        _ => tr!("{done} of {total}", done = mb(n), total = mb(all)),
                    };
                    let s2 = match r > 0.0 {
                        true => tr!(
                            "{rate} MB/s · about {eta} left",
                            rate = format_args!("{:.1}", r / 1e6),
                            eta = mmss(all.saturating_sub(n) as f64 / r)
                        ),
                        false => String::new(),
                    };
                    (s1, s2, vec![Act::Stop])
                }
                St::Queued => {
                    // the worker's mount table, not a stat of every queued file each frame
                    let card = ds().find_map(|d| dl::local(&d.uri));
                    let s2 = match card {
                        Some(p) if !vols.iter().any(|v| p.starts_with(&v.root)) => {
                            t("waiting for the card").into()
                        }
                        None if !on => t("waiting for the camera").into(),
                        _ => prev.map_or(t("next").into(), |p| tr!("after {b}", b = short(p))),
                    };
                    (t("Queued").into(), s2, vec![Act::Cancel])
                }
                St::Failed => {
                    (bar, bad, why) = (f, true, err.clone());
                    let s1 = match all {
                        0 => t("Failed").into(),
                        _ => tr!("Failed at {done} of {total}", done = mb(n), total = mb(all)),
                    };
                    (
                        s1,
                        err.clone().unwrap_or_default(),
                        vec![Act::Retry, Act::Remove],
                    )
                }
                St::Paused => {
                    let s1 = match all {
                        0 => t("Stopped").into(),
                        _ => tr!(
                            "Stopped at {done} of {total}",
                            done = mb(n),
                            total = mb(all)
                        ),
                    };
                    (
                        s1,
                        t("resumes where it stopped").into(),
                        vec![Act::Resume, Act::Remove],
                    )
                }
                St::Done => {
                    let open = ds().any(|d| {
                        matches!(
                            album::name(&d.uri).rsplit('.').next(),
                            Some("insv" | "lrv" | "mp4" | "jpg" | "insp")
                        )
                    });
                    let acts = match open {
                        true => vec![Act::Show, Act::Open],
                        false => vec![Act::Show],
                    };
                    let s2 = if all > 0 { mb(all) } else { String::new() };
                    (t("Done").into(), s2, acts)
                }
            };
            if let Some(e) = err.as_ref().filter(|_| st != St::Failed) {
                s2 = match s2.is_empty() {
                    true => e.clone(),
                    false => format!("{s2} · {e}"),
                };
                why = Some(e.clone());
            }
            if matches!(st, St::Running | St::Queued) {
                prev = Some(d0.name())
            }
            // finished before today and unchanged since this start: earlier
            let old = ds().all(|d| self.old.get(&d.dst) == Some(&d.st));
            v.push(Row {
                kind: crate::activity::Kind::Download,
                i: m,
                grp: match st {
                    St::Running => 0,
                    St::Queued => 1,
                    _ if old => 3,
                    _ => 2,
                },
                icon: crate::activity::DOWNLOAD,
                name,
                tip: d0.dst.display().to_string(),
                sub,
                bar,
                s1,
                s2,
                why,
                bad,
                acts,
            });
        }
        v
    }

    /// Does `a` to the item whose queue entry `i` is (Activity's row): its files stopped, resumed or removed,
    /// shown or opened. Returns a downloaded file to open in the Library.
    pub fn act(&mut self, i: usize, a: Act) -> Result<Option<PathBuf>, String> {
        let mut q = self.q.lock().unwrap();
        let Some(k) = q.v.get(i).map(|d| album::key_of(&d.uri)) else {
            return Ok(None);
        };
        let fs: Vec<usize> = (0..q.v.len())
            .filter(|&j| album::key_of(&q.v[j].uri) == k)
            .collect();
        match a {
            Act::Stop | Act::Cancel => fs.iter().for_each(|&j| q.cancel(j)),
            Act::Resume | Act::Retry => fs.iter().for_each(|&j| q.resume(j)),
            // the last first: the indexes before it stay
            Act::Remove => fs.iter().rev().for_each(|&j| q.remove(j)),
            Act::Show => crate::export::reveal(&q.v[i].dst)?,
            Act::Open => return Ok(Some(q.v[i].dst.clone())),
        }
        q.save();
        Ok(None)
    }

    /// Clear finished: the downloads done off the queue (a stopped or failed one stays, to resume).
    pub fn clear(&mut self) {
        let mut q = self.q.lock().unwrap();
        q.clear_done();
        q.save();
    }

    /// The confirmation of a camera change (the Library's too); `drew_ask` set while it shows.
    pub fn dialog(&mut self, ctx: &egui::Context) {
        let Some(a) = &self.ask else { return };
        let mut go = None;
        let r = egui::Modal::new(egui::Id::unique("cam ask")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.heading(t(match a {
                Ask::Delete(..) => "Delete",
                Ask::Fav(..) => "Favorites",
                Ask::Format => "Format SD card",
                Ask::Time => "Sync time",
            }));
            let (ok, ready) = match a {
                Ask::Delete(u, n, not) => {
                    ui.label(trn!(
                        *n,
                        "Delete {n} item ({files} files) from the camera? This cannot be undone.",
                        "Delete {n} items ({files} files) from the camera? This cannot be undone.",
                        n,
                        files = u.len()
                    ));
                    if *not > 0 {
                        ui.colored_label(ui.visuals().warn_fg_color, tr!("{not} of them are not downloaded.", not));
                    }
                    ("Delete", true)
                }
                Ask::Fav(v) => {
                    let (on, n) = (v.first().is_some_and(|f| f.1), v.len());
                    ui.label(match on {
                        true => trn!(n, "Mark {n} item as favorite on the camera?", "Mark {n} items as favorite on the camera?", n),
                        false => trn!(n, "Unmark {n} item as favorite on the camera?", "Unmark {n} items as favorite on the camera?", n),
                    });
                    (if on { "Mark" } else { "Unmark" }, true)
                }
                Ask::Format => {
                    ui.label(t("Format the camera's SD card? Everything on it is erased, including files not downloaded."));
                    ui.label(t("Type FORMAT to confirm."));
                    ui.add(egui::TextEdit::singleline(&mut self.typed).desired_width(120.0));
                    ("Format", self.typed == "FORMAT")
                }
                Ask::Time => {
                    let (now, _, off, tz, _) = clock();
                    let s = crate::library::long(crate::library::stamp(now as i64 + off as i64));
                    ui.label(tr!(
                        "Set the camera clock to this computer's: {s}, {tz} (UTC{off})?",
                        s,
                        tz,
                        off = format_args!("{:+03}:{:02}", off / 3600, off.abs() / 60 % 60)
                    ));
                    ("Set", true)
                }
            };
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(ready, egui::Button::new(t(ok))).clicked() {
                    go = Some(true);
                }
                if ui.button(t("Cancel")).clicked() {
                    go = Some(false);
                }
            });
        });
        if r.should_close() && go.is_none() {
            go = Some(false);
        }
        if let Some(g) = go {
            let a = self.ask.take().unwrap();
            if g {
                let c = match a {
                    Ask::Delete(u, ..) => Cmd::Delete(u),
                    Ask::Fav(v) => Cmd::Fav(v),
                    Ask::Format => Cmd::Format,
                    Ask::Time => Cmd::Time,
                };
                let _ = self.w.tx.send(c);
            }
        }
        // drawn, and not answered in this pass
        self.drew_ask |= self.ask.is_some();
    }
}

/// Copies of the worker's reports for the tests: the window's agents' host asks for its own once it has its kept files.
#[cfg(test)]
impl Cam {
    /// Copies of the worker's reports from now on, its current [`Info`] and last album first (an agents' host beside
    /// this screen).
    pub fn tee(&self) -> Receiver<Up> {
        let (tx, rx) = mpsc::channel();
        let _ = self.w.tx.send(Cmd::Tee(tx));
        rx
    }
}

/// What the window's agents' host on this screen's workers takes (`mcp::window`, with [`Cam::cmds`] and the tap).
impl Cam {
    /// The download queue, read only (what an agents' host's delete checks).
    pub fn queue(&self) -> dl::Ro {
        dl::Ro::new(&self.q)
    }

    /// Auto-connect as the worker reads it (an agents' host too); Auto-connect's switch sets it.
    pub fn auto(&self) -> Arc<AtomicBool> {
        self.auto.clone()
    }
}

/// The design's icons (24 × 24 grid): the camera, back, onward, information.
const CAMERA: &str = "M8 3h8a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z \
                      M12 7.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5z";
const BACK: &str = "M15 6l-6 6 6 6";
const NEXT: &str = "M9 6l6 6-6 6";
const INFO: &str = "M12 21a9 9 0 1 0 0-18a9 9 0 0 0 0 18z M12 11v5 M12 7.5v.5";

/// The camera's tile, `s` square.
fn tile(ui: &mut egui::Ui, s: f32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(s, s), egui::Sense::hover());
    let p = ui.painter();
    p.rect(r, s / 4.0, RAISED, (1.0, LINE), egui::StrokeKind::Inside);
    let i = egui::Rect::from_center_size(r.center(), egui::vec2(s / 2.0, s / 2.0));
    icon(p, i, CAMERA, 1.75, TEXT);
}

/// What leads a header chip: nothing, the battery at its level (low: the danger colour), a bar filled this far.
enum Lead {
    No,
    Battery(u32, bool),
    Bar(f32),
}

/// A chip of the header, 30 tall: its lead and `s` in `c`.
fn chip(ui: &mut egui::Ui, lead: Lead, s: &str, c: egui::Color32, tip: &str) {
    let (s, tip) = (t(s), t(tip));
    let g = (ui.painter()).layout_no_wrap(s.into(), egui::FontId::proportional(12.0), c);
    let lw = match lead {
        Lead::No => 0.0,
        Lead::Battery(..) => 22.0,
        Lead::Bar(_) => 56.0,
    };
    let size = egui::vec2(g.size().x + lw + 20.0, 30.0);
    let (r, res) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter();
    p.rect(r, 8.0, SURFACE, (1.0, DIVIDER), egui::StrokeKind::Inside);
    let (x, y) = (r.left() + 10.0, r.center().y);
    match lead {
        Lead::No => {}
        Lead::Battery(l, lo) => {
            // the design's battery on its 24 grid, 16 points
            let o = egui::pos2(x, y - 8.0);
            let at = |a: f32, b: f32| o + egui::vec2(a, b) * (16.0 / 24.0);
            let body = egui::Rect::from_min_max(at(3.0, 7.0), at(19.0, 17.0));
            p.rect_stroke(body, 1.5, (1.2, SECOND), egui::StrokeKind::Middle);
            p.line_segment([at(21.0, 10.5), at(21.0, 13.5)], (1.2, SECOND));
            let f = l.min(100) as f32 / 100.0;
            let fill = egui::Rect::from_min_max(at(5.0, 9.0), at(5.0 + 12.0 * f, 15.0));
            p.rect_filled(fill, 0.5, if lo { DANGER } else { GREEN });
        }
        Lead::Bar(f) => {
            let rail = egui::Rect::from_min_size(egui::pos2(x, y - 2.0), egui::vec2(48.0, 4.0));
            p.rect_filled(rail, 2.0, LINE);
            let w = 48.0 * f.clamp(0.0, 1.0);
            p.rect_filled(
                egui::Rect::from_min_size(rail.min, egui::vec2(w, 4.0)),
                2.0,
                SECOND,
            );
        }
    }
    p.galley(egui::pos2(x + lw, y - g.size().y / 2.0), g, c);
    if !tip.is_empty() {
        res.on_hover_text(tip);
    }
}

/// A row of the camera's details: `k`, and `v` in `c` wrapped beside it.
fn kv(ui: &mut egui::Ui, k: &str, v: &str, c: egui::Color32) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(104.0, 16.0), egui::Sense::hover());
        let f = egui::FontId::proportional(12.0);
        ui.painter()
            .text(r.left_top(), egui::Align2::LEFT_TOP, t(k), f, QUIET);
        ui.add(egui::Label::new(egui::RichText::new(v).size(12.0).color(c)).wrap());
    });
}

#[cfg(test)]
mod tests;

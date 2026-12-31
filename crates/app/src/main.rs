//! x5desk: desktop app for the Insta360 X5. One eframe window on the shared Vulkan device (`video::Gpu`), in the
//! Darkroom look (`theme.rs`); a rail of places switches screens.
//! `x5desk [file]` opens a file; on macOS so do Finder, the Dock and `open` (`finder.rs`), as a drop on the window
//! would. `x5desk mcp …` is the MCP server instead (crate `mcp`), with no window; its GPU tools run on this app's
//! engine (`export::agent`; `X5DESK_TEST=mcp-noattach` keeps burn off its device). One GPU setup for both (`gpu.rs`),
//! on the adapter `--gpu <index or part of the name>` names anywhere in either's arguments (`video::PICK`), the window
//! else on the one picked in Settings (`settings::pick`: its index, when it is here; `video::PREFER`: Automatic when
//! its device doesn't open); `--gpu list` prints the adapters and exits. Without either, an adapter whose device
//! doesn't open (an MCP host: or that fails its self-test) is passed over for the next (`video::Gpu::first`). The
//! window remembers an adapter whose device it lost beside the settings file (`gpu::Lost`): a start without `--gpu`
//! that would take it comes up on another adapter and asks (`settings::Settings::alert`).
//!
//! Test hooks: `X5DESK_SHOT=<file.png>` (with `X5DESK_SHOT_AFTER=<s>`, default 1) saves a screenshot once that time has
//! passed and the player has nothing pending, then exits. `X5DESK_TEST=<tokens>` (comma separated) sets up the first
//! file opened: `play`, `loop`, `vol=<0..1>` (default 0.1 under the hook), `view=perspective|panini|equirect|planet`
//! (in the Viewer Linear with Dewarp, Wide with Dewarp, the whole sphere, Tiny Planet), `lens=planet|wide|linear|narrow`
//! (the Viewer's lens preset), `dewarp=on|off` (default on), `marks=<s>[/<s>…]` (highlight marks shown instead of the
//! file's, in the player and on the editor's timeline; auto edit reads the file's), `seek=<frame>`, `proxy`,
//! `stats=<s>` (play, print pacing statistics after s seconds, exit), `novsync` (present
//! without waiting for vblank, repaint on a 60 Hz timer: for a compositor that sends no frame callbacks, e.g. with the
//! display off), `full` (no automatic switch to the proxy), `stab=off|free|horizon|direction` (default horizon),
//! `smooth=<s>` (the stabilisation's σ, default 0.5), `camera[=album|downloads|settings|wireless]` (connect:
//! `replay=`'s camera, else with `realcam` the X5 the USB bus shows; `camera` and `camera=album` start on the Library's
//! Album source, `downloads` on Activity showing Downloads, `settings` on the Camera place with the camera's details in
//! its panel, `wireless` with Bluetooth and Wi-Fi there; with `X5DESK_SHOT` the shot waits for the album's thumbnails),
//! `realcam` (a real camera may be reached: without it a hook run follows no USB bus, reads no mount table, connects
//! nothing over USB or Wi-Fi, opens no Bluetooth adapter and no UVC device, and says on stderr what the tokens asked
//! for that it left out; `replay=`, `ble=`, `webcam=<file>` and `mount=` stand in as before), `dl=<camera URI>`
//! (queue a download, repeatable),
//! `live` (start on the Stream place), `end` (show the Stream place's columns scrolled to their ends), `rtmp=<url>`
//! (stream there once the file shows a picture; the key is the URL's last segment), `res=1080|1440|360`, `fps=<n>`,
//! `kbps=<n>`, `obs` (serve the OBS source), `pwcam` (publish the PipeWire camera); these outputs are switched on and
//! live (Go live pressed) unless `notlive` (they wait for Go live), `lstats` (the Stream place's statistics shown),
//! `lfollow=arm|first|lost|wait` (following on the live preview or Webcam Mode: Pick someone once it shows; then the
//! most confident person found followed; `lost`: until they are lost; `wait`: then a subject tracking run on
//! `$X5_SAMPLES/v627.insv` holding the models; the shot waits for the people boxed, 1.5 s followed, lost, waiting),
//! `lbg=clear|blur[/<%>]` (the background behind the followed person on OBS's view source: none, or the picture
//! blurred, that radius in % of the frame's height; `lfollow=first` then waits for a frame sent with it),
//! `grab=<file.png>` (once the player is idle, e.g. a
//! paused frame's RAFT stitch done, and `lfollow`'s state reached: save the live outputs' `view` and `360` pictures
//! as `<file>-view.png`, `<file>-360.png`, the view as OBS's view source gets it, its background and alpha included),
//! `min=<s>` (minimise the window after s seconds: the compositor stops drawing it, the live outputs
//! run on), `max` (maximise the window: a tiling compositor gives it some size of its own otherwise, and may tile it
//! again later; asked again whenever it is not, 3 s in all, and the screenshot is taken while it is maximised, or at
//! the size it got once the asks are spent). Under the hook the Stream place neither reads nor writes the user's live
//! settings, and the live output thread prints its state every 5 s. Capture: `capture` (start on the Camera place
//! with the live preview running), `cmode=<mode>` (once the camera's `/CONF` is read, switch to this mode of it, e.g.
//! `PHOTO_SINGLE`, as a click on its card would; the shot waits for it), `crec` (then press the shutter of its
//! recording or timelapse; the shot waits for the capture), `cmore` (More settings open),
//! `replay=<rec.h264>` (a simulated camera streaming that `x5 live` recording in real time instead of the X5, with
//! the calibration of `$X5_SAMPLES/v635.insv` and `/CONF` from `conf=<file>` or `$X5_CONF`, and an album of a fake
//! card (`replay::album`: recordings, a photo, an AEB shot) whose thumbnails are `$X5_SAMPLES`' clips'; `battery=<%>`:
//! the level it reports; `chold`: it never answers, so the Camera place shows the connection waiting, then failing, and
//! the screenshot waits for neither; `cdrop=<s>[/<off>]`: it stalls s seconds after its session began, each packet to
//! it failing after 5 s as a USB OUT transfer it does not take, leaves the bus off seconds later (default 6) and is back
//! as a disk 3 s after that; `drate=<MB/s>`: its download rate per connection, default 50; `dgap=<s>/<ms>`: every s
//! seconds its file server sends nothing for ms milliseconds), `snaps=<dir>` (a screenshot
//! a second into dir), `dlrows` (the download rows as Activity shows them, every 500 ms on stderr),
//! `webcam[=1920|<file.mjpg>]`
//! (the Webcam Mode instead, 2880 × 1440, 1920 × 1080 or a capture replayed), `cstats=<s>` (print the preview's
//! statistics after s seconds of pictures, exit), `view=`, `lens=`, `dewarp=` / `yaw=<deg>` (its view, as the Viewer's;
//! default Linear with Dewarp), `level=off`, `pace=off` (the viewer shows the newest
//! picture instead of going at the camera's pace; the live outputs keep it), `src=preview|webcam`
//! (the Stream place's source). Export:
//! `export=<preset>[:<look>][:faces][:plates][:noraft][:qp=<n>][:mbps=<n>][:bg=off|color|image|blur][:bgc=<rrggbb>]
//! [:bgr=<%>][:bgi=<file>][:name=<text>]`
//! (repeatable; queue an export of the first file once it shows, from the player's view and stabilisation; presets by
//! key, e.g. `pano57`,
//! `flat1080`; looks by their first word: vivid, warm, cool, film, black, teal; `bg=` the background behind the
//! subject a flat export follows (`box=`), `bgc=` its colour, `bgr=` the blur radius in % of the frame's height, `bgi=`
//! its still, a path without a colon; `name=`, last, its Save as name),
//! `frame=360|flat` (a frame grab of the frame shown, repeatable), `dest=<dir>` (where they go),
//! `aim=<yaw>/<pitch>[/<fov>]` (the first file's view, degrees); Activity shows, each job's end is printed, and the run
//! ends (or takes its screenshot) once the queue is done, or with `xover=<n>` once n jobs are over (done, failed or
//! cancelled). `xsheet[=custom|end|bg]`: the Export sheet over the first file once it shows, or with the editor's
//! tokens over its timeline once it is set up (Custom… open, or scrolled to the sheet's end, or to its Background row
//! with the colour picker open); the screenshot waits for it.
//! Over a file, `xsheet=cancel:<export= tokens>` and `xsheet=export:<export= tokens>` set those in the sheet as the
//! user would, then Cancel or Export, and open the sheet again. `xgrab`: the Viewer's Grab still, as shown, once the
//! screenshot is otherwise ready; the screenshot then waits for the still, its confirmation over the Viewer.
//! Editor: `editor` (start on the Edit place), `project=<file>`
//! (load a project), `clip=<file>` (append a recording, repeatable), `undo=<n>`, `redo=<n>`, `at=<s>` (the playhead),
//! `sel=<clip>`, `etab=clip|reframe|colour|audio|effects|overlays` (the inspector's tab, also by its label, e.g. `color`;
//! `overlays`: the Effects tab showing the overlays), `e360` (preview the 360 frame), `epreset=<preset>` (the
//! export preset the viewer frames for), `esave=<file>` (save the project), `tlexport=<preset>[:noraft][:qp=<n>]` (queue
//! the timeline's export at once; the run ends with the queue), `eplay` (play once the editor is idle, at `vol=`;
//! prints the frames shown when it stops). Settings and help: `settings[=<section>]` (start on the Settings screen,
//! scrolled to that section: `general`, `audio`, `cache`, `camera`, `graphics`, `gpu` (Graphics' GPU to use),
//! `agents`, `add` (AI agents from the agent folder on)), `passed=<adapter name>` (Settings' Graphics shows it passed
//! over, its device not opened, as a fallback at the start would),
//! `help[=<page>]` (the Help screen at `keys`, a place's page: `library`, `viewer`, `edit`, `camera`, `stream`,
//! `activity`, `settings` (the old names `editor` and `lab` open Edit, `capture` Camera, `live` Stream, `export` the
//! Viewer), or `about[:<name>]`: About with the first model or font whose name holds `<name>` open, its licence text
//! shown, scrolled to), `prefs=<file>` (the app's
//! settings read from and saved to that file, as a run without the hook keeps them: the default preset, what the
//! Export sheet and the editor's sound settings remember; still no thumbnail cache), `xset=<export= tokens>` (the
//! Export sheet's settings at start, set to these as the user would: remembered). Other camera links:
//! `camera=wireless` (the Bluetooth and Wi-Fi pane), `mount=<dir>` (a directory with a camera's `DCIM` counts as a
//! mounted X5; repeatable; the real mount table is read too only with `realcam`; starts on the Library's Card source
//! unless `camera=` or `lib=` says otherwise),
//! `import` (import the mounted card's whole album once listed), `ble=sim` (a simulated Bluetooth adapter with one X5
//! that scans, connects, pairs, reads its access point and joins `HomeNet` in station mode at once; starts on the
//! Wireless pane), `ble=sta` (the same X5 on `HomeNet` from an earlier session: scans, connects, pairs and reads its
//! station connection, no join). Under the hook nothing of the user's config or cache is read, written or trimmed
//! (the app's and the camera's settings, the recent list, the download queue: the run's own, the app's in `prefs=`'s
//! file; no thumbnail cache), and `dest=` is the download folder too. AI and Effects:
//! `box=<x0>/<y0>/<x1>/<y1>` (subject tracking in the player: that box, 0..1 of the view at 16:9 as a flat 1080p export
//! frames it, whatever the window, drawn once the frame shows, its subject printed; the view follows the subject when
//! the run is over, and an `export=` waits for it and takes the follow view),
//! `restab=off|free|horizon|direction[/<σ>]` (once that run is over, the player's stabilisation changes to this, as its
//! controls would: the follow view turns into the new frame), `blur`
//! (the player's face blur preview), `plates` (its licence plate blur preview), `autoedit[=<preset>]` (an auto edit
//! of the first file onto the editor's timeline; with a preset key exported once made, the run ending with the
//! queue), `ebox=<x0>/<y0>/<x1>/<y1>` (subject
//! tracking in the editor's viewer at the playhead once it is set up: that box, 0..1 of the export preset's flat frame
//! (`epreset=`; 16:9 for a 360 one, as `box=`) whatever the window, its subject printed), `lab=<effect>` (start on
//! the Edit place's Effects tab with that effect, e.g. `trails`, `freeze`, `framing`, the first file the timeline's
//! clip, selected, unless `clip=` or `project=` set the timeline up), `lrange=<a>/<b>` (its range, s, instead of the
//! clip's span), `lpre` (make its preview), `lexp=<preset>[:faces][:plates]` (export it with that preset, and the face
//! or plate blur, once the clip, and for the subject effects the `box=` run, is there; the run ends with the queue),
//! `lsheet` (then open the Export sheet for it, as its Export… does). GPU: `gpu-open-fail` (the
//! first adapter tried doesn't open, `video::FAIL`: in the window's process and `x5desk mcp`'s and its child's),
//! `gpu-lose[=<s>]` (the window's device destroyed after s seconds, default 3: `Device::destroy`, lost as a real loss
//! is, remembered beside `prefs=`'s file), `lost=keep|always|again` (the lost GPU alert's choice, made once it shows;
//! `again` says what it would start instead of starting it).
//! Window: `zoom=<factor>` (the interface's size, as Ctrl+Minus and Ctrl+Plus set it: a window lower than the rail's
//! full height, e.g. on a host without a monitor, shows the rail's names at 0.75). Library: `lib=folder|exports|recent|
//! album|new|card` (the browser's source at start; `album` and `new` follow no USB bus: with `replay=` the simulated
//! camera's), `pick=<text>` (select the first tile with a file whose name holds this, once it shows; among the picture
//! search's matches once the search has settled), `find=<words>` (the picture search's words, over this computer's
//! files and the album shown), `tag=<name>` (its tag filter, e.g. `city`). Locale: `lang=en-US|en-GB` (the text's
//! locale, picked as in Settings' Language; without it the `prefs=` file's choice, else en-US: under the hook never
//! the system's). Activity: `activity[=downloads|exports|agents]` (start on Activity showing that kind, else all),
//! `agents=<dir>` (the agents' jobs from the MCP host's files in `dir`, as `x5desk mcp --sim` with
//! `X5DESK_TEST=mcp-sim-dir` keeps them, its agent folder `<dir>/agent`, its endpoint `X5DESK_MCP_ENDPOINT`; Settings'
//! AI agents read and write the tiers in `<dir>/mcp`, as `x5desk mcp enable` writes `<config>/x5desk/mcp`; without it
//! a hook run reads no agents' jobs and no tiers file), `acancel` (Cancel on the first agent's job running once the
//! host's reading shows it; the screenshot waits until it ended), `reveal=<file>` (Show in folder on it at the start,
//! as Activity's button does: the program the app starts, e.g. `xdg-open`, as it gets it).
// wgpu's types nest deeper than 128 when checked for Send / Sync (rust-lang/rust#159228)
#![recursion_limit = "256"]

#[macro_use]
mod l10n;
mod activity;
mod ai;
mod bt;
mod camera;
mod capture;
mod clip;
mod editor;
mod export;
mod memlog;
mod feed;
#[cfg(target_os = "macos")]
mod finder;
mod gpu;
mod gyro;
mod help;
mod lab;
mod library;
mod live;
mod movie;
mod photo;
mod player;
mod png;
mod replay;
mod settings;
mod theme;
mod viewer;
mod webcam;

// the camera code without its UI (`cam`): the screens use these as modules of the app's own
use cam::dirs::mine;
pub use cam::dirs::{private, videos, xdg};
use cam::{album, awake, conf, disk, dl};
use eframe::{egui, egui_wgpu};
use l10n::t;
use std::{
    cell::RefCell,
    ffi::OsString,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, RwLockWriteGuard,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default)]
pub struct Test {
    pub play: bool,
    pub looping: bool,
    pub vol: Option<f32>,
    pub look: Option<player::Look>,
    /// the Viewer's lens preset, Dewarp (on unless `dewarp=off`)
    pub lens: Option<player::Lens>,
    pub dewarp: Option<bool>,
    /// highlight marks shown instead of the file's (s): the player's and the editor's timeline
    pub marks: Vec<f64>,
    pub seek: Option<usize>,
    pub proxy: bool,
    pub stats: Option<f64>,
    pub novsync: bool,
    pub full: bool,
    pub stab: Option<gyro::Mode>,
    pub smooth: Option<f64>,
    pub camera: Option<camera::Pane>,
    /// `camera` in any form: follow the USB bus and connect
    pub usb: bool,
    /// `realcam`: a real camera may be reached (without it a hook run reaches none: [`reach`])
    pub realcam: bool,
    pub dl: Vec<String>,
    pub live: bool,
    pub end: bool,
    pub out: live::Hook,
    pub grab: Option<PathBuf>,
    pub min: Option<f64>,
    pub max: bool,
    pub cap: Option<capture::Hook>,
    pub replay: Option<PathBuf>,
    pub conf: Option<PathBuf>,
    pub battery: Option<u32>,
    /// the simulated camera never answers
    pub hold: bool,
    /// the simulated camera stalls this many seconds after its session began, then leaves the bus that many seconds
    /// later (`replay::cdrop`)
    pub drop: Option<(f64, f64)>,
    /// a screenshot a second into this dir; the download rows on stderr every 500 ms ([`Snaps`])
    pub snaps: Option<PathBuf>,
    pub dlrows: bool,
    /// the simulated camera's download rate, bytes/s and connection; how often and how long its file server pauses
    pub drate: Option<u64>,
    pub dgap: Option<(f64, f64)>,
    pub export: Vec<String>,
    pub frame: Vec<bool>,
    /// the player's (or photo's) view: yaw, pitch, field of view (°)
    pub aim: Option<[f32; 3]>,
    pub dest: Option<PathBuf>,
    /// the editor's tokens
    pub ed: editor::Hook,
    /// start on Settings, scrolled to this section (`settings::SECS`); an adapter its Graphics shows passed over
    pub settings: bool,
    pub sec: Option<usize>,
    pub passed: Option<String>,
    pub help: Option<String>,
    /// the app's settings file; the Export sheet's settings at start, as the user would set them
    pub prefs: Option<PathBuf>,
    pub xset: Option<String>,
    /// the Export sheet once the first file shows (or over the editor's timeline): `custom` opens Custom…, `end`
    /// shows its end
    pub xsheet: Option<String>,
    /// the screenshot or the run's end waits for this many jobs over, not for the whole queue
    pub xover: Option<usize>,
    /// the Viewer's Grab still once the screenshot is otherwise ready
    pub xgrab: bool,
    pub mount: Vec<PathBuf>,
    pub import: bool,
    /// the simulated Bluetooth adapter: its camera on HomeNet from an earlier session
    pub ble: Option<bool>,
    /// the player's tracking box, face and plate blur preview, an auto edit (and the preset to export it with)
    pub tbox: Option<[f32; 4]>,
    pub restab: Option<(gyro::Mode, f64)>,
    pub blur: bool,
    pub plates: bool,
    pub autoedit: Option<String>,
    pub lab: lab::Hook,
    pub zoom: Option<f32>,
    /// the Library browser's source, the tile to select, the picture search's words and tag
    pub lib: Option<library::Src>,
    pub pick: Option<String>,
    pub find: Option<String>,
    pub tag: Option<String>,
    /// the text's locale (`l10n::LOCALES`)
    pub lang: Option<usize>,
    /// start on Activity showing this kind (none: all); the MCP host's files (`agents=`); cancel its first job
    /// running (`acancel`)
    pub act: Option<Option<activity::Kind>>,
    pub agents: Option<PathBuf>,
    pub acancel: bool,
    /// Show in folder on this file at the start (`reveal=`)
    pub reveal: Option<PathBuf>,
    /// the window's device destroyed after this many seconds (`gpu-lose`); the lost GPU alert's choice (`lost=`)
    pub lose: Option<f64>,
    pub lost: Option<settings::Choice>,
}

/// `x0/y0/x1/y1`.
fn quad(v: &str) -> Option<[f32; 4]> {
    let a: Vec<f32> = v.split('/').filter_map(|x| x.parse().ok()).collect();
    a.try_into().ok()
}

impl Test {
    /// The Viewer's lens preset, Dewarp, the whole sphere: `lens=` and `dewarp=`, else `view=`'s look; None: neither.
    pub fn eye(&self) -> Option<player::Eye> {
        let e = match (self.lens, self.look) {
            (Some(lens), _) => player::Eye {
                lens,
                ..Default::default()
            },
            (_, Some(l)) => player::Eye::of(l),
            _ if self.dewarp.is_some() => player::Eye::default(),
            _ => return None,
        };
        Some(player::Eye {
            dewarp: self.dewarp.unwrap_or(e.dewarp),
            ..e
        })
    }

    fn parse(s: &str) -> Test {
        let mut t = Test {
            vol: Some(0.1),
            ..Default::default()
        };
        for w in s.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            let (k, v) = w.split_once('=').unwrap_or((w, ""));
            match k {
                "capture" => t.cap.get_or_insert_default().on = true,
                "webcam" => {
                    let c = t.cap.get_or_insert_default();
                    (c.on, c.webcam) = (true, Some(capture::webcam_input(v)))
                }
                "cstats" => t.cap.get_or_insert_default().stats = v.parse().ok(),
                "yaw" => t.cap.get_or_insert_default().yaw = v.parse().ok(),
                "cmode" => t.cap.get_or_insert_default().mode = Some(v.into()),
                "crec" => t.cap.get_or_insert_default().rec = true,
                "cmore" => t.cap.get_or_insert_default().more = true,
                "level" => t.cap.get_or_insert_default().level = Some(v != "off"),
                "pace" => t.cap.get_or_insert_default().pace = Some(v != "off"),
                "replay" => t.replay = Some(v.into()),
                "conf" => t.conf = Some(v.into()),
                "battery" => t.battery = v.parse().ok(),
                "chold" => t.hold = true,
                "cdrop" => {
                    let (a, b) = v.split_once('/').unwrap_or((v, "6"));
                    t.drop = a.parse().ok().zip(b.parse().ok())
                }
                "snaps" => t.snaps = Some(v.into()),
                "dlrows" => t.dlrows = true,
                "drate" => t.drate = v.parse::<f64>().ok().map(|r| (r * 1e6) as u64),
                "dgap" => {
                    let (a, b) = v.split_once('/').unwrap_or((v, ""));
                    t.dgap = a.parse().ok().zip(b.parse::<f64>().ok().map(|b| b / 1e3))
                }
                "src" => {
                    t.out.pick = match v {
                        "preview" => live::Pick::Preview,
                        "webcam" => live::Pick::Webcam,
                        _ => live::Pick::Player,
                    }
                }
                "play" => t.play = true,
                "loop" => t.looping = true,
                "proxy" => t.proxy = true,
                "novsync" => t.novsync = true,
                "full" => t.full = true,
                "vol" => t.vol = v.parse().ok(),
                "seek" => t.seek = v.parse().ok(),
                "stats" => t.stats = v.parse().ok(),
                "view" => t.look = player::Look::parse(v),
                "lens" => t.lens = player::Lens::parse(v),
                "dewarp" => t.dewarp = Some(v != "off"),
                "marks" => {
                    t.marks = v.split('/').filter_map(|x| x.parse().ok()).collect();
                    t.ed.marks = t.marks.clone();
                }
                "stab" => t.stab = gyro::parse(v),
                "smooth" => t.smooth = v.parse().ok(),
                "realcam" => t.realcam = true,
                "camera" => {
                    t.usb = true;
                    match v {
                        "" | "album" => t.lib = Some(library::Src::Album),
                        v => t.camera = camera::Pane::parse(v),
                    }
                }
                "lib" => t.lib = library::Src::parse(v),
                "pick" => t.pick = Some(v.into()),
                "find" => t.find = Some(v.into()),
                "tag" => t.tag = Some(v.into()),
                "dl" => t.dl.push(v.into()),
                "live" => t.live = true,
                "end" => t.end = true,
                "rtmp" => t.out.rtmp = Some(v.into()),
                "res" => t.out.res = ["1080", "1440", "360"].iter().position(|r| *r == v),
                "fps" => t.out.fps = v.parse().ok(),
                "kbps" => t.out.kbps = v.parse().ok(),
                "obs" => t.out.obs = true,
                "pwcam" => t.out.cam = true,
                "notlive" => t.out.wait = true,
                "lstats" => t.out.stats = true,
                "lfollow" => t.out.follow = Some(v.into()),
                "lbg" => {
                    let (b, r) = v.split_once('/').unwrap_or((v, ""));
                    t.out.bg = live::Bg::parse(b).map(|b| (b, r.parse().ok()));
                }
                "grab" => t.grab = Some(v.into()),
                "min" => t.min = v.parse().ok(),
                "max" => t.max = true,
                "export" => t.export.push(v.into()),
                "frame" => t.frame.push(v != "flat"),
                "aim" => {
                    let a: Vec<f32> = v.split('/').filter_map(|x| x.parse().ok()).collect();
                    t.aim =
                        (a.len() >= 2).then(|| [a[0], a[1], a.get(2).copied().unwrap_or(f32::NAN)]);
                }
                "dest" => t.dest = Some(v.into()),
                "editor" => t.ed.on = true,
                "project" => (t.ed.on, t.ed.project) = (true, Some(v.into())),
                "clip" => {
                    t.ed.on = true;
                    t.ed.add.push(v.into())
                }
                "at" => t.ed.at = v.parse().ok(),
                "sel" => t.ed.sel = v.parse().ok(),
                "etab" => t.ed.tab = editor::Tab::parse(v),
                "undo" => t.ed.undo = v.parse().unwrap_or(1),
                "redo" => t.ed.redo = v.parse().unwrap_or(1),
                "esave" => t.ed.save = Some(v.into()),
                "tlexport" => t.ed.export = Some(v.into()),
                "eplay" => t.ed.play = true,
                "e360" => t.ed.pano = true,
                "epreset" => t.ed.preset = Some(v.into()),
                "settings" => {
                    (t.settings, t.sec) = (true, settings::SECS.iter().position(|s| *s == v))
                }
                "passed" => t.passed = Some(v.into()),
                "help" => t.help = Some(v.into()),
                "prefs" => t.prefs = Some(v.into()),
                "xset" => t.xset = Some(v.into()),
                "xsheet" => t.xsheet = Some(v.into()),
                "xover" => t.xover = v.parse().ok(),
                "xgrab" => t.xgrab = true,
                "mount" => t.mount.push(v.into()),
                "import" => t.import = true,
                "ble" => {
                    t.ble = [("sim", false), ("sta", true)]
                        .into_iter()
                        .find(|x| x.0 == v)
                        .map(|x| x.1)
                }
                "box" => t.tbox = quad(v),
                "restab" => {
                    let (m, s) = v.split_once('/').unwrap_or((v, ""));
                    t.restab = gyro::parse(m).map(|m| (m, s.parse().unwrap_or(gyro::SMOOTH)));
                }
                "ebox" => t.ed.tbox = quad(v),
                "blur" => t.blur = true,
                "plates" => t.plates = true,
                "autoedit" => t.autoedit = Some(v.into()),
                "lab" => (t.lab.on, t.lab.fx) = (true, lab::Fx::parse(v)),
                "lrange" => {
                    let a: Vec<f64> = v.split('/').filter_map(|x| x.parse().ok()).collect();
                    t.lab.range = a.try_into().ok()
                }
                "lpre" => t.lab.pre = true,
                "lexp" => t.lab.exp = Some(v.into()),
                "lsheet" => t.lab.sheet = true,
                "lang" => t.lang = l10n::find(v),
                "activity" => t.act = Some(activity::Kind::parse(v)),
                "agents" => t.agents = Some(v.into()),
                "acancel" => t.acancel = true,
                "reveal" => t.reveal = Some(v.into()),
                "gpu-lose" => t.lose = Some(v.parse().unwrap_or(3.0)),
                "lost" => t.lost = settings::Choice::parse(v),
                // main's, before the MCP dispatch
                "zoom" => t.zoom = v.parse().ok(),
                "gpu-open-fail" => {}
                _ => eprintln!("X5DESK_TEST: unknown token {w}"),
            }
        }
        // the preview's lens preset, as the Viewer's
        let eye = t.eye();
        if let Some(h) = &mut t.cap {
            h.eye = eye
        }
        t
    }

    /// Its screens use the camera on USB: `camera`, `capture` (not Webcam Mode), `src=preview`.
    fn bus(&self) -> bool {
        self.usb
            || self.out.pick == live::Pick::Preview
            || (self.cap.as_ref()).is_some_and(|h| h.on && h.webcam.is_none())
    }

    /// What of a real camera the tokens ask for that this run does not reach (`sim`: `replay=`'s camera opened), as
    /// said on stderr: none with `realcam`.
    fn unreal(&self, sim: bool) -> Vec<&'static str> {
        let uvc =
            (self.cap.as_ref()).is_some_and(|h| matches!(h.webcam, Some(webcam::Input::Uvc(..))));
        let wireless = self.camera == Some(camera::Pane::Wireless) && self.ble.is_none();
        [
            (
                self.bus() && !sim,
                "the USB bus is not followed (replay= simulates the X5; realcam follows it)",
            ),
            (
                wireless,
                "no Bluetooth adapter (ble=sim simulates one; realcam opens the real one)",
            ),
            (
                uvc,
                "Webcam Mode opens no UVC device (webcam=<file> replays a capture; realcam opens it)",
            ),
        ]
        .into_iter()
        .filter(|x| x.0 && !self.realcam)
        .map(|x| x.1)
        .collect()
    }
}

/// What of a camera a run reaches: whether it follows the USB bus (connecting the X5 that shows up on it), and whether
/// it reaches the real camera at all (a connect by hand over USB or Wi-Fi, Bluetooth's adapter, Webcam Mode's UVC
/// device). A run without the hook reaches both; a hook run only with `realcam`, and the bus only where its screens use
/// the camera. Its fakes stand in either way: `replay=`, `ble=sim|sta`, `webcam=<file>`, `mount=<dir>`.
fn reach(t: Option<&Test>) -> (bool, bool) {
    let real = t.is_none_or(|t| t.realcam);
    (real && t.is_none_or(Test::bus), real)
}

/// Where a run looks for mounted cards: the mount table and the `mount=` directories where it reaches a real camera
/// ([`reach`]'s `real`), else those directories alone; nowhere when it reaches none and names none.
fn disks(real: bool, mount: Vec<PathBuf>) -> Option<disk::Watch> {
    match (real, mount.is_empty()) {
        (true, _) => Some(disk::Watch::new(mount)),
        (false, false) => Some(disk::Watch::hook(mount)),
        (false, true) => None,
    }
}

/// wgpu-core's `Surface::configure` waits for the queue to go idle and fails (`GpuWaitTimeout`) when another thread
/// submits meanwhile. egui-wgpu then draws the new window size into the old swapchain, and on native Wayland nothing
/// reports that swapchain `Outdated`. So the app retries it: the threads of its own that submit on their own hold
/// this shared around each piece of GPU work (the live outputs per pass, the RTMP encoder per frame, the export's
/// threads and decoders through `::export::locks`, the exports' face pass and photos), and after a failed
/// configure the UI thread holds it and [`BURN`] exclusively from the end of its next frame's UI until egui has
/// configured the surface again and acquired that frame ([`Retry`]). The player's decoders' empty flush submits stay
/// outside: a decoder waiting for a slot would wait for the UI's next submit (the export's renderer releases its
/// decoders' slots without the lock). On macOS each decoded picture is a copy on wgpu's queue: `clip::Video`'s and
/// the live preview's decoders take this around those copies themselves (`Decoder::gated`), not around the decode.
pub static GATE: RwLock<()> = RwLock::new(());
/// Held for a whole job by the threads whose GPU work runs through burn (the RAFT worker): burn submits throughout
/// it. Apart from [`GATE`], because a waiting writer closes GATE to new readers: a retry waits for the job here first
/// (≈ 70 ms; ≈ 9 s for the first, while burn compiles and tunes its kernels), then for GATE, so the outputs wait for
/// the configure only, never for a job.
pub static BURN: Mutex<()> = Mutex::new(());
/// a configure failed that way; the next frame retries it
static RACE: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// the UI thread's hold on [`BURN`] and [`GATE`] during a retry
    static HELD: RefCell<Option<(MutexGuard<'static, ()>, RwLockWriteGuard<'static, ()>)>> =
        const { RefCell::new(None) };
}

/// The device's error policy: a surface configure that ran while another thread submitted is retried (above),
/// anything else is a bug and panics, as wgpu's default handler does. Installed after burn attaches to the device
/// (`stitch::attach`), which installs cubecl's own once and never again. A lost device is remembered first ([`gone`]:
/// `mark`, the marker file and the adapter): through wgpu's device-lost callback, which replaces cubecl's (its burn
/// poison matters to no window, which goes after a loss), and through an error before that callback ran ([`fault`]).
pub fn errors(dev: &wgpu::Device, mark: Option<(PathBuf, wgpu::AdapterInfo)>) {
    let m = Arc::new((mark, AtomicBool::new(false)));
    let n = m.clone();
    dev.set_device_lost_callback(move |r, s| {
        gone(&n, &format!("device-lost callback, {r:?}: {s}"))
    });
    let d = dev.clone();
    dev.on_uncaptured_error(Arc::new(move |e| {
        if !race(&e) {
            fault(&e, &d, &m);
            panic!("wgpu error: {e}");
        }
        RACE.store(true, Relaxed);
        eprintln!("x5desk: surface reconfigure overlapped another thread's submit; retrying it");
    }));
}

/// [`errors`]' marker file and adapter, and whether the loss is remembered already.
type Mark = (Option<(PathBuf, wgpu::AdapterInfo)>, AtomicBool);

/// Before the policy's panic on `e`: a device lost before its callback ran is remembered. wgpu reports a loss to no
/// error handler and calls the callback of a destroyed device (`Device::destroy`, the test hook's `gpu-lose`) only in
/// a poll, so the policy polls once: the callback may run in it, and a device really lost panics in it.
fn fault(e: &wgpu::Error, d: &wgpu::Device, m: &Mark) {
    if m.1.load(Relaxed) {
        return;
    }
    eprintln!("x5desk: wgpu error with no loss reported; polling the device");
    if catch_unwind(AssertUnwindSafe(|| d.poll(wgpu::PollType::Poll))).is_err() {
        gone(m, &format!("wgpu error, then a failed poll: {e}"))
    }
}

/// The device is lost (`why`): said on stderr and, once, written to the marker file (none under a test hook without
/// `prefs=`).
fn gone(m: &Mark, why: &str) {
    if m.1.swap(true, Relaxed) {
        return;
    }
    let Some((f, i)) = &m.0 else {
        return eprintln!("x5desk: the GPU's device was lost ({why})");
    };
    match gpu::Lost::of(i, why).write(f) {
        Ok(()) => eprintln!(
            "x5desk: the GPU's device was lost ({why}); remembered in {}",
            f.display()
        ),
        Err(e) => eprintln!(
            "x5desk: the GPU's device was lost ({why}); {}: {e}",
            f.display()
        ),
    }
}

/// Paints nothing; ends a retry. egui paints it once the surface is configured and the frame acquired, before the
/// present; a frame it does not paint (no surface texture) drops it after that frame.
struct Retry;

impl egui_wgpu::CallbackTrait for Retry {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        _: &mut wgpu::RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
        HELD.take();
    }
}

impl Drop for Retry {
    fn drop(&mut self) {
        HELD.take();
    }
}

fn race(e: &wgpu::Error) -> bool {
    use wgpu::wgc::{error::ContextError, present::ConfigureSurfaceError};
    match e {
        wgpu::Error::Validation { source, .. } => source
            .downcast_ref::<ContextError>()
            .and_then(|c| c.source.downcast_ref::<ConfigureSurfaceError>())
            .is_some_and(|c| matches!(c, ConfigureSurfaceError::GpuWaitTimeout)),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Library,
    Editor,
    Camera,
    Live,
    Activity,
    Settings,
    Help,
}

/// The rail's places: name, icon (the design's, as SVG path data on a 24 × 24 grid), the screens behind it with their
/// names (the first opens first): one each since Activity took the downloads in.
type Place = (&'static str, &'static str, &'static [(Tab, &'static str)]);
const PLACES: [Place; 7] = [
    (
        "Library",
        "M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M14 14h6v6h-6z",
        &[(Tab::Library, "Library")],
    ),
    (
        "Edit",
        "M3 6h18 M3 12h18 M3 18h18 M8 3.5v5 M15 9.5v5 M11 15.5v5",
        &[(Tab::Editor, "Edit")],
    ),
    (
        "Camera",
        "M8 3h8a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z \
         M12 7.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5z",
        &[(Tab::Camera, "Camera")],
    ),
    (
        "Stream",
        "M12 10.5a1.5 1.5 0 1 0 0 3a1.5 1.5 0 1 0 0-3z M8.2 8.2a5.4 5.4 0 0 0 0 7.6 M15.8 8.2a5.4 5.4 0 0 1 0 7.6 \
         M5.4 5.4a9.3 9.3 0 0 0 0 13.2 M18.6 5.4a9.3 9.3 0 0 1 0 13.2",
        &[(Tab::Live, "Stream")],
    ),
    (
        "Activity",
        "M12 4v10 M7.5 9.5L12 14l4.5-4.5 M4 19h16",
        &[(Tab::Activity, "Activity")],
    ),
    (
        "Settings",
        "M4 7h9 M17 7h3 M4 17h3 M11 17h9 M15 5v4 M9 15v4",
        &[(Tab::Settings, "Settings")],
    ),
    (
        "Help",
        "M12 21a9 9 0 1 0 0-18a9 9 0 0 0 0 18z M9.6 9.2a2.5 2.5 0 1 1 3.4 2.3c-.6.3-1 .8-1 1.5v.5 M12 16.8v.2",
        &[(Tab::Help, "Help")],
    ),
];
/// The places at the rail's top; the rest sit at its bottom.
const TOP: usize = 4;
/// The rail's height with its logo and the places' names (the rest of the design's 900: space between the groups).
const FULL: f32 = 54.0 + 7.0 * 60.0 + 56.0;

/// The place showing screen `t`.
fn place(t: Tab) -> usize {
    (PLACES.iter())
        .position(|p| p.2.iter().any(|s| s.0 == t))
        .unwrap_or(0)
}

/// A place on the rail: its icon over its name, or the icon alone with the name as tooltip when the window is too low
/// for names (`full` false); `n`: a count on its corner (0: none).
fn spot(ui: &mut egui::Ui, (name, d, _): Place, on: bool, full: bool, n: usize) -> bool {
    use theme::*;
    let name = t(name);
    let h = if full { 56.0 } else { 40.0 };
    let (r, res) = ui.allocate_exact_size(egui::vec2(60.0, h), egui::Sense::click());
    res.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
    let c = match (on, res.hovered() || res.has_focus()) {
        (true, _) => AMBER,
        (_, true) => TEXT,
        _ => SECOND,
    };
    let p = ui.painter();
    if on {
        p.rect_filled(r, 10.0, AMBER.gamma_multiply(0.14));
    }
    if res.has_focus() {
        p.rect_stroke(r, 10.0, (1.0, QUIET), egui::StrokeKind::Inside);
    }
    let top = r.top() + if full { 8.5 } else { 9.0 };
    let i =
        egui::Rect::from_center_size(egui::pos2(r.center().x, top + 11.0), egui::vec2(22.0, 22.0));
    icon(p, i, d, 1.75, c);
    if full {
        p.text(
            egui::pos2(r.center().x, top + 26.0),
            egui::Align2::CENTER_TOP,
            name,
            medium(11.0),
            c,
        );
    }
    if n > 0 {
        let g = p.layout_no_wrap(n.to_string(), semibold(10.0), INK);
        let b = egui::Rect::from_min_max(
            egui::pos2(
                r.right() - 9.0 - (g.size().x + 8.0).max(16.0),
                r.top() + 5.0,
            ),
            egui::pos2(r.right() - 9.0, r.top() + 21.0),
        );
        p.rect_filled(b, 8.0, AMBER);
        p.galley(b.center() - g.size() / 2.0, g, INK);
    }
    let res = res.on_hover_cursor(egui::CursorIcon::PointingHand);
    match full {
        true => res.clicked(),
        false => res.on_hover_text(name).clicked(),
    }
}

/// The camera on every screen: link and battery, the battery in the danger colour when low (the X5 shut down at 9 %
/// with no word from the app, 2026-10-23). `b`: the capture worker's level first (it polls every 10 s).
fn chip(ui: &mut egui::Ui, i: &camera::Info, b: Option<&link::pb::Battery>) {
    use theme::*;
    let (r, res) = ui.allocate_exact_size(egui::vec2(60.0, 46.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect(r, 10.0, SURFACE, (1.0, DIVIDER), egui::StrokeKind::Inside);
    let (dot, via) = match i.conn {
        camera::Conn::On if i.net => (GREEN, "Wi-Fi"),
        camera::Conn::On => (GREEN, "USB"),
        camera::Conn::Connecting => (QUIET, "connecting"),
        camera::Conn::Off => (OFF, "offline"),
    };
    let b = b.filter(|_| i.conn == camera::Conn::On);
    let low = b.is_some_and(camera::low);
    let g = p.layout_no_wrap("X5".into(), semibold(11.0), TEXT);
    let (gw, gh) = (g.size().x, g.size().y);
    let x = r.center().x - (12.0 + gw) / 2.0;
    p.circle_filled(egui::pos2(x + 3.5, r.top() + 8.0 + gh / 2.0), 3.5, dot);
    p.galley(egui::pos2(x + 12.0, r.top() + 8.0), g, TEXT);
    let s = match b {
        Some(b) => tr!("{via} · {level}%", via = t(via), level = camera::level(b).0),
        None => t(via).into(),
    };
    let at = egui::pos2(r.center().x, r.top() + 11.0 + gh);
    p.text(
        at,
        egui::Align2::CENTER_TOP,
        s,
        egui::FontId::proportional(10.0),
        if low { DANGER } else { SECOND },
    );
    res.on_hover_text(match b {
        Some(b) if low => tr!(
            "{status}\nBattery {level}: charge the X5, it shuts down when the battery is empty",
            status = camera::status(i),
            level = camera::battery(b)
        ),
        Some(b) => tr!(
            "{status}\nBattery {level}",
            status = camera::status(i),
            level = camera::battery(b)
        ),
        None => camera::status(i),
    });
}

struct Shot {
    path: PathBuf,
    after: Duration,
    sent: bool,
    done: Arc<AtomicBool>,
}

struct App {
    tab: Tab,
    /// per place, the screen it showed last
    last: [Tab; 7],
    // dropped first: the outputs stop on the source's last picture instead of repeating it while the sources shut down
    live: live::Live,
    lib: library::Library,
    cam: camera::Cam,
    cap: capture::Capture,
    exp: export::Exp,
    act: activity::Activity,
    ed: editor::Editor,
    lab: lab::Lab,
    set: settings::Settings,
    help: help::Help,
    /// test hook: the exports and the frame grab (360?) to queue once the first file shows
    auto: Option<(Vec<String>, Vec<bool>)>,
    /// test hook: the Export sheet to open (`xsheet=`'s value), the jobs over that make the run ready
    xsheet: Option<String>,
    xover: Option<usize>,
    shot: Option<Shot>,
    /// the test hook ends the run once the player is idle
    exit: bool,
    /// the test hook saves the live outputs' pictures once the player is idle, and minimises the window after `min` s
    grab: Option<PathBuf>,
    min: Option<f64>,
    /// the test hook's `max`: while the window is not maximised, when to ask for it next and how many more times
    max: Option<(Duration, u8)>,
    /// the test hook's simulated camera never answers: the screenshot doesn't wait for its connection
    hold: bool,
    /// the test hook's loss: when, the device
    lose: Option<(Duration, wgpu::Device)>,
    snap: Option<Snaps>,
    t0: Instant,
}

/// Test hooks `snaps=<dir>` (a screenshot a second into `<dir>`, `<ms since the start>.png`, written on a thread of its
/// own) and `dlrows` (every 500 ms the download rows as Activity shows them, on stderr).
struct Snaps {
    dir: Option<PathBuf>,
    rows: bool,
    t0: Instant,
    /// the next screenshot's second, the next rows' half second
    shot: u64,
    told: u64,
}

impl Snaps {
    fn tick(&mut self, ctx: &egui::Context, cam: &camera::Cam) {
        let t = self.t0.elapsed();
        if let Some(d) = self.dir.as_ref().filter(|_| t.as_secs() >= self.shot) {
            self.shot = t.as_secs() + 1;
            let p = d.join(format!("{:06}.png", t.as_millis()));
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    let (w, h) = (img.size[0] as u32, img.size[1] as u32);
                    std::thread::spawn(move || {
                        if let Err(e) = png::write(&p, w, h, &px) {
                            eprintln!("x5desk: {}: {e}", p.display())
                        }
                    });
                }),
            ))
        }
        let half = t.as_millis() as u64 / 500;
        if self.rows && half >= self.told {
            self.told = half + 1;
            for r in cam.rows() {
                eprintln!(
                    "x5desk: dlrows: {:.1} s: {} · {} · {}",
                    t.as_secs_f64(),
                    r.name,
                    r.s1,
                    r.s2
                )
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100))
    }
}

impl App {
    /// `lost`: the GPU lost last time, as this start found it (Settings' Graphics, the alert).
    fn new(
        cc: &eframe::CreationContext,
        g: Arc<video::Gpu>,
        file: Option<PathBuf>,
        test: Option<Test>,
        lost: Option<settings::Gone>,
    ) -> App {
        eprintln!("x5desk: init theme");
        theme::apply(&cc.egui_ctx);
        eprintln!("x5desk: init theme done");
        if let Some(z) = test.as_ref().and_then(|t| t.zoom) {
            cc.egui_ctx.set_zoom_factor(z)
        }
        eprintln!("x5desk: init stitch context");
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        eprintln!("x5desk: init stitch context done");
        let ch = test.as_ref().and_then(|t| t.cap.clone());
        let auto = test
            .as_ref()
            .filter(|t| !t.export.is_empty() || !t.frame.is_empty())
            .map(|t| (t.export.clone(), t.frame.clone()));
        // `lab=`: the Effects tab on the first file, the timeline's clip
        let hook = (test.as_ref())
            .map(|t| {
                let mut h = editor::Hook {
                    vol: t.vol,
                    ..t.ed.clone()
                };
                if let (true, Some(f)) = (t.lab.on, &file)
                    && h.add.is_empty()
                    && h.project.is_none()
                {
                    let tab = Some((editor::Tab::Fx, false));
                    (h.on, h.add, h.sel, h.tab) = (true, vec![f.clone()], Some(0), tab);
                }
                h
            })
            .filter(|h| h.on);
        let exit = auto.is_some()
            || hook.as_ref().is_some_and(|h| h.export.is_some())
            || test.as_ref().is_some_and(|t| {
                t.autoedit.as_ref().is_some_and(|a| !a.is_empty()) || t.lab.exp.is_some()
            })
            || test.as_ref().is_some_and(|t| {
                t.stats.is_some() || ch.as_ref().is_some_and(|h| h.stats.is_some())
            });
        eprintln!("x5desk: init export");
        let phase = Instant::now();
        let mut exp = export::Exp::new(
            &g,
            &cx,
            &cc.egui_ctx,
            test.as_ref().and_then(|t| t.dest.clone()),
            test.is_some(),
        );
        eprintln!("x5desk: init export done in {:.1}s", phase.elapsed().as_secs_f32());
        // a test-hook run leaves the user's settings alone
        let mut prefs = match &test {
            Some(t) => settings::Prefs::hook(t.prefs.clone()),
            None => settings::Prefs::load(settings::file()),
        };
        // Apply the persisted Windows export encoder choice before any export can start.
        #[cfg(target_os = "windows")]
        video::windows::encode::set_preference(&prefs.encoder);
        // `lang=`: picked as in Settings
        prefs.lang = test.as_ref().and_then(|t| t.lang).or(prefs.lang);
        l10n::set(prefs.locale());
        (exp.set, exp.kept, exp.picked) = (prefs.set(), prefs.exp, prefs.dest.clone());
        exp.dflt = prefs.preset().unwrap_or(0);
        // the folder picked last, unless a hook names one or it is gone (an unplugged disk: not made again)
        if let Some(d) = (prefs.dest.as_ref())
            .filter(|d| d.is_dir() && test.as_ref().is_none_or(|t| t.dest.is_none()))
        {
            exp.dest = d.clone()
        }
        if let Some(k) = test.as_ref().and_then(|t| t.xset.as_deref()) {
            match export::parse(exp.set, k) {
                Ok(mut x) => {
                    x.settle();
                    (exp.set, exp.kept) = (x, Some(x))
                }
                Err(e) => eprintln!("x5desk: xset={k}: {e}"),
            }
        }
        let (mut pane, dls) = test
            .as_ref()
            .map_or((None, vec![]), |t| (t.camera, t.dl.clone()));
        // a test-hook run reaches a real camera only with `realcam`, and of another screen leaves the camera alone
        let (usb, real) = reach(test.as_ref());
        let rep = test.as_ref().and_then(|t| t.replay.as_ref()).and_then(|r| {
            let s = std::env::var_os("X5_SAMPLES").map(PathBuf::from)?;
            let c = test
                .as_ref()
                .and_then(|t| t.conf.clone())
                .or_else(|| std::env::var_os("X5_CONF").map(PathBuf::from));
            match replay::Replay::open(r, &s.join("v635.insv"), c.as_deref()) {
                Ok(mut x) => {
                    x.battery = test.as_ref().and_then(|t| t.battery).unwrap_or(x.battery);
                    x.mute = test.as_ref().is_some_and(|t| t.hold);
                    x.rate = test.as_ref().and_then(|t| t.drate).unwrap_or(x.rate);
                    x.card = Some((replay::album(), replay::pics(&s)));
                    Some(Arc::new(x))
                }
                Err(e) => {
                    eprintln!("x5desk: replay: {e}");
                    None
                }
            }
        });
        let sim = rep.clone().map(replay::connect);
        for m in test.iter().flat_map(|t| t.unreal(sim.is_some())) {
            eprintln!("x5desk: {}: {m}", camera::NOREAL)
        }
        let (mount, ble) = test
            .as_ref()
            .map_or((vec![], None), |t| (t.mount.clone(), t.ble));
        let mut first = vec![
            bt::Cmd::Scan(true),
            bt::Cmd::Connect(::ble::Dev("sim/X5 SIM001".into())),
            bt::Cmd::Pair,
        ];
        match ble {
            Some(false) => first.extend([
                bt::Cmd::Ap,
                bt::Cmd::Join("HomeNet".into(), "correct horse".into()),
            ]),
            Some(true) => first.push(bt::Cmd::Sta),
            None => first.clear(),
        }
        let open: bt::Open = match (ble, real) {
            (Some(s), _) => bt::sim(s),
            (None, true) => Box::new(::ble::Ble::open),
            (None, false) => bt::off(),
        };
        pane = pane.or(ble.map(|_| camera::Pane::Wireless));
        // a mounted card shows in the Library unless another screen or source is asked for
        let mut test = test;
        if let Some(t) = test
            .as_mut()
            .filter(|t| !t.mount.is_empty() && t.camera.is_none())
        {
            t.lib = t.lib.or(Some(library::Src::Card))
        }
        eprintln!("x5desk: init camera");
        let phase = Instant::now();
        let mut cam = camera::Cam::new(
            &cc.egui_ctx,
            pane,
            &dls,
            usb,
            sim,
            real,
            &prefs,
            disks(real, mount.clone()),
            (open, first),
            test.is_none(),
        );
        eprintln!("x5desk: init camera done in {:.1}s", phase.elapsed().as_secs_f32());
        if let Some(t) = &test {
            cam.import = t.import;
            if let Some(d) = &t.dest {
                cam.set_dest(d.clone(), false)
            }
            let s = Duration::from_secs_f64;
            if let (Some(r), Some((a, b))) = (&rep, t.dgap) {
                replay::dgap(r.clone(), s(a), s(b))
            }
            if let (Some(r), Some((a, b))) = (rep, t.drop) {
                replay::cdrop(r, s(a), s(b), cam.cmds())
            }
        }
        eprintln!("x5desk: init capture");
        let phase = Instant::now();
        let mut cap = capture::Capture::new(&g, &cx, &cc.egui_ctx, cam.tap.clone(), ch.clone());
        cap.real = real;
        eprintln!("x5desk: init capture done in {:.1}s; init live", phase.elapsed().as_secs_f32());
        let phase = Instant::now();
        let mut live = live::Live::new(&g, &cx, &cc.egui_ctx, test.as_ref().map(|t| t.out.clone()));
        eprintln!("x5desk: init live done in {:.1}s", phase.elapsed().as_secs_f32());
        // the RAFT worker the player and the editor share
        eprintln!("x5desk: init still renderer");
        let phase = Instant::now();
        let still = player::still(&g, &cx);
        eprintln!("x5desk: init still renderer done in {:.1}s", phase.elapsed().as_secs_f32());
        eprintln!("x5desk: init editor");
        let phase = Instant::now();
        let mut ed = editor::Editor::new(&g, &cx, &cc.egui_ctx, still.clone(), hook);
        ed.last = prefs.ed;
        ed.blank();
        ed.autox = (test.as_ref())
            .and_then(|t| t.autoedit.clone())
            .filter(|a| !a.is_empty());
        eprintln!("x5desk: init editor done in {:.1}s; init effects", phase.elapsed().as_secs_f32());
        let phase = Instant::now();
        let lab = lab::Lab::new(
            &g,
            &cx,
            &cc.egui_ctx,
            test.as_ref().map(|t| t.lab.clone()).filter(|h| h.on),
        );
        eprintln!("x5desk: init effects done in {:.1}s", phase.elapsed().as_secs_f32());
        let tab = match &test {
            Some(t) if t.live => Tab::Live,
            Some(t) if t.settings => Tab::Settings,
            Some(t) if t.help.is_some() => Tab::Help,
            // a tracking box is drawn in the player's view: the Library first, the Effects tab once its preview starts
            _ if lab.first() && test.as_ref().is_some_and(|t| t.tbox.is_some()) => Tab::Library,
            _ if ed.first() || lab.first() => Tab::Editor,
            _ if ch.as_ref().is_some_and(|h| h.on) => Tab::Camera,
            _ if pane == Some(camera::Pane::Downloads)
                || test.as_ref().is_some_and(|t| t.act.is_some()) =>
            {
                Tab::Activity
            }
            _ if pane.is_some() => Tab::Camera,
            _ => Tab::Library,
        };
        // the agents' jobs: the MCP host's files and its agent folder (under the hook `agents=`'s only)
        let at = match &test {
            Some(t) => (t.agents.clone()).map(|d| (d.clone(), Some(d.join("agent")))),
            None => mcp::config::file()
                .and_then(|f| Some((f.parent()?.to_path_buf(), mcp::paths::agent()))),
        };
        // the hook's endpoint is `X5DESK_MCP_ENDPOINT` alone
        let ep = match at {
            Some(_) => mcp::endpoint::path(test.is_some()).map_err(|e| e.to_string()),
            None => Ok(None),
        };
        eprintln!("x5desk: init agents");
        let phase = Instant::now();
        let mut agents = activity::Agents::new(&cc.egui_ctx, at.clone(), ep);
        agents.hook = test.as_ref().is_some_and(|t| t.acancel);
        let show = match (test.as_ref().and_then(|t| t.act), pane) {
            (Some(k), _) => k,
            (_, Some(camera::Pane::Downloads)) => Some(activity::Kind::Download),
            _ => None,
        };
        eprintln!("x5desk: init agents done in {:.1}s; init activity", phase.elapsed().as_secs_f32());
        let act = activity::Activity::new(agents, show);
        eprintln!("x5desk: init activity done");
        let thumbs = prefs.thumbs();
        let hold = test.as_ref().is_some_and(|t| t.hold);
        let snap = test
            .as_ref()
            .filter(|t| t.snaps.is_some() || t.dlrows)
            .map(|t| Snaps {
                dir: t.snaps.clone(),
                rows: t.dlrows,
                t0: Instant::now(),
                shot: 0,
                told: 0,
            });
        let lose = (test.as_ref().and_then(|t| t.lose))
            .map(|s| (Duration::from_secs_f64(s), g.device.clone()));
        let (grab, min, max) = test.as_ref().map_or((None, None, None), |t| {
            (t.grab.clone(), t.min, t.max.then_some((Duration::ZERO, 12)))
        });
        live.end = test.as_ref().is_some_and(|t| t.end);
        let (xsheet, xover) = test
            .as_ref()
            .map_or((None, None), |t| (t.xsheet.clone(), t.xover));
        eprintln!("x5desk: init help");
        let help = help::Help::new(&g, test.as_ref().and_then(|t| t.help.as_deref()));
        let (sec, passed) = test
            .as_ref()
            .map_or((None, None), |t| (t.sec, t.passed.clone()));
        eprintln!("x5desk: init settings");
        let mut set = settings::Settings::new(&g, prefs, at, sec, passed);
        set.lost = lost.map(|l| settings::Gone {
            auto: test.as_ref().and_then(|t| t.lost),
            ..l
        });
        eprintln!("x5desk: init library");
        let phase = Instant::now();
        let mut lib = library::Library::new(&g, &cx, &cc.egui_ctx, still, thumbs, test);
        eprintln!("x5desk: init library done in {:.1}s", phase.elapsed().as_secs_f32());
        for p in cam.done() {
            lib.downloaded(&p);
        }
        eprintln!("x5desk: init camera downloads done");
        if let Some(f) = file {
            let phase = Instant::now();
            lib.open(&f);
            eprintln!("x5desk: initial file open queued in {:.3}s", phase.elapsed().as_secs_f32());
        }
        // the launch's files from Finder are queued already: the first frame takes them
        #[cfg(target_os = "macos")]
        finder::wake(&cc.egui_ctx);
        let shot = std::env::var_os("X5DESK_SHOT").map(|p| Shot {
            path: p.into(),
            after: Duration::from_secs_f64(
                std::env::var("X5DESK_SHOT_AFTER")
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1.0),
            ),
            sent: false,
            done: Arc::new(AtomicBool::new(false)),
        });
        App {
            tab,
            last: PLACES.map(|p| p.2[0].0),
            lib,
            cam,
            cap,
            exp,
            act,
            ed,
            lab,
            set,
            help,
            auto,
            xsheet,
            xover,
            live,
            shot,
            exit,
            grab,
            min,
            max,
            hold,
            lose,
            snap,
            t0: Instant::now(),
        }
    }
}

impl eframe::App for App {
    /// The window closed: the runs no screen's drop ends stop, and the exit is bounded from here ([`watch`]).
    fn on_exit(&mut self) {
        self.ed.stop();
        self.lab.stop();
        watch()
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(w) = &mut self.snap {
            w.tick(&ctx, &self.cam)
        }
        // the test hook's loss before this frame draws: invalid, then the callback, as wgpu loses a device it sees
        // lost (`Device::destroy` alone runs it in a later poll, and egui's renderer panics on the next frame first)
        let now = self.t0.elapsed();
        match self.lose.take_if(|l| now >= l.0) {
            Some((_, d)) => {
                eprintln!("x5desk: gpu-lose: Device::destroy, then a poll");
                d.destroy();
                _ = d.poll(wgpu::PollType::wait_indefinitely())
            }
            None if self.lose.is_some() => ctx.request_repaint_after(Duration::from_millis(50)),
            None => {}
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        // what Finder, the Dock or `open` asked to open counts as dropped
        #[cfg(target_os = "macos")]
        let dropped = [dropped, finder::take()].concat();
        if let Some(p) = dropped.first() {
            match self.tab {
                Tab::Editor => {
                    for p in &dropped {
                        self.ed.dropped(p);
                    }
                }
                _ => {
                    self.tab = Tab::Library;
                    self.lib.open(p);
                }
            }
        }
        self.lib.tick([self.cam.dest(), &self.exp.dest]);
        if self.cam.sink.is_none() {
            self.cam.sink = self.lib.sink()
        }
        for p in self.cam.tick() {
            self.lib.downloaded(&p);
        }
        if std::mem::take(&mut self.cam.show) {
            self.tab = Tab::Library;
            self.lib.album();
        }
        self.cap.tick();
        self.exp.tick();
        // the MCP host's live reading only while Activity shows it
        (self.act.agents.look).store(self.tab == Tab::Activity, Relaxed);
        self.act.agents.tick();
        self.ed.tick(self.tab == Tab::Editor);
        // the Effects tab: the selected clip's recording, a finished tracking and auto framing run of it (the
        // editor's, else the Viewer's)
        let spec = self.ed.spec();
        let f = spec.as_ref().and_then(|s| s.0.files.first().cloned());
        let of = |t: Option<Arc<ai::Track>>| {
            t.filter(|t| Some(&t.file) == f.as_ref() && t.st() == ai::St::Done)
        };
        let [et, ef] = self.ed.runs();
        let (trk, frm) = (
            of(et).or(of(self.lib.track())),
            of(ef).or(of(self.lib.framing())),
        );
        self.lab.tick(spec, trk, frm);
        if std::mem::take(&mut self.lab.show) {
            (self.tab, self.ed.tab) = (Tab::Editor, editor::Tab::Fx);
        }
        if let Some(a) = self.lab.ask.take() {
            // the test hook's job queued at once, its run ending with the queue
            let now = self.lab.hooked();
            match lab::send(a, &mut self.exp, &mut self.ed, now) {
                Ok(true) => self.tab = Tab::Editor,
                Ok(false) if now => self.tab = Tab::Activity,
                Ok(false) => {}
                Err(e) => {
                    eprintln!("x5desk lab: {e}");
                    self.lab.err = Some(e);
                }
            }
        }
        if let Some((p, st)) = self.lib.auto.take() {
            self.tab = Tab::Editor;
            self.ed.auto(&p, st);
        }
        if let Some(p) = self.lib.add.take() {
            self.tab = Tab::Editor;
            if let Err(e) = self.ed.add(&p, None) {
                self.ed.err = Some(e);
            }
        }
        // test hook: the sheet over the editor's timeline once it is set up, else over the first file once it shows
        if self.xsheet.is_some() && !self.exp.sheet_open() {
            if self.tab == Tab::Editor {
                if self.ed.idle() && self.ed.ask.is_none() {
                    self.ed.sheet()
                }
            } else if self.lib.idle()
                && let Some(s) = self.lib.spec()
            {
                self.exp.open(s)
            }
        }
        if let Some((j, tok, now)) = self.ed.ask.take() {
            let r = match export::parse(self.exp.set, &tok) {
                Ok(x) if now => (self.exp.timeline(j, x, None)).map(|_| self.tab = Tab::Activity),
                Ok(x) => {
                    self.exp.open_tl(j, x, None);
                    Ok(())
                }
                Err(e) => Err(e),
            };
            if let Err(e) = r {
                eprintln!("x5desk editor: export: {e}");
                self.ed.err = Some(e);
            }
        }
        if self.exp.sheet_open()
            && let Some(v) = self.xsheet.take()
        {
            self.exp.hook(&v)
        }
        // Export… opens the sheet over this screen; Grab still queues the frame shown at once, its confirmation over
        // the Viewer
        if let Some((s, grab)) = self.lib.ask.take() {
            match grab {
                None => self.exp.open(s),
                Some(p) => {
                    self.exp.source(s);
                    self.lib.shot = Some((self.exp.grab(p), None))
                }
            }
        }
        if self.auto.is_some()
            && self.lib.idle()
            && let Some(s) = self.lib.spec()
            && let Some((ex, fr)) = self.auto.take()
        {
            self.exp.source(s);
            for e in ex {
                if let Err(x) = self.exp.auto(&e) {
                    eprintln!("x5desk: export={e}: {x}");
                }
            }
            for p in fr {
                if let Err(e) = self.exp.grab(p) {
                    eprintln!("x5desk: frame: {e}");
                }
            }
            self.tab = Tab::Activity;
        }
        self.live.tick(match self.live.pick {
            live::Pick::Player => self.lib.source(),
            live::Pick::Preview => self.cap.source(capture::Src::Preview),
            live::Pick::Webcam => self.cap.source(capture::Src::Webcam),
        });
        let cur = place(self.tab);
        self.last[cur] = self.tab;
        egui::Panel::left("rail")
            .resizable(false)
            .exact_size(76.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(8, 14)),
            )
            .show(ui, |ui| {
                let full = ui.available_height() >= FULL;
                ui.spacing_mut().item_spacing.y = 4.0;
                let mut go = None;
                ui.vertical_centered(|ui| {
                    if full {
                        let (r, res) =
                            ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                        let p = ui.painter();
                        p.rect(
                            r,
                            11.0,
                            theme::RAISED,
                            (1.0, theme::LINE),
                            egui::StrokeKind::Inside,
                        );
                        p.circle_stroke(
                            r.center(),
                            22.0 / 24.0 * 8.0,
                            (22.0 / 24.0 * 2.0, theme::AMBER),
                        );
                        p.circle_filled(r.center(), 22.0 / 24.0 * 3.0, theme::AMBER);
                        res.on_hover_text("x5desk");
                        ui.add_space(10.0);
                    }
                    for (i, p) in PLACES.into_iter().enumerate().take(TOP) {
                        if spot(ui, p, i == cur, full, 0) {
                            go = Some(i)
                        }
                    }
                });
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    let b = (self.cap.st.o.battery.as_ref()).or(self.cam.info.battery.as_ref());
                    chip(ui, &self.cam.info, b);
                    ui.add_space(6.0);
                    for (i, p) in PLACES.into_iter().enumerate().skip(TOP).rev() {
                        let n = if p.2[0].0 == Tab::Activity {
                            self.act.busy(&self.exp, &self.cam)
                        } else {
                            0
                        };
                        if spot(ui, p, i == cur, full, n) {
                            go = Some(i)
                        }
                    }
                });
                if let Some(i) = go {
                    self.tab = self.last[i]
                }
            });
        // the screen under the sheet takes no keys (the player's Space and arrows, typed into the sheet)
        let keys =
            (self.exp.sheet_open()).then(|| ctx.input_mut(|i| std::mem::take(&mut i.events)));
        egui::CentralPanel::default_margins().show(ui, |ui| {
            match self.tab {
                Tab::Library => match frame.wgpu_render_state() {
                    Some(rs) => self.lib.ui(ui, rs, &mut self.cam),
                    None => {
                        ui.label(t("No wgpu renderer."));
                    }
                },
                Tab::Live => match frame.wgpu_render_state() {
                    Some(rs) => {
                        let player = self.lib.player();
                        let cap = &mut self.cap;
                        self.live.ui(ui, rs, live::Srcs { player, cap });
                        // a source card's place that starts it
                        match self.live.go.take() {
                            Some(live::Pick::Player) => self.tab = Tab::Library,
                            Some(p) => {
                                self.tab = Tab::Camera;
                                self.cap.src = match p {
                                    live::Pick::Webcam => capture::Src::Webcam,
                                    _ => capture::Src::Preview,
                                };
                            }
                            None => {}
                        }
                    }
                    None => {
                        ui.label(t("No wgpu renderer."));
                    }
                },
                Tab::Camera => match frame.wgpu_render_state() {
                    Some(rs) => self.cam.ui(ui, rs, &mut self.cap),
                    None => {
                        ui.label(t("No wgpu renderer."));
                    }
                },
                Tab::Editor => match frame.wgpu_render_state() {
                    Some(rs) => {
                        let media = self.lib.videos();
                        self.ed.ui(ui, rs, &media, &mut self.lab, self.exp.set);
                    }
                    None => {
                        ui.label(t("No wgpu renderer."));
                    }
                },
                Tab::Activity => {
                    if let Some(p) = self.act.ui(ui, &mut self.exp, &mut self.cam) {
                        self.tab = Tab::Library;
                        self.lib.open(&p);
                    }
                }
                Tab::Settings => {
                    let n = ui.ctx().cumulative_pass_nr();
                    self.set.ui(ui, n, &mut self.cam, &mut self.exp)
                }
                Tab::Help => self.help.ui(ui),
            }
        });
        if let Some(e) = keys {
            ctx.input_mut(|i| i.events = e);
        }
        self.exp.sheet(&ctx);
        if self.set.alert(&ctx) {
            AGAIN.store(true, Relaxed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close)
        }
        // what the user last set in the Export sheet (its folder too) once it closed, and in the editor's sound
        // settings, once a slider's drag is over
        let p = &mut self.set.p;
        if (p.exp, p.ed, &p.dest) != (self.exp.kept, self.ed.last, &self.exp.picked)
            && !ctx.input(|i| i.pointer.any_down())
            && !self.exp.sheet_open()
        {
            (p.exp, p.ed, p.dest) = (self.exp.kept, self.ed.last, self.exp.picked.clone());
            p.save();
        }
        // test hooks
        let maxed = ctx.input(|i| i.viewport().maximized) == Some(true);
        let ready = self.t0.elapsed() >= self.shot.as_ref().map_or(Duration::ZERO, |s| s.after)
            && self.lib.idle()
            && (!matches!(self.tab, Tab::Camera | Tab::Activity | Tab::Library)
                || self.cam.idle()
                || self.hold)
            && self.cap.idle()
            && self.live.idle()
            && (self.tab != Tab::Editor || self.ed.idle())
            && self.ed.ask.is_none()
            && self.auto.is_none()
            && self.lab.idle()
            && self.lib.auto.is_none()
            && self.xsheet.is_none()
            && self.exp.over(self.xover)
            && self.act.agents.idle()
            && self.max.is_none_or(|_| maxed)
            // last: presses `xgrab`'s Grab still, the shot then waiting for its confirmation
            && !self.lib.xgrab();
        // an X11 window manager ignores a maximise for a window it has not mapped, and eframe maps it after its first
        // frame (winit sends `with_maximized` before), and a tiling one tiles it again for a window opened later: asked
        // every 250 ms while it is not, 12 times in all (3 s; one without EWMH, or bare Xvfb, never maximises), and the
        // screenshot is taken in a frame it is maximised, or at the size it got once the asks are spent
        if let Some((t, n)) = self.max
            && !maxed
        {
            let now = self.t0.elapsed();
            self.max = match n {
                _ if now < t => self.max,
                0 => {
                    let s = ctx.input(|i| i.content_rect().size() * i.pixels_per_point);
                    eprintln!(
                        "x5desk: not maximised in 3 s; going on at {:.0} × {:.0}",
                        s.x, s.y
                    );
                    None
                }
                _ => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                    Some((now + Duration::from_millis(250), n - 1))
                }
            };
            if self.max.is_some() {
                ctx.request_repaint_after(Duration::from_millis(50))
            }
        }
        if self.lib.idle() && self.live.idle() && self.grab.is_some() {
            self.live.grab = self.grab.take();
        }
        if let Some(s) = self.min {
            match self.t0.elapsed().as_secs_f64() >= s {
                true => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    self.min = None;
                }
                false => ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
        // a player that never settles still ends the run (exports take their time)
        let late = self.t0.elapsed() > Duration::from_secs(120)
            && self.auto.is_none()
            && self.ed.ask.is_none()
            && self.exp.over(self.xover);
        match &mut self.shot {
            Some(s) if s.done.load(Relaxed) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Some(s) if !s.sent && (ready || late) => {
                let (p, d) = (s.path.clone(), s.done.clone());
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                    egui::ScreenshotCallback::new(move |img| {
                        let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                        let (w, h) = (img.size[0] as u32, img.size[1] as u32);
                        match png::write(&p, w, h, &px) {
                            Ok(()) => eprintln!("x5desk: screenshot {w} × {h} → {}", p.display()),
                            Err(e) => eprintln!("x5desk: {}: {e}", p.display()),
                        }
                        d.store(true, Relaxed);
                    }),
                ));
                s.sent = true;
                ctx.request_repaint();
            }
            None if self.exit && (ready || late) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close)
            }
            _ => {}
        }
        if self.shot.is_some() || self.exit {
            ctx.request_repaint_after(Duration::from_millis(20));
        }
        // last, holding no lock the workers take (they finish what they submit, then wait for the retry), and in the
        // pass egui paints: a discarded pass drops its shapes before the paint
        if !ctx.will_discard()
            && RACE.swap(false, Relaxed)
            && let Some(mut c) = frame.wgpu_surface_config()
        {
            // egui configures again when the config changes: Some(2) and None (wgpu's default, 2) are the same
            c.desired_maximum_frame_latency = match c.desired_maximum_frame_latency {
                Some(_) => None,
                None => Some(2),
            };
            frame.set_wgpu_surface_config(c);
            let b = BURN.lock().unwrap_or_else(PoisonError::into_inner);
            let w = GATE.write().unwrap_or_else(PoisonError::into_inner);
            HELD.set(Some((b, w)));
            let r = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1.0, 1.0));
            ui.painter()
                .add(egui_wgpu::Callback::new_paint_callback(r, Retry));
        }
    }
}

/// The window's icon (`icon/`), which on macOS is the Dock's: eframe would put egui's logo there without one. A bundle
/// keeps its own (Assets.car, as Finder shows it): eframe leaves the Dock alone given the empty default.
fn icon() -> egui::IconData {
    #[cfg(target_os = "macos")]
    if objc2_foundation::NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some()
    {
        return egui::IconData::default();
    }
    eframe::icon_data::from_png_bytes(include_bytes!("../icon/x5desk.png")).expect("x5desk.png")
}

/// The lost GPU alert's "Try the lost one again": x5desk starts again once the window closed ([`again`]).
static AGAIN: AtomicBool = AtomicBool::new(false);

/// The arguments x5desk starts again with: this start's (no `--gpu`: the alert shows only without it), so the file
/// opened at the start opens again, less an old macOS's process serial number. Without the marker the start takes
/// the GPU it would have taken, the lost one: Automatic's or the Settings pick, Automatic after it when its device
/// doesn't open (`--gpu` would end the start instead).
fn again(a: &[OsString]) -> Vec<OsString> {
    (a.iter())
        .filter(|x| !x.as_encoded_bytes().starts_with(b"-psn_"))
        .cloned()
        .collect()
}

/// Takes `--gpu <which>` (or `--gpu=<which>`, as the MCP's flags) out of `a`: the last one's value.
fn gpu_flag(a: &mut Vec<OsString>) -> Result<Option<String>, String> {
    let (mut w, mut i) = (None, 0);
    while i < a.len() {
        let Some(r) = mcp::cli::value(a, i, "--gpu") else {
            i += 1;
            continue;
        };
        let (v, n) = r?;
        w = Some(v.into_string().map_err(|_| "--gpu: not text")?);
        a.drain(i..i + n);
    }
    match w {
        Some(v) if v.is_empty() => Err("--gpu needs a value".into()),
        w => Ok(w),
    }
}

mod x6_status;

fn main() -> eframe::Result {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--x6-status") {
        std::process::exit(x6_status::run(&args[1..]));
    }
    // the window's and the MCP server's: every `video::Gpu` of the process, the MCP's `gpu-check` child's too
    let flag = match gpu_flag(&mut args) {
        Ok(Some(w)) if w == "list" => {
            println!("{}", video::gpus());
            std::process::exit(0)
        }
        Ok(w) => w,
        Err(e) => {
            eprintln!("x5desk: {e}");
            std::process::exit(2)
        }
    };
    // the test hook's failed device of the first adapter: the window's, the MCP server's, its `gpu-check` child's
    if std::env::var("X5DESK_TEST").is_ok_and(|t| t.split(',').any(|w| w.trim() == "gpu-open-fail"))
    {
        video::FAIL.store(true, Relaxed)
    }
    // `x5desk mcp …`: the MCP server, before anything here runs or prints (its stdout is the protocol's)
    if args.first().is_some_and(|a| a == "mcp") {
        if let Some(w) = flag {
            _ = video::PICK.set(w)
        }
        let r: Arc<dyn mcp::render::Render> = export::agent::Agent::headless();
        let b = mcp::render::Backend { render: Some(r) };
        let code = mcp::main(args.split_off(1), b);
        // a lane still in the driver: no atexit, no driver teardown (the stdout writer is done by now)
        if export::agent::busy() {
            eprintln!("x5desk mcp: ending with a GPU thread in the driver: without its teardown");
            // SAFETY: _exit(2) only ends the process; stderr is unbuffered, the log written line by line
            unsafe { libc::_exit(code) }
        }
        std::process::exit(code)
    }
    // before AppKit starts: the launch's files come as it does
    #[cfg(target_os = "macos")]
    finder::watch();
    let file = args.first().map(PathBuf::from);
    // an old macOS launching the bundle passes its process serial number
    #[cfg(target_os = "macos")]
    let file = file.filter(|f| !f.as_os_str().as_encoded_bytes().starts_with(b"-psn_"));
    let test = std::env::var("X5DESK_TEST").ok().map(|s| Test::parse(&s));
    if let Some(p) = test.as_ref().and_then(|t| t.reveal.as_deref())
        && let Err(e) = export::reveal(p)
    {
        eprintln!("x5desk: {e}")
    }
    // the window's GPU: `--gpu`'s, else the one picked in Settings (the test hook's in `prefs=`'s file). An MCP host's
    // is `--gpu`'s alone: the pick lists the adapters, which loads the drivers, and a host loads none before its
    // child's self-test
    if let Some(w) = &flag {
        _ = settings::FLAG.set(w.clone())
    }
    let f = match &test {
        Some(t) => t.prefs.clone(),
        None => settings::file(),
    };
    // a GPU lost last time (`gpu::Lost`, beside the settings file): without --gpu, asked about before the start takes
    // it, the adapters listed only then
    let mark = f.as_deref().map(gpu::Lost::file);
    let lost = (mark.as_deref().filter(|_| flag.is_none())).and_then(|m| {
        let l = gpu::Lost::read(m)?;
        let pick = settings::picked(f.as_deref());
        let ask = gpu::ask(&l, pick.as_deref(), &video::infos());
        let s = match ask {
            gpu::Ask::Other { here: true } => "on another GPU until the alert's choice",
            gpu::Ask::Other { here: false } => "it is not here now; the alert says so",
            gpu::Ask::Only => "the only GPU, on it again; Settings says so this time",
            gpu::Ask::No => "not the GPU this start takes",
        };
        eprintln!("x5desk: the {} was lost last time ({}): {s}", l.name, l.why);
        // nothing to decide: the next start says nothing of this loss
        if ask == gpu::Ask::Only
            && let Err(e) = std::fs::remove_file(m)
        {
            eprintln!("x5desk: {}: {e}", m.display())
        }
        Some(settings::Gone::new(l, ask, m.into()))
    });
    let avoid = (lost.as_ref())
        .filter(|l| matches!(l.ask, gpu::Ask::Other { .. }))
        .map(|l| l.l.clone());
    if let Some((w, prefer)) = settings::pick(flag, f.as_deref(), video::names) {
        video::PREFER.store(prefer, Relaxed);
        _ = video::PICK.set(w)
    }
    // burn's device measurements and autotune results; the test hook's runs share a dir of their own (warm too)
    let cc = match test {
        Some(_) => mine(
            std::env::var_os("XDG_RUNTIME_DIR")
                .map_or_else(std::env::temp_dir, PathBuf::from)
                .join("x5desk-cubecl"),
        ),
        None => xdg("XDG_CACHE_HOME", ".cache").map(|d| d.join("x5desk/cubecl")),
    };
    // cubecl's handler panics on the surface race: burn attaches first, so ours replaces it for good (RAFT and the
    // trackers reuse the attachment)
    let p = gpu::Policy::Panic(mark);
    let take = |i: &wgpu::AdapterInfo| avoid.as_ref().is_none_or(|l| !l.is(i));
    let (g, a) = gpu::open(cc.as_deref(), p, true, take).unwrap_or_else(|e| {
        eprintln!("x5desk: {e}");
        std::process::exit(1)
    });
    let name = g.adapter.get_info().name;
    match (&g.passed_over, video::PICK.get()) {
        _ if avoid.is_some() => eprintln!("x5desk: on {name}, not on the GPU lost last time"),
        (Some(w), Some(_)) => eprintln!(
            "x5desk: the GPU picked in Settings did not open: on {name} instead (Automatic); passed over {w}"
        ),
        (Some(w), _) => eprintln!("x5desk: on {name}; passed over {w}"),
        (_, Some(w)) => eprintln!("x5desk: on {name}, the GPU picked ({w})"),
        _ => {}
    }
    if let Err(e) = a {
        eprintln!("x5desk: {e}");
    }
    let setup = egui_wgpu::WgpuSetupExisting {
        instance: g.instance.clone(),
        adapter: g.adapter.clone(),
        device: g.device.clone(),
        queue: g.queue.clone(),
    };
    let opts = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: egui_wgpu::WgpuConfiguration {
            wgpu_setup: egui_wgpu::WgpuSetup::Existing(setup),
            surface: egui_wgpu::SurfaceConfig {
                present_mode: match test.as_ref().is_some_and(|t| t.novsync) {
                    true => wgpu::PresentMode::AutoNoVsync,
                    false => wgpu::PresentMode::AutoVsync,
                },
                desired_maximum_frame_latency: Some(2),
            },
            ..Default::default()
        },
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1600.0, 900.0])
            .with_title("x5desk")
            .with_app_id("x5desk")
            .with_icon(icon())
            .with_drag_and_drop(true),
        // video pixels as decoded
        dithering: false,
        ..Default::default()
    };
    _ = RUN.set((args, test.is_some()));
    // a panic on the window's thread (its policy on an uncaptured error, egui's renderer on a lost device) unwinds out
    // of run_native, the screens dropped on the way: the exit waits as after a close, then the panic goes on
    eprintln!("x5desk: GPU ready; starting native window");
    let r = catch_unwind(AssertUnwindSafe(|| {
        eframe::run_native(
            "x5desk",
            opts,
            Box::new(move |cc| {
                let started = Instant::now();
                eprintln!("x5desk: native window created; building interface");
                let app = App::new(cc, g, file, test, lost);
                eprintln!("x5desk: interface initialized in {:.1}s", started.elapsed().as_secs_f32());
                Ok(Box::new(app))
            }),
        )
    }));
    eprintln!("x5desk: native window loop returned");
    // the threads that own GPU state drop it before main returns (the device itself goes with the process: burn's
    // attachment holds it)
    watch();
    gpu::settle();
    if ENDED.swap(true, Relaxed) {
        // the watch ends the process
        loop {
            std::thread::park()
        }
    }
    let r = r.unwrap_or_else(|p| std::panic::resume_unwind(p));
    restart();
    r
}

/// How long the exit waits, from the window's close, for the threads that own GPU state to drop it ([`watch`]).
const ENDING: Duration = Duration::from_secs(5);
/// The exit is past its wait, or the watch ends the process: whichever comes first.
static ENDED: AtomicBool = AtomicBool::new(false);
/// This start's arguments and whether it is a test-hook run, for [`restart`].
static RUN: OnceLock<(Vec<OsString>, bool)> = OnceLock::new();

/// Bounds the exit, from the first call on: the window's close (`App::on_exit`), else `run_native`'s return. A
/// thread stuck in the driver (a lost or hung device) would hold the exit's wait (`gpu::settle`), and the joins in the
/// screens' drops, up for good: [`ENDING`] later the process ends with `_exit` instead, which runs no exit handlers,
/// so nothing unloads the driver under that thread (the kernel ends it with the rest), after starting again if the
/// alert asked for it ([`restart`]: `exec` runs none either).
fn watch() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let r = std::thread::Builder::new()
            .name("exit watch".into())
            .spawn(|| {
                std::thread::sleep(ENDING);
                if ENDED.swap(true, Relaxed) {
                    return;
                }
                let l = gpu::live();
                eprintln!(
                    "x5desk: {} s after the window closed its teardown still runs ({}): ending at once, without \
                     the exit handlers",
                    ENDING.as_secs(),
                    match l.is_empty() {
                        true => "the window's thread, or burn's queue".into(),
                        false => l.join(", "),
                    }
                );
                restart();
                // SAFETY: _exit(2) only ends the process; stderr is unbuffered, stdout flushes each line
                unsafe { libc::_exit(1) }
            });
        if let Err(e) = r {
            eprintln!("x5desk: the exit's watch: {e}")
        }
    });
}

/// Starts x5desk again if the lost GPU alert asked for it ([`AGAIN`]): `exec` replaces this process (the test hook's
/// run says what it would start instead).
fn restart() {
    let Some((args, hook)) = RUN.get().filter(|_| AGAIN.load(Relaxed)) else {
        return;
    };
    let mut c =
        std::process::Command::new(std::env::current_exe().unwrap_or_else(|_| "x5desk".into()));
    c.args(again(args));
    match hook {
        true => eprintln!("x5desk: lost=again: would start {c:?}"),
        #[cfg(unix)]
        false => eprintln!(
            "x5desk: starting again: {}",
            std::os::unix::process::CommandExt::exec(&mut c)
        ),
        #[cfg(not(unix))]
        false => eprintln!("x5desk: starting again: {:?}", c.spawn().map(drop)),
    }
}

#[cfg(test)]
mod tests {
    use wgpu::wgc::{error::ContextError, present::ConfigureSurfaceError};

    #[test]
    fn capture_tokens() {
        let t = super::Test::parse(
            "replay=/r/live.h264,capture,view=equirect,yaw=90,cstats=30,src=preview",
        );
        let h = t.cap.unwrap();
        assert_eq!(
            t.replay.as_deref(),
            Some(std::path::Path::new("/r/live.h264"))
        );
        let sphere = super::player::Eye::of(super::player::Look::Equirect);
        assert_eq!(
            (h.on, h.eye, h.yaw, h.stats),
            (true, Some(sphere), Some(90.0), Some(30.0))
        );
        assert_eq!(t.out.pick, super::live::Pick::Preview);
    }

    #[test]
    fn test_tokens() {
        let t = super::Test::parse("seek=300,stab=direction,smooth=1.5");
        assert_eq!(
            (t.seek, t.stab, t.smooth),
            (Some(300), Some(Some(stab::Lock::Direction)), Some(1.5))
        );
        assert_eq!(super::Test::parse("stab=off").stab, Some(None));
        assert_eq!(super::Test::parse("play").stab, None);
        let ble = |v| super::Test::parse(v).ble;
        assert_eq!(
            (ble("ble=sim"), ble("ble=sta"), ble("ble=x")),
            (Some(false), Some(true), None)
        );
        // the album is the Library's: `camera` and `camera=album` start there, on the bus; `lib=` follows none
        use super::{camera::Pane, library::Src};
        let cam = |v| {
            let t = super::Test::parse(v);
            (t.usb, t.lib, t.camera)
        };
        assert_eq!(cam("camera"), (true, Some(Src::Album), None));
        assert_eq!(cam("camera=album"), (true, Some(Src::Album), None));
        assert_eq!(cam("camera=downloads"), (true, None, Some(Pane::Downloads)));
        // the downloads are Activity's, in its one list; every place is one screen
        use super::{PLACES, Tab, place};
        assert!(PLACES.iter().all(|p| p.2.len() == 1));
        assert_eq!(PLACES[place(Tab::Activity)].0, "Activity");
        let act = |v| {
            let t = super::Test::parse(v);
            (t.act, t.agents, t.acancel)
        };
        use super::activity::Kind;
        assert_eq!(act("activity"), (Some(None), None, false));
        assert_eq!(
            act("activity=agents,agents=/a,acancel"),
            (Some(Some(Kind::Agent)), Some("/a".into()), true)
        );
        assert_eq!(act("activity=downloads").0, Some(Some(Kind::Download)));
        assert_eq!(cam("lib=new"), (false, Some(Src::New), None));
        let t = super::Test::parse("pick=VID_1,find=a dog,tag=city");
        assert_eq!(
            (t.pick, t.find, t.tag),
            (
                Some("VID_1".into()),
                Some("a dog".into()),
                Some("city".into())
            )
        );
    }

    /// A hook run reaches a real camera only with `realcam`: without it no path does (the USB bus, a connect over USB
    /// or Wi-Fi, Bluetooth's adapter, Webcam Mode's UVC device), and what the tokens asked for is said; with it they
    /// are as before, the bus followed where the screens use the camera. The fakes stand in either way. A run without
    /// the hook reaches all of it.
    #[test]
    fn real_camera() {
        use super::{Test, reach};
        let bus = "the USB bus is not followed (replay= simulates the X5; realcam follows it)";
        let bt = "no Bluetooth adapter (ble=sim simulates one; realcam opens the real one)";
        let uvc =
            "Webcam Mode opens no UVC device (webcam=<file> replays a capture; realcam opens it)";
        for (s, usb, said) in [
            ("camera", true, vec![bus]),
            ("camera=album", true, vec![bus]),
            (
                "camera=downloads,dl=/DCIM/Camera01/VID_1_00_627.insv",
                true,
                vec![bus],
            ),
            ("camera=settings", true, vec![bus]),
            ("camera=wireless", true, vec![bus, bt]),
            ("camera=wireless,ble=sim", true, vec![bus]),
            ("ble=sta", false, vec![]),
            ("capture,cmode=PHOTO_SINGLE,crec", true, vec![bus]),
            ("live,src=preview,obs", true, vec![bus]),
            ("webcam", false, vec![uvc]),
            ("webcam=1920,src=webcam", false, vec![uvc]),
            ("webcam=/r/x5.mjpg", false, vec![]),
            ("lib=album", false, vec![]),
            ("lib=new,find=a dog", false, vec![]),
            ("mount=/m,import", false, vec![]),
            ("dl=/DCIM/Camera01/VID_1_00_627.insv", false, vec![]),
            ("play,export=flat1080", false, vec![]),
        ] {
            let t = Test::parse(s);
            assert_eq!(
                (reach(Some(&t)), t.unreal(false)),
                ((false, false), said),
                "{s}"
            );
            let t = Test::parse(&format!("{s},realcam"));
            let r = (reach(Some(&t)), t.unreal(false));
            assert_eq!(r, ((usb, true), vec![]), "{s},realcam");
        }
        // `replay=`'s camera stands in for the bus, when it opened
        let t = Test::parse("replay=/r/live.h264,camera=wireless");
        assert_eq!(
            (reach(Some(&t)), t.unreal(true)),
            ((false, false), vec![bt])
        );
        assert_eq!(t.unreal(false), [bus, bt]);
        assert_eq!(reach(None), (true, true));
    }

    /// Where a run looks for mounted cards: outside the hook and with `realcam` the mount table too (the X5 in U-disk
    /// mode, a card in a reader, as without the hook), else the `mount=` directories alone, or nowhere.
    #[test]
    fn mount_table() {
        use super::{Test, disks, reach};
        let table = cam::disk::Watch::new(vec![]).info;
        let w = |s: Option<&str>| {
            let t = s.map(Test::parse);
            let m = t.as_ref().map_or(vec![], |t| t.mount.clone());
            disks(reach(t.as_ref()).1, m).map(|w| (w.info == table, w.fake))
        };
        let m = vec![std::path::PathBuf::from("/m")];
        assert_eq!(w(None), Some((true, vec![])));
        assert_eq!(w(Some("realcam")), Some((true, vec![])));
        assert_eq!(
            w(Some("lib=card,realcam,mount=/m")),
            Some((true, m.clone()))
        );
        assert_eq!(w(Some("mount=/m,import")), Some((false, m)));
        assert_eq!(w(Some("replay=/r/live.h264,camera")), None);
        assert_eq!(w(Some("lib=card")), None);
    }

    /// "Try the lost one again" starts x5desk with this start's arguments, the file opened at the start among them,
    /// less an old macOS's process serial number: no `--gpu` (the alert shows only without it).
    #[test]
    fn restart_args() {
        let a = |s: &[&str]| s.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        assert_eq!(
            super::again(&a(&["/v/VID_1_00_627.insv"])),
            a(&["/v/VID_1_00_627.insv"])
        );
        assert_eq!(
            super::again(&a(&["-psn_0_1234567", "/v/a b.insv"])),
            a(&["/v/a b.insv"])
        );
        assert_eq!(super::again(&[]), a(&[]));
        let t = super::Test::parse("gpu-lose=2.5,lost=always");
        assert_eq!(
            (t.lose, t.lost),
            (Some(2.5), Some(super::settings::Choice::Always))
        );
        assert_eq!(super::Test::parse("gpu-lose").lose, Some(3.0));
    }

    /// The window's policy on a device: an error on a healthy one is a bug, no loss remembered; the device-lost
    /// callback remembers a loss (`Device::destroy`'s runs in a poll), and so does an error that comes first (the
    /// policy polls, the callback runs in it), once. On the GPU the app runs on.
    #[test]
    fn lost_device() {
        use std::sync::{Arc, atomic::AtomicBool};
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, std::path::PathBuf::from)
            .join(format!("x5desk-lostdev-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let err = || wgpu::Error::Validation {
            source: Box::new(std::fmt::Error),
            description: "a test's".into(),
        };
        // the policy: a bug's error panics, nothing written; the callback writes the marker
        let (f, g) = (d.join("gpu-lost"), video::Gpu::new().unwrap());
        let i = g.adapter.get_info();
        super::errors(&g.device, Some((f.clone(), i.clone())));
        let bug = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            g.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 3,
                usage: wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: true,
            })
        }));
        assert!(bug.is_err() && !f.exists(), "a bug's error");
        g.device.destroy();
        g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let l = super::gpu::Lost::read(&f).unwrap();
        assert!(
            l.is(&i) && l.why.starts_with("device-lost callback, Destroyed"),
            "{l:?}"
        );
        // an error before the callback ran: the policy's poll runs it
        let (f, g) = (d.join("first"), video::Gpu::new().unwrap());
        let m = Arc::new((
            Some((f.clone(), g.adapter.get_info())),
            AtomicBool::new(false),
        ));
        let n = m.clone();
        g.device
            .set_device_lost_callback(move |r, s| super::gone(&n, &format!("{r:?}: {s}")));
        super::fault(&err(), &g.device, &m);
        assert!(!f.exists(), "a healthy device's error");
        g.device.destroy();
        super::fault(&err(), &g.device, &m);
        assert_eq!(
            super::gpu::Lost::read(&f).map(|l| l.why),
            Some("Destroyed: ".into())
        );
        std::fs::remove_file(&f).unwrap();
        super::gone(&m, "again");
        assert!(!f.exists(), "once");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// `--gpu` taken out of the arguments wherever it is, as `--gpu v` or `--gpu=v` (the last one counts), the rest left
    /// as it was; one without a value is an error.
    #[test]
    fn gpu_flag() {
        let f = |s: &str| {
            let mut a: Vec<_> = s.split_whitespace().map(std::ffi::OsString::from).collect();
            let w = super::gpu_flag(&mut a)?;
            let rest: Vec<_> = a.iter().map(|x| x.to_str().unwrap()).collect();
            Ok::<_, String>((w, rest.join(" ")))
        };
        let ok = |w: Option<&str>, r: &str| Ok((w.map(String::from), r.to_string()));
        assert_eq!(f("--gpu radeon a.insv"), ok(Some("radeon"), "a.insv"));
        assert_eq!(f("a.insv --gpu=1"), ok(Some("1"), "a.insv"));
        assert_eq!(
            f("mcp --sim --gpu=4090 --tiers read"),
            ok(Some("4090"), "mcp --sim --tiers read")
        );
        assert_eq!(
            f("mcp gpu-check --gpu 0 --gpu list"),
            ok(Some("list"), "mcp gpu-check")
        );
        assert_eq!(f("mcp"), ok(None, "mcp"));
        for bad in ["--gpu", "a.insv --gpu", "--gpu="] {
            assert!(f(bad).is_err(), "{bad}");
        }
    }

    /// The places switch from the keyboard as the side panel's tabs did: Tab moves the focus from place to place, Enter
    /// or Space picks the focused one.
    #[test]
    fn rail_keys() {
        let ctx = eframe::egui::Context::default();
        let frame = |k: Option<eframe::egui::Key>| {
            let events = k.map_or(vec![], |key| {
                vec![eframe::egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }]
            });
            let raw = eframe::egui::RawInput {
                events,
                ..Default::default()
            };
            let mut got = [false; 3];
            let mut out = ctx.run_ui(raw, |ui| {
                for (i, g) in got.iter_mut().enumerate() {
                    *g = super::spot(ui, super::PLACES[i], i == 0, true, 0)
                }
            });
            // no renderer takes the font atlas
            out.textures_delta.clear();
            got
        };
        use eframe::egui::Key::{Enter, Space, Tab};
        assert_eq!(frame(None), [false; 3]);
        frame(Some(Tab));
        frame(Some(Tab));
        assert_eq!(frame(Some(Enter)), [false, true, false]);
        frame(Some(Tab));
        assert_eq!(frame(Some(Space)), [false, false, true]);
    }

    /// The error wgpu 30 reports for `Surface::configure` when another thread submitted during its idle wait, and
    /// another one of the same call.
    #[test]
    fn surface_race() {
        let e = |c: ConfigureSurfaceError| wgpu::Error::Validation {
            source: Box::new(ContextError {
                fn_ident: "Surface::configure",
                source: Box::new(c),
                label: String::new(),
            }),
            description: String::new(),
        };
        assert!(super::race(&e(ConfigureSurfaceError::GpuWaitTimeout)));
        assert!(!super::race(&e(ConfigureSurfaceError::ZeroArea)));
    }
}

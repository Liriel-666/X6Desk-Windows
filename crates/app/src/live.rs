//! Live screen (milestone 4): a live source's picture and audio out as RTMP, as sources of our OBS plugin and as the
//! PipeWire camera. The source is pluggable ([`Source`], picked with [`Pick`]): the player (its reframed view or the
//! 360 equirect), the camera's live preview (`feed`), its Webcam Mode (`webcam`).
//!
//! The outputs run on a thread of their own ([`Outs::step`]) on one frame clock at the output rate: at each tick the
//! source takes the picture due ([`Source::tick`]) and draws it into each output's target at that output's size
//! (`Rgba8Unorm`), timestamped with the tick's scheduled mono time. The thread owns the outputs; it shares
//! with the UI only the settings and a copy of their state, and the source, which it locks just to draw (targets
//! made ready before, the rest after). So neither waits for the other's work: a window the compositor throttles
//! (hidden, minimised, display off) stalls no output, and an output waiting for the GPU or PipeWire stalls no UI.
//! The one exception is a surface configure the UI retries (`crate::GATE`): it waits for a pass, the next pass for it.
//! - RTMP: target → NV12 (`stitch::Yuv`) → copy into the encoder's input (acquire / release) → the encoder thread
//!   (H.264 CBR, 100 ms rate control buffer) → `live::rtmp`; a tick without a picture (a seek) repeats the last one;
//!   an IDR when a session goes live after lost video. Audio: the source's AAC decoded on two channels
//!   (`media::audio::Aac::stereo`), laid on the same clock as it is heard (silence where none comes: paused, seeking,
//!   no audio track, one the decoder refuses) and encoded again (`media::aacenc`).
//! - OBS: `live::obs::Server` with sources `360` and `view`, each rendered only while a client watches it, into a
//!   `live::dmabuf::Ring` in the modifiers its clients import; audio decoded to f32 on two channels. On macOS the
//!   server is a Mach service and the ring `live::iosurf`'s BGRA IOSurfaces, on Windows a named pipe and
//!   `live::d3d11`'s shared BGRA textures (both `surf` here): the source draws into an RGBA scratch per size, which a
//!   pass converts into the slot; the frame goes out once its GPU work is done (`surf::Done`, which wakes the thread).
//!   There the OBS card also installs the plugin X5Desk carries into OBS ([`plugin`]).
//! - Syphon (macOS): `live::syphon` servers `360` and `view` (OBS's Syphon Client source, other Syphon apps), off by
//!   default; each published while live and a Syphon client is connected, from the same scratch as the plugin's (one
//!   draw per size for both), on wgpu's queue after the draws; kept across Stop while the card is on (Stop clears
//!   their pictures), retired once it is switched off or at the end; those without a client made again 7 s after the
//!   start and 7 s after that (`REMAKE`: OBS on the servers of an X5Desk that died); no audio (the OBS source carries
//!   the sound).
//! - PipeWire: `live::pw::Cam` at the clock's rate in the mode the consumer picked (flat 1920 × 1080 or the
//!   3840 × 1920 equirect), NV12 / BGRx through a conversion pass.

use crate::{
    capture::{Capture, pills, pills_w},
    export::BGR,
    feed::Samples,
    l10n::t,
    player::{Eye, Lens, Player},
    theme::*,
    viewer,
};
use eframe::{egui, egui_wgpu::RenderState};
#[cfg(windows)]
use live::d3d11 as surf;
#[cfg(target_os = "linux")]
use live::dmabuf::Ring;
use live::{
    dmabuf::Fmt,
    flv,
    obs::{self, Format, Frame, Server},
    pw,
    rtmp::{self, Rtmp, State},
};
#[cfg(target_os = "macos")]
use live::{iosurf as surf, syphon};
use media::{
    aacenc,
    audio::Aac,
    mp4::{Codec, Mp4},
};
#[cfg(not(target_os = "linux"))]
use std::collections::VecDeque;
#[cfg(target_os = "linux")]
use std::os::fd::AsFd;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::{
    fmt::Write as _,
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use video::{Encoder, Gpu, Input, Packet, Rate};

mod follow;
#[cfg(not(target_os = "linux"))]
mod plugin;

/// What the outputs show.
pub trait Source {
    /// For the UI: what is playing.
    fn name(&self) -> &str;
    /// Takes the picture due at `at`, the tick's scheduled mono ns. The output thread calls it before each
    /// frame: the UI may not run.
    fn tick(&mut self, at: u64);
    /// Has a picture to draw.
    fn ready(&self) -> bool;
    /// Draws the picture shown now into `t` (`Rgba8Unorm`, `size`) and submits: the reframed view (`pano` false)
    /// or the 360 equirect.
    fn draw(&mut self, t: &wgpu::TextureView, size: [u32; 2], pano: bool);
    /// The AudioSpecificConfig of its AAC audio.
    fn asc(&mut self) -> Option<&[u8]>;
    /// The AAC packets heard since the last call, each with the mono ns it started playing at. None: the stream
    /// restarts (a jump, [`Tap`]), and this packet is the one before the next heard, not heard itself: the decoder
    /// restarts on it for the overlap the next one needs (empty: nothing before it to decode, at a track's start or
    /// where a stream starts anew, `webcam::put`).
    fn audio(&mut self, f: &mut dyn FnMut(Option<u64>, &[u8]));
    /// The outputs are short of GPU time this tick (a frame for the plugin, or on Linux the PipeWire
    /// camera, still waits for its GPU work a tick on, or RTMP's encoder is full while a frame waits for its GPU copy,
    /// [`copy_bound`]): optional GPU work backs off (the player's RAFT seams). Not when OBS holds the slots or the
    /// video encoder the frames: the GPU is not what they wait for.
    fn strained(&mut self) {}
    /// A live 360° source's own view (what the flat outputs show), the number of the picture it holds (each new one a
    /// new number, 0 before the first) and the picture's size: following a person draws that picture as an equirect
    /// and turns the view ([`follow`]). None where nothing follows: the player (the Viewer's tracking turns its view),
    /// a flat or failed picture.
    fn aim(&mut self) -> Option<(&mut stitch::View, u64, [u32; 2])> {
        None
    }
    /// Where a live 360° source keeps the sample of the subject its follower follows (while the view follows them), for
    /// the background behind them ([`Source::subject`]); None where nothing follows.
    fn followed(&mut self) -> Option<&mut Option<track::Sample>> {
        None
    }
    /// The followed subject's box (frame pixels: left, top, right, bottom) in the flat view as drawn at `size` now:
    /// None on a picture without one (off the view); None outright while the view follows nobody. A live source's is
    /// its follower's smoothed box; missing or lost, the tracker's last one, where they were.
    fn subject(&mut self, size: [u32; 2]) -> Option<Option<[f32; 4]>> {
        let s = (*self.followed()?)?;
        let v = *self.aim()?.0;
        Some(crate::export::rect(&v, size, s.dir, s.size))
    }
}

/// A source shared with the output thread.
pub type Src = Arc<Mutex<dyn Source + Send>>;

/// The live clock in ns, CLOCK_MONOTONIC on Linux and CLOCK_UPTIME_RAW on macOS (`cam`'s; the capture worker's camera
/// clock offset goes by it too).
pub use cam::mono;

/// A file's AAC track handed out packet by packet as the audio clock passes them.
pub struct Tap {
    m: Mp4,
    t: usize,
    pub asc: Vec<u8>,
    next: usize,
    last: f64,
    /// mono ns − clock, smoothed: the clock moves in steps of the device's buffers. NaN after a jump
    /// until the clock moves past `c0`, where it jumped to.
    off: f64,
    c0: f64,
    /// the next packet handed follows a jump (or one that failed to read): the one before goes first, unheard
    prime: bool,
    buf: Vec<u8>,
}

impl Tap {
    pub fn open(p: &Path) -> Option<Tap> {
        let m = Mp4::open(p).ok()?;
        let t = m
            .tracks
            .iter()
            .position(|t| matches!(t.codec, Codec::Aac { .. }))?;
        let Codec::Aac { asc, .. } = &m.tracks[t].codec else {
            return None;
        };
        Some(Tap {
            asc: asc.clone(),
            m,
            t,
            next: 0,
            last: f64::NAN,
            off: f64::NAN,
            c0: 0.0,
            prime: false,
            buf: vec![],
        })
    }

    /// Hands `f` every packet that started playing since the last call, by `clock` (seconds of the track heard, as
    /// `media::audio::Clock`) read at `now` (mono ns), with the time it started. A jump (seek, loop, a
    /// stall over 0.5 s) restarts at the clock once it moves again: a seek holds it until its frame shows, for less
    /// time than the smoothing would take to follow. The first packet after it (or after one that failed to read)
    /// comes after the one before it, unheard (time None, [`Source::audio`]), as `media::audio`'s player restarts.
    pub fn take(&mut self, clock: f64, now: u64, f: &mut dyn FnMut(Option<u64>, &[u8])) {
        let Tap {
            m,
            t,
            next,
            last,
            off,
            c0,
            prime,
            buf,
            ..
        } = self;
        let tr = &m.tracks[*t];
        let ts = tr.timescale as f64;
        let o = now as f64 - clock * 1e9;
        if !(clock >= *last && clock < *last + 0.5) {
            *next = tr.samples.partition_point(|s| (s.dts as f64) < clock * ts);
            (*off, *c0, *prime) = (f64::NAN, clock, true);
        }
        *last = clock;
        match o - *off {
            _ if off.is_nan() && clock <= *c0 => return,
            d if d.is_nan() => *off = o,
            // a pause moves it by its length, jitter by a device buffer or so
            d if d.abs() > 50e6 => *off = o,
            d => *off += d / 16.0,
        }
        while let Some(s) = tr.samples.get(*next)
            && s.dts as f64 <= clock * ts
        {
            if std::mem::take(prime) {
                // the decoder needs the previous MDCT half: none at the start, nor of one that fails to read
                match next.checked_sub(1).map(|i| m.read(&tr.samples[i], buf)) {
                    Some(Ok(())) => f(None, buf),
                    _ => f(None, &[]),
                }
            }
            *next += 1;
            match m.read(s, buf) {
                Ok(()) => f(Some((*off + s.dts as f64 / ts * 1e9).max(0.0) as u64), buf),
                Err(_) => *prime = true,
            }
        }
    }
}

/// RTMP sizes: name, width, height, 360.
const RES: [(&str, u32, u32, bool); 3] = [
    ("1920 × 1080", 1920, 1080, false),
    ("2560 × 1440", 2560, 1440, false),
    ("3840 × 1920 (360°)", 3840, 1920, true),
];
const FPS: [u32; 3] = [25, 30, 60];
/// OBS sources (and the Syphon servers, macOS): id, name, size, 360. Never translated: OBS finds a source again by
/// its name (a Syphon one, listed as `[X5Desk] <name>`, by app and name).
const OBS: [(u32, &str, u32, u32, bool); 2] =
    [(1, "360", 3840, 1920, true), (2, "view", 1920, 1080, false)];
const CAM: &str = "X5 Camera (X5Desk)";
/// The PipeWire camera runs here: Linux only (elsewhere `live`'s stub refuses it); its card then says why.
const LINUX: bool = cfg!(target_os = "linux");
const ONLY: &str = "Linux only (PipeWire)";
/// OBS runs here with our plugin; elsewhere its card says why.
const OBS_HERE: bool = cfg!(any(target_os = "linux", target_os = "macos", windows));
const OBS_ONLY: &str = "Linux, macOS and Windows only";
/// The OBS output's name, and the Syphon output's (macOS).
const OBS_NAME: &str = "OBS source";
const SY_NAME: &str = "Syphon";
/// The pixels OBS gets: RGBA DMA-BUFs (Linux), BGRA IOSurfaces (macOS: what OBS imports on both its renderers) or
/// D3D11 textures (Windows).
const OBS_FMT: Fmt = if cfg!(target_os = "linux") {
    Fmt::Rgba
} else {
    Fmt::Bgra
};
/// OBS's state while live, by the sources watched (none, 360, view, both).
const WATCH: [&str; 4] = [
    "waiting for OBS to show it",
    "OBS shows the 360° picture",
    "OBS shows the view",
    "OBS shows the 360° picture and the view",
];
/// Syphon's (macOS), the same way: a Syphon client is connected to them (Syphon can't tell an OBS source shown from
/// one hidden).
#[cfg(target_os = "macos")]
const SYW: [&str; 4] = [
    "waiting for a Syphon client",
    "a client takes the 360° picture",
    "a client takes the view",
    "clients take the 360° picture and the view",
];
/// Syphon (macOS): this long (ns) after its servers start, then after that mark, each without a client is made again
/// (a new UUID), and at the first every Syphon server is asked to announce itself. An OBS source still on a server of
/// an X5Desk that died takes an announce only once its directory retired that one, at the end of a ping round begun
/// after the death (6 s), and only of a server it didn't know. The framework's load asks for a round, which one
/// already running swallows; the first mark's request begins the next, which the second mark follows even when the
/// first came late (a busy start).
#[cfg(target_os = "macos")]
const REMAKE: [u64; 2] = [7_000_000_000, 7_000_000_000];
#[cfg(target_os = "linux")]
const RING: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC);
/// The output thread's pass while no output runs: OBS clients come and go.
const IDLE: Duration = Duration::from_millis(20);
/// The Live screen counts as shown this long after it was drawn: the output thread renders its preview.
const SEEN: Duration = Duration::from_millis(200);
/// RTMP audio: AAC-LC stereo, kbit/s. Silence fills the timeline once the source's audio is `LATE` ns behind the
/// clock (paused, seeking, none), up to `SLACK` ns behind it: audio heard later still fits in after that.
const AKBPS: u32 = 128;
const LATE: u64 = 200_000_000;
const SLACK: u64 = 100_000_000;
/// RTMP audio: a jump of the source's audio beyond this (ns) is a gap filled with silence, or an overlap cut off;
/// less is the clock's jitter (a device buffer) or drift.
const JUMP: u64 = 40_000_000;

/// Settings, `<config>/x5desk/live` (`k=v` lines, owner-only: it holds the stream key).
#[derive(Clone, Debug, PartialEq)]
struct Set {
    url: String,
    key: String,
    res: usize,
    fps: u32,
    kbps: u32,
    /// the outputs switched on: Go live starts these (Syphon: macOS)
    rtmp: bool,
    obs: bool,
    cam: bool,
    sy: bool,
    /// the background behind the followed person on OBS's view source, the blur's radius (the Gaussian's σ, % of the
    /// frame's height, as the exports')
    bg: Bg,
    bgr: f32,
}

/// What OBS's view source shows behind the followed person: the picture as it is, nothing (alpha 0), the picture
/// blurred. A colour or a still OBS puts behind the transparent picture itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bg {
    Off,
    Clear,
    Blur,
}

impl Bg {
    const ALL: [Bg; 3] = [Bg::Off, Bg::Clear, Bg::Blur];
    const NAMES: [&str; 3] = ["off", "clear", "blur"];

    pub fn parse(s: &str) -> Option<Bg> {
        Self::NAMES
            .iter()
            .position(|n| *n == s)
            .map(|i| Self::ALL[i])
    }
}

impl Default for Set {
    fn default() -> Set {
        Set {
            url: String::new(),
            key: String::new(),
            res: 0,
            fps: 30,
            kbps: 6000,
            rtmp: false,
            obs: OBS_HERE,
            cam: false,
            sy: false,
            bg: Bg::Off,
            bgr: 1.5,
        }
    }
}

impl Set {
    fn file() -> Option<PathBuf> {
        crate::xdg("XDG_CONFIG_HOME", ".config").map(|d| d.join("x5desk").join("live"))
    }

    /// A file from before RTMP's switch has it on when it holds a URL.
    fn parse(t: &str) -> Set {
        let (mut s, mut rtmp) = (Set::default(), None);
        for (k, v) in t.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "url" => s.url = v.into(),
                "key" => s.key = v.into(),
                "res" => s.res = v.parse().unwrap_or(0).min(RES.len() - 1),
                "fps" => s.fps = v.parse().ok().filter(|f| FPS.contains(f)).unwrap_or(30),
                "kbps" => s.kbps = v.parse().unwrap_or(s.kbps).clamp(500, 50000),
                "rtmp" => rtmp = Some(v == "1"),
                "obs" => s.obs = v == "1",
                "cam" => s.cam = v == "1",
                "syphon" => s.sy = v == "1",
                "bg" => s.bg = Bg::parse(v).unwrap_or(Bg::Off),
                "bgr" => s.bgr = v.parse().map_or(s.bgr, |r: f32| r.clamp(BGR[0], BGR[1])),
                _ => {}
            }
        }
        s.rtmp = rtmp.unwrap_or(!s.url.trim().is_empty());
        s
    }

    /// Syphon's switch only on macOS: the file elsewhere stays as it was.
    fn text(&self) -> String {
        let l = |s: &str| s.replace(['\n', '\r'], "");
        let mut t = format!(
            "url={}\nkey={}\nres={}\nfps={}\nkbps={}\nrtmp={}\nobs={}\ncam={}\nbg={}\nbgr={}\n",
            l(&self.url),
            l(&self.key),
            self.res,
            self.fps,
            self.kbps,
            self.rtmp as u8,
            self.obs as u8,
            self.cam as u8,
            Bg::NAMES[self.bg as usize],
            self.bgr
        );
        if cfg!(target_os = "macos") {
            t += &format!("syphon={}\n", self.sy as u8);
        }
        t
    }

    /// Writes `f` owner-only on Unix; on Windows the file inherits the profile directory's ACL.
    #[cfg(unix)]
    fn save(&self, f: &Path) -> std::io::Result<()> {
        if let Some(d) = f.parent() {
            crate::private(d)?
        }
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        o.mode(0o600);
        let mut o = o.open(f)?;
        #[cfg(unix)]
        o.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        o.write_all(self.text().as_bytes())
    }

    /// The Windows profile's ACL protects the configuration directory and its files.
    #[cfg(not(unix))]
    fn save(&self, f: &Path) -> std::io::Result<()> {
        if let Some(d) = f.parent() {
            crate::private(d)?
        }
        let mut o = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(f)?;
        o.write_all(self.text().as_bytes())
    }
}

/// Where the stream key is in `url` when it is there: with the key field empty, the last path segment after the app,
/// trailing '/' ignored (`rtmp://host/app/key/`, `Rtmp::start`'s rule).
fn kat(url: &str) -> Option<Range<usize>> {
    let u = url.trim_end_matches('/');
    let p = u.find("://").map_or(0, |i| i + 3);
    let app = p + u[p..].find('/')? + 1;
    let k = u.rfind('/')? + 1;
    (k > app).then_some(k..u.len())
}

/// The URL and stream key the settings stream to: a key in the URL (key field empty) goes as the key, never inside the
/// URL.
fn dest<'a>(url: &'a str, key: &'a str) -> (&'a str, &'a str) {
    let (url, key) = (url.trim(), key.trim());
    match kat(url).filter(|_| key.is_empty()) {
        Some(k) => (&url[..k.start - 1], &url[k]),
        None => (url, key),
    }
}

/// The URL field's text with a key in it masked as the key field masks it (same character count: the cursor's places
/// stay); the key found as [`dest`] finds it.
fn mask(t: &str) -> String {
    match kat(t.trim_end()) {
        Some(k) => {
            t[..k.start].to_owned() + &"•".repeat(t[k.clone()].chars().count()) + &t[k.end..]
        }
        None => t.into(),
    }
}

/// Which source the outputs show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pick {
    #[default]
    Player,
    Preview,
    Webcam,
}

/// What the test hook asks for (`X5DESK_TEST`): stream to `rtmp`, serve OBS, serve Syphon (macOS), publish the camera
/// (these switched on and live unless `wait`: then they wait for Go live), the source, the statistics shown.
#[derive(Clone, Debug, Default)]
pub struct Hook {
    pub pick: Pick,
    pub rtmp: Option<String>,
    pub res: Option<usize>,
    pub fps: Option<u32>,
    pub kbps: Option<u32>,
    /// serve the OBS source (our plugin)
    pub obs: bool,
    pub cam: bool,
    /// serve Syphon (macOS)
    pub sy: bool,
    pub wait: bool,
    pub stats: bool,
    /// the OBS socket (Linux) or Mach service name (macOS) instead of `live::obs::path`; on macOS a hook run without
    /// it serves `io.github.anlumo.x5desk.test.hook.<pid>`, never the user's name ([`obs_sock`])
    pub sock: Option<PathBuf>,
    /// following on a live source: Pick someone once it shows (`arm`), then the most confident person found followed
    /// (`first`), until lost (`lost`), until another AI job holds the models (`wait`)
    pub follow: Option<String>,
    /// the background behind the followed person on OBS's view source, the blur's radius
    pub bg: Option<(Bg, Option<f32>)>,
    /// macOS: what the Syphon servers' names and their lock end in (tests: runs side by side)
    pub syname: Option<String>,
    /// Stop, Go live again, then the OBS and Syphon cards switched off, these many seconds after the start (`lcycle`;
    /// never: ∞)
    pub cycle: Option<[f64; 3]>,
}

fn tex(g: &Gpu, w: u32, h: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    g.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("live"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn view(t: &wgpu::Texture, aspect: wgpu::TextureAspect) -> wgpu::TextureView {
    t.create_view(&wgpu::TextureViewDescriptor {
        aspect,
        usage: Some(wgpu::TextureUsages::RENDER_ATTACHMENT),
        ..Default::default()
    })
}

/// The Format of OBS source `w` × `h` exported with `modifier` (macOS: 0), at `fps`, with the audio of `asc`: two
/// channels where the decoder takes it (`Outs::audio` sends `Aac::stereo`, a mono source's too), else as the ASC says
/// (no audio is sent).
fn format(modifier: u64, w: u32, h: u32, fps: u32, asc: Option<&[u8]>) -> Format {
    let (rate, ch) = asc
        .map(media::mp4::asc_info)
        .and_then(Result::ok)
        .unwrap_or((0, 0));
    let ch = match asc.map(Aac::new) {
        Some(Ok(_)) => 2,
        _ => ch,
    };
    Format {
        modifier,
        w,
        h,
        fourcc: OBS_FMT.drm(),
        fps: [fps, 1],
        color: obs::BT709,
        rate,
        ch: ch as u32,
    }
}

/// An RTMP stream: the picture, its NV12 conversion, the encoder's input and thread, the audio encoder, the
/// publisher.
struct Tx {
    rtmp: Arc<Rtmp>,
    input: Arc<Input>,
    tx: Option<mpsc::Sender<u32>>,
    th: Option<thread::JoinHandle<()>>,
    w: u32,
    h: u32,
    pano: bool,
    /// the picture (`Rgba8Unorm`, the stream's size) the converter reads
    pv: wgpu::TextureView,
    yuv: stitch::Yuv,
    /// frames handed to the encoder, encoded; frames left out (encoder behind); ticks that repeated the last frame
    f: u64,
    done: Arc<AtomicU64>,
    skip: u64,
    rep: u64,
    /// mono ns of ms 0 and of audio sample 0
    t0: u64,
    /// the audio: encoder (stereo at `rate`), samples fed, the last timestamp (ms), stereo scratch; whether the
    /// timeline ends in the source's audio (else silence, or nothing yet)
    enc: aacenc::Enc,
    rate: u32,
    fed: u64,
    aud: u32,
    buf: Vec<f32>,
    cont: bool,
    state: State,
    /// bitrate: bytes at the last reading and when, kbit/s
    meter: (u64, Instant, f64),
    err: Arc<Mutex<Option<String>>>,
    st: rtmp::Stats,
}

impl Drop for Tx {
    fn drop(&mut self) {
        // the encoder thread finishes what it has, then the publisher sends the rest (rtmp::STOP)
        self.tx = None;
        if let Some(t) = self.th.take() {
            let _ = t.join();
        }
    }
}

impl Tx {
    /// mono ns of the next audio sample.
    fn next(&self) -> u64 {
        self.t0 + self.fed * 1_000_000_000 / self.rate as u64
    }

    /// Encodes `n` stereo frames: of `buf`, or silence.
    fn put(&mut self, n: usize, silent: bool) {
        static Z: [f32; 2048] = [0.0; 2048];
        let Tx {
            enc,
            buf,
            rtmp,
            aud,
            fed,
            rate,
            ..
        } = self;
        // pts in samples from t0, the encoder's priming frame before it
        let mut f = |au: &[u8], pts: i64, _| {
            *aud = (*aud).max((pts.max(0) as u64 * 1000 / *rate as u64) as u32);
            rtmp.audio(*aud, au);
        };
        match silent {
            true => (0..n).step_by(1024).for_each(|k| {
                enc.push(&Z[..2 * (n - k).min(1024)], &mut f);
            }),
            false => enc.push(&buf[..2 * n], &mut f),
        }
        *fed += n as u64;
    }

    /// Lays `x` (stereo at the stream's rate, starting to play at `ns`) on the stream's timeline ([`lay`]).
    /// Following the source's own audio, a gap or an overlap has to exceed `JUMP`; at the start of its audio they are
    /// exact (a packet cut off whole, heard before the stream started, is none of it).
    fn pcm(&mut self, ns: u64, x: &[f32]) {
        let (gap, x) = lay(
            self.next(),
            ns,
            self.rate as u64,
            self.cont as u64 * JUMP,
            x,
        );
        if gap > 0 {
            self.put(gap, true);
        }
        self.buf.clear();
        self.buf.extend_from_slice(x);
        self.put(self.buf.len() / 2, false);
        self.cont |= !self.buf.is_empty();
    }

    /// Silence up to `SLACK` behind `now` once the source's audio is `LATE`.
    fn quiet(&mut self, now: u64) {
        let at = self.next();
        if now > at + LATE {
            self.put(
                ((now - SLACK - at) * self.rate as u64 / 1_000_000_000) as usize,
                true,
            );
            self.cont = false;
        }
    }
}

/// Stereo `x`, starting to play at `ns`, on a timeline of `r` Hz whose next sample plays at `at`, a gap or an overlap
/// of up to `tol` ns let pass: the frames of silence a gap before it takes, and what of it follows (an overlap cut off
/// its start, by whole frames).
fn lay(at: u64, ns: u64, r: u64, tol: u64, x: &[f32]) -> (usize, &[f32]) {
    let frames = |d: u64| match d {
        d if d > tol => (d * r / 1_000_000_000) as usize,
        _ => 0,
    };
    let cut = frames(at.saturating_sub(ns));
    (
        frames(ns.saturating_sub(at)),
        x.get(2 * cut..).unwrap_or_default(),
    )
}

/// A packet of [`Source::audio`] on `d`: heard from `ns`, on two channels (`Aac::stereo`); None for a restart's (`ns`
/// None: `d` restarts on it, decoded only for the overlap of the next) and for one the decoder refuses.
pub(crate) fn hear<'a>(d: &'a mut Aac, ns: Option<u64>, pkt: &[u8]) -> Option<(u64, &'a [f32])> {
    let Some(ns) = ns else {
        d.reset();
        if !pkt.is_empty() {
            let _ = d.decode(pkt);
        }
        return None;
    };
    Some((ns, d.stereo(pkt).ok()?))
}

/// The encoder thread: encodes each frame as soon as it arrives (the producer keeps at most `SLOTS` in flight),
/// each packet straight to the publisher. One frame at a time would leave the encode queue idle for every
/// round trip through this thread.
fn encode(
    g: Arc<Gpu>,
    mut e: Encoder,
    rx: mpsc::Receiver<u32>,
    r: Arc<Rtmp>,
    done: Arc<AtomicU64>,
    err: Arc<Mutex<Option<String>>>,
) {
    use mpsc::TryRecvError::Disconnected;
    let mut p = Packet::default();
    // frames in flight; when the oldest one's wait began
    let (mut n, mut t) = (0, Instant::now());
    let x = loop {
        let m = match n {
            0 => rx.recv().map_err(|_| Disconnected),
            _ => rx.try_recv(),
        };
        match m {
            // its flush submits on wgpu's queue: a surface configure the UI retries waits for it
            Ok(ms) => {
                let _g = crate::GATE.read();
                match e.encode(&g, ms as i64) {
                    Ok(_) => {
                        t = if n == 0 { Instant::now() } else { t };
                        n += 1;
                    }
                    Err(x) => break tr!("encoder: {x}", x),
                }
            }
            Err(Disconnected) if n == 0 => return,
            // nothing new: the oldest packet, looking at the channel every 2 ms
            Err(_) => match e.packet(&mut p, 2_000_000) {
                Ok(true) => {
                    // a frame VideoToolbox dropped comes back empty: no tag
                    if !p.data.is_empty() {
                        r.video(p.pts as u32, 0, p.key, p.nal());
                    }
                    done.store(p.frame + 1, Relaxed);
                    (n, t) = (n - 1, Instant::now());
                }
                Ok(false) if t.elapsed() > Duration::from_secs(1) => {
                    break crate::l10n::t("encoder: no packet within 1 s").into();
                }
                Ok(false) => {}
                Err(x) => break tr!("encoder: {x}", x),
            },
        }
    };
    *err.lock().unwrap() = Some(x);
}

/// An OBS source: its ring (and views, the modifiers asked for), its state.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Out {
    ring: Option<(Ring, Vec<wgpu::TextureView>, Vec<u64>)>,
    s: Os,
}

/// An OBS source (macOS, Windows): its ring while a client watches it, the frames converted whose GPU work isn't done
/// yet (oldest first), its state.
#[cfg(not(target_os = "linux"))]
#[derive(Default)]
struct Out {
    ring: Option<surf::Ring>,
    pend: VecDeque<Pend>,
    s: Os,
}

/// A frame of the ring's slot `f.buf`, sent once `done` is ready (macOS, Windows); since when it waits.
#[cfg(not(target_os = "linux"))]
struct Pend {
    f: Frame,
    done: surf::Done,
    t: Instant,
}

/// macOS and Windows: the plugin's next slot of `ring` to render into, round robin: none a client holds (`held(buf)`)
/// nor one whose frame waits in `pend` for its GPU work. None when every slot is either: the tick skips the plugin.
#[cfg(not(target_os = "linux"))]
fn slot(ring: &mut surf::Ring, held: impl Fn(u32) -> bool, pend: &VecDeque<Pend>) -> Option<usize> {
    ring.next(|i| held(i as u32) || pend.iter().any(|p| p.f.buf == i as u32))
}

/// macOS and Windows: whether a plugin source is short of GPU time, so [`Source::strained`]: a frame still waits for
/// GPU work submitted at least half a frame `period` ago (about 1 ms when the GPU keeps up; on a catch-up tick right
/// after the last one, that frame's work had no time yet). Such frames reach OBS late and bunched, which costs frames
/// there (dropped from its queue, or the client at HOLD) before any tick finds every slot taken. A client holding every
/// slot (OBS stalled) leaves the GPU idle.
#[cfg(not(target_os = "linux"))]
fn gpu_bound(pend: &VecDeque<Pend>, period: Duration) -> bool {
    pend.iter().any(|p| p.t.elapsed() >= period / 2)
}

/// Whether RTMP's full encoder waits for the GPU, so [`Source::strained`]: of the `f` frames handed to
/// it, one before the last (on a catch-up tick that one had no time yet) still waits for its GPU copy (`filled` of them
/// have it). Else the video encoder (VideoToolbox, Vulkan's encode queue) holds them back, which the GPU can't help.
fn copy_bound(filled: u64, f: u64) -> bool {
    filled < f.saturating_sub(1)
}

/// A Syphon server (macOS) and its state; it publishes the size's scratch, which the plugin shares.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct SyOut {
    srv: Option<syphon::Server>,
    s: Ss,
}

/// What the Syphon servers share (macOS): the lock on their names, when they started or the last mark of `REMAKE`
/// passed (mono ns), the marks passed.
#[cfg(target_os = "macos")]
struct Sy {
    _lock: Lock,
    t: u64,
    marks: usize,
}

/// The lock on the Syphon names (macOS, [`sylock`]); a suffixed one's file (the test hook's) removed with it.
#[cfg(target_os = "macos")]
struct Lock {
    _f: std::fs::File,
    rm: Option<PathBuf>,
}

#[cfg(target_os = "macos")]
impl Drop for Lock {
    fn drop(&mut self) {
        // still held: unlinked before it goes
        if let Some(p) = &self.rm {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// The dir of the Syphon names' lock (macOS): `x5desk` in the user's own temp dir (`confstr`'s
/// `_CS_DARWIN_USER_TEMP_DIR`, 0700, which no other user can take first as one could `/tmp/x5desk-<uid>`; not
/// `$TMPDIR`, so a hook run with a temp dir of its own still meets the app), made owner-only if missing.
#[cfg(target_os = "macos")]
fn sydir() -> Result<PathBuf, String> {
    use std::os::unix::ffi::OsStrExt;
    let mut b = [0u8; 1024];
    // SAFETY: the buffer is as long as said; confstr writes a NUL-terminated string into it, at most that long
    let n = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            b.as_mut_ptr().cast(),
            b.len(),
        )
    };
    if n == 0 || n > b.len() {
        return Err(t("Syphon: no temp dir of this user's").into());
    }
    let d = Path::new(std::ffi::OsStr::from_bytes(&b[..n - 1])).join("x5desk");
    cam::dirs::mine(d.clone()).ok_or_else(|| {
        tr!(
            "Syphon: {dir} is not a folder of this user's alone",
            dir = d.display()
        )
    })
}

/// A Syphon server's name (macOS): the source's, and the hook's suffix.
#[cfg(target_os = "macos")]
fn named(name: &str, sfx: Option<&str>) -> String {
    sfx.map_or(name.into(), |x| format!("{name} {x}"))
}

/// The lock on the Syphon names (macOS): `syphon[-<suffix>].lock` in [`sydir`]. One X5Desk of the user's publishes
/// them: OBS would take either of two `[X5Desk] view`.
#[cfg(target_os = "macos")]
fn sylock(suffix: Option<&str>) -> Result<Lock, String> {
    use std::fs::TryLockError;
    let p = sydir()?.join(suffix.map_or("syphon.lock".into(), |s| format!("syphon-{s}.lock")));
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&p)
        .map_err(|e| tr!("Syphon: {path}: {e}", path = p.display(), e))?;
    match f.try_lock() {
        Ok(()) => Ok(Lock {
            _f: f,
            rm: suffix.map(|_| p),
        }),
        Err(TryLockError::WouldBlock) => {
            Err(t("another X5Desk publishes the Syphon sources").into())
        }
        Err(TryLockError::Error(e)) => Err(tr!("Syphon: {path}: {e}", path = p.display(), e)),
    }
}

/// The Syphon card's line for `live::syphon::lib`'s error (macOS): short when no framework was found (the switch's tip
/// says where it was looked for).
#[cfg(target_os = "macos")]
fn missing(e: &'static str) -> &'static str {
    match e.starts_with(syphon::MISSING) {
        true => "Syphon.framework missing: packaging/macos/syphon.sh builds it",
        false => e,
    }
}

/// RGBA → NV12 planes (BT.709 limited, chroma the 2 × 2 mean) and RGBA → BGRA, for the PipeWire camera; RGBA as it is
/// (alpha too), for OBS's view source with its background; RGBA (straight alpha) over a checkerboard at the target's
/// size, for the preview of that view source.
struct Conv {
    pipe: [wgpu::RenderPipeline; 5],
    bgl: wgpu::BindGroupLayout,
}

const CONV: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
const K = vec3f(0.2126, 0.7152, 0.0722);
struct V { @builtin(position) p: vec4f, @location(0) uv: vec2f }
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
    let u = vec2f(f32(i & 1u) * 2.0, f32(i & 2u));
    return V(vec4f(u.x * 2.0 - 1.0, 1.0 - u.y * 2.0, 0.0, 1.0), u);
}
@fragment fn rgb(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return textureLoad(src, vec2i(p.xy), 0);
}
@fragment fn y(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return vec4f((16.0 + 219.0 * dot(textureLoad(src, vec2i(p.xy), 0).rgb, K)) / 255.0, 0.0, 0.0, 1.0);
}
@fragment fn uv(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let q = vec2i(p.xy) * 2;
    let c = 0.25 * (textureLoad(src, q, 0) + textureLoad(src, q + vec2i(1, 0), 0) + textureLoad(src, q + vec2i(0, 1), 0)
        + textureLoad(src, q + vec2i(1, 1), 0)).rgb;
    let y = dot(c, K);
    return vec4f((128.0 + 224.0 * vec2f((c.b - y) / 1.8556, (c.r - y) / 1.5748)) / 255.0, 0.0, 1.0);
}
fn pm(q: vec2i) -> vec4f {
    let c = textureLoad(src, clamp(q, vec2i(0), vec2i(textureDimensions(src)) - 1), 0);
    return vec4f(c.rgb * c.a, c.a);
}
// bilinear, premultiplied; over a checkerboard of 0.6 and 0.4, 48 × 27 squares (square on a 16:9 target)
@fragment fn chk(v: V) -> @location(0) vec4f {
    let q = v.uv * vec2f(textureDimensions(src)) - 0.5;
    let i = vec2i(floor(q));
    let f = fract(q);
    let c = mix(mix(pm(i), pm(i + vec2i(1, 0)), f.x), mix(pm(i + vec2i(0, 1)), pm(i + vec2i(1, 1)), f.x), f.y);
    let s = vec2u(v.uv * vec2f(48.0, 27.0));
    return vec4f(c.rgb + select(0.6, 0.4, ((s.x + s.y) & 1u) == 1u) * (1.0 - c.a), 1.0);
}
"#;

impl Conv {
    fn new(g: &Gpu) -> Conv {
        let d = &g.device;
        let m = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("live conv"),
            source: wgpu::ShaderSource::Wgsl(CONV.into()),
        });
        let bgl = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = |fs, f: wgpu::TextureFormat| {
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &m,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &m,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(f.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::TextureFormat as T;
        Conv {
            pipe: [
                pipe("rgb", T::Bgra8Unorm),
                pipe("y", T::R8Unorm),
                pipe("uv", T::Rg8Unorm),
                pipe("rgb", T::Rgba8Unorm),
                pipe("chk", T::Rgba8Unorm),
            ],
            bgl,
        }
    }

    /// Records `src` converted into `dst` by the pipelines from `k`: BGRA (0, one target), NV12 (1, the luma and
    /// chroma plane views), RGBA (3), RGBA over a checkerboard (4, any size).
    fn encode(
        &self,
        g: &Gpu,
        e: &mut wgpu::CommandEncoder,
        src: &wgpu::TextureView,
        dst: &[wgpu::TextureView],
        k: usize,
    ) {
        let bg = g.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(src),
            }],
        });
        for (i, v) in dst.iter().enumerate() {
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            p.set_pipeline(&self.pipe[k + i]);
            p.set_bind_group(0, &bg, &[]);
            p.draw(0..3, 0..1);
        }
    }
}

/// The PipeWire camera: the node (announcing `fps`), its mode's scratch picture and the views of the buffers' images.
struct Cam {
    cam: pw::Cam,
    fps: u32,
    mode: Option<pw::Mode>,
    /// the picture the conversion reads, at the mode's size
    pic: Option<wgpu::TextureView>,
    views: Vec<(Arc<live::dmabuf::Image>, Vec<wgpu::TextureView>)>,
    sent: u64,
}

/// The egui preview of what goes out: its texture, the 360 picture or the view.
struct Pv {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    id: egui::TextureId,
    pano: bool,
    rs: RenderState,
}

impl Drop for Pv {
    fn drop(&mut self) {
        self.rs.renderer.write().free_texture(&self.id);
    }
}

/// The outputs' state for the Stream place (and the tests), as of the output thread's last pass.
#[derive(Clone, Default)]
struct Stat {
    /// the source's name, and whether it has a picture
    name: Option<Arc<str>>,
    ready: bool,
    /// the source's audio rate; None without audio, or with audio the decoder refuses (`refused`: no sound goes out)
    rate: Option<u32>,
    refused: bool,
    /// the frame clock: frames made, made more than a frame period late, the latest (ns); ticks without a picture
    /// (the thread stalled, the source had none: a seek)
    made: (u64, u64, u64),
    missed: u64,
    rtmp: Option<Rs>,
    obs: Option<[Os; 2]>,
    cam: Option<Cs>,
    #[cfg(target_os = "macos")]
    sy: Option<[Ss; 2]>,
    /// why RTMP, OBS, the camera or Syphon failed to start (the camera: or a frame)
    err: [Option<String>; 4],
    /// the view follows someone (asked while a background is set), the background behind them on OBS's view source
    subj: bool,
    bg: Option<Bgs>,
}

/// The background behind the followed person: masks published, frames with the newest one and without one (none
/// published yet: they went as drawn), per mask ms (p50, p99, max) recorded and submitted under BURN and waited for
/// BURN, the worker's failure.
#[derive(Clone, Debug, Default)]
struct Bgs {
    masks: u64,
    n: [u64; 2],
    ms: [[f32; 3]; 2],
    err: Option<String>,
}

/// The background behind the followed person on OBS's view source ([`Bg`]), while live, OBS shows the view and the
/// view follows someone: a worker finds the person's mask on a recent output frame handed to it (`effects::Matte`, the
/// network under `BURN`), and each frame fits the newest one to itself (`effects::Fit`): the output thread never
/// waits for the worker. Dropping it ends the worker, which no one waits for either.
struct Bgo {
    sh: Arc<Bsh>,
    th: thread::Thread,
    /// the frame as drawn, then with the background: copied out of the ring's image, back by a draw
    pic: wgpu::Texture,
    pv: wgpu::TextureView,
    /// the frame the worker masks
    win: wgpu::Texture,
    fit: Option<effects::Fit>,
    /// frames with the newest mask, without one
    n: [u64; 2],
}

/// What the output thread and the background's worker share.
#[derive(Default)]
struct Bsh {
    stop: AtomicBool,
    /// a frame in `win` for the worker with the subject's box on it (None: none there); busy from the hand-over to the
    /// worker's submit, which every later copy into `win` follows on the queue
    job: Mutex<Option<Option<[f32; 4]>>>,
    busy: AtomicBool,
    /// the frames' half once the worker built the network; masks published; ms per mask under BURN and waiting for
    /// it; the worker's failure
    fit: Mutex<Option<effects::Fit>>,
    masks: AtomicU64,
    ms: Mutex<[Samples; 2]>,
    err: Mutex<Option<String>>,
}

impl Drop for Bgo {
    fn drop(&mut self) {
        self.sh.stop.store(true, Relaxed);
        self.th.unpark();
    }
}

impl Bgo {
    fn new(g: &Arc<Gpu>) -> Bgo {
        use wgpu::TextureUsages as U;
        let (_, _, w, h, _) = OBS[1];
        let t = |usage| {
            g.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("live background"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage,
                view_formats: &[],
            })
        };
        let pic = t(U::COPY_DST | U::COPY_SRC | U::TEXTURE_BINDING | U::STORAGE_BINDING);
        let win = t(U::COPY_DST | U::COPY_SRC | U::TEXTURE_BINDING);
        let sh = Arc::new(Bsh::default());
        let (g2, s2, w2) = (g.clone(), sh.clone(), win.clone());
        let th = crate::gpu::spawn("live background", move || {
            if let Err(e) = crate::export::scoped(&g2.device, || masks(&g2, &s2, &w2)) {
                *s2.err.lock().unwrap() = Some(e);
            }
        })
        .expect("live background thread");
        Bgo {
            th: th.thread().clone(),
            pv: pic.create_view(&Default::default()),
            pic,
            win,
            sh,
            fit: None,
            n: [0; 2],
        }
    }

    /// Frame `img` (drawn; `iv` its view, which this draws into) with the newest mask's background `b`, submitted; the
    /// frame goes to the idle worker too, with the subject's box `bx` on it. Whether a mask was there to apply.
    fn frame(
        &mut self,
        g: &Gpu,
        conv: &mut Option<Conv>,
        img: &wgpu::Texture,
        iv: &wgpu::TextureView,
        bx: Option<[f32; 4]>,
        b: &effects::Back,
    ) -> bool {
        if self.fit.is_none() {
            self.fit = self.sh.fit.lock().unwrap().take();
        }
        let mut e = g.device.create_command_encoder(&Default::default());
        let whole = |t: &wgpu::Texture| wgpu::Extent3d {
            width: t.width(),
            height: t.height(),
            depth_or_array_layers: 1,
        };
        let hand = self.fit.is_some() && !self.sh.busy.load(Relaxed);
        if hand {
            e.copy_texture_to_texture(img.as_image_copy(), self.win.as_image_copy(), whole(img));
        }
        let on = self.on();
        if let Some(f) = self.fit.as_mut().filter(|_| on) {
            e.copy_texture_to_texture(img.as_image_copy(), self.pic.as_image_copy(), whole(img));
            f.over(&mut e, &self.pic, b);
            let c = conv.get_or_insert_with(|| Conv::new(g));
            c.encode(g, &mut e, &self.pv, std::slice::from_ref(iv), 3);
        }
        g.queue.submit([e.finish()]);
        // busy before the job shows: the worker clears it after its submit
        if hand {
            self.sh.busy.store(true, Relaxed);
            *self.sh.job.lock().unwrap() = Some(bx);
            self.th.unpark();
        }
        self.n[!on as usize] += 1;
        on
    }

    /// A mask is there to apply (it stays once there).
    fn on(&self) -> bool {
        self.sh.masks.load(Relaxed) > 0
    }

    fn stat(&self) -> Bgs {
        let ms = self.sh.ms.lock().unwrap();
        Bgs {
            masks: self.sh.masks.load(Relaxed),
            n: self.n,
            ms: [ms[0].pct(), ms[1].pct()],
            err: self.sh.err.lock().unwrap().clone(),
        }
    }
}

/// The background's worker: the person network built, then a mask of each frame handed over, until stopped. The
/// network runs through burn, which submits from this thread: under BURN, as an export's background, never inside
/// GATE (BURN keeps the UI's surface retry out meanwhile, as GATE would).
fn masks(g: &Gpu, sh: &Bsh, win: &wgpu::Texture) -> Result<(), String> {
    let cx = effects::Ctx::new(&g.device, &g.queue);
    let mut m = {
        let _b = crate::BURN.lock();
        effects::Matte::new(
            g,
            &cx,
            win.width(),
            win.height(),
            win.format(),
            effects::Back::Clear,
        )?
    };
    *sh.fit.lock().unwrap() = Some(m.split());
    let enc = || g.device.create_command_encoder(&Default::default());
    while !sh.stop.load(Relaxed) {
        let Some(bx) = sh.job.lock().unwrap().take() else {
            thread::park_timeout(Duration::from_millis(50));
            continue;
        };
        let t0 = Instant::now();
        let r = {
            let _b = crate::BURN.lock();
            let t1 = Instant::now();
            let mut e = enc();
            let mut sub = |e: &mut wgpu::CommandEncoder| {
                g.queue.submit([std::mem::replace(e, enc()).finish()]);
            };
            m.mask(&mut e, win, bx, &mut sub).map(|_| {
                g.queue.submit([e.finish()]);
                t1
            })
        };
        sh.busy.store(false, Relaxed);
        let t1 = r?;
        sh.masks.fetch_add(1, Relaxed);
        let mut s = sh.ms.lock().unwrap();
        s[0].push(t1.elapsed().as_secs_f32() * 1e3);
        s[1].push((t1 - t0).as_secs_f32() * 1e3);
    }
    Ok(())
}

/// An RTMP stream: the publisher's state, kbit/s, frames handed to the encoder, left out (encoder behind), ticks
/// that repeated the last frame, when it started (mono ns), the audio rate, the encoder's error.
#[derive(Clone)]
struct Rs {
    st: rtmp::Stats,
    kbps: f64,
    f: u64,
    skip: u64,
    rep: u64,
    t0: u64,
    rate: u32,
    err: Option<String>,
}

/// An OBS source: watched, its ring's modifier (Linux), frames sent, skipped (all buffers held), missed by its
/// clients (each holds `obs::HOLD`), the ring's error (macOS, Windows: or the GPU's).
#[derive(Clone, Default)]
struct Os {
    on: bool,
    m: Option<u64>,
    sent: u64,
    skip: u64,
    held: u64,
    err: Option<String>,
}

/// A Syphon server (macOS): watched (a Syphon client connected), frames published, the server's description (its UUID;
/// what a client is made from), the error.
#[cfg(target_os = "macos")]
#[derive(Clone, Default)]
struct Ss {
    on: bool,
    sent: u64,
    desc: Option<syphon::Desc>,
    err: Option<String>,
}

/// The PipeWire camera: its node, the consumer's mode, the rate it announces, frames sent, the stream's error.
#[derive(Clone)]
struct Cs {
    node: Option<u32>,
    mode: Option<pw::Mode>,
    fps: u32,
    sent: u64,
    err: Option<String>,
}

/// What the Stream place and the output thread share. Each side holds the lock only to copy in or out, never while
/// it works: the thread waits for the GPU and PipeWire, the screen for the compositor.
#[derive(Default)]
struct Sh {
    /// the settings, which the thread follows; live (Go live pressed): the outputs switched on run
    set: Set,
    live: bool,
    src: Option<Weak<Mutex<dyn Source + Send>>>,
    grab: Option<PathBuf>,
    /// UI frames so far; when the Live screen was drawn last, and its preview (view, size, 360) that renders while
    /// it shows
    frames: u64,
    seen: Option<Instant>,
    pv: Option<(wgpu::TextureView, [u32; 2], bool)>,
    st: Stat,
    /// the source picked, as the screen last had it
    pick: Pick,
}

/// The Stream place's handle on the outputs. Their thread owns them ([`Outs`]); the screen edits its own copy of the
/// settings and hands it over, and shows their state.
pub struct Live {
    sh: Arc<Mutex<Sh>>,
    quit: Arc<AtomicBool>,
    th: Option<thread::JoinHandle<()>>,
    g: Arc<Gpu>,
    set: Set,
    /// Go live pressed: the outputs switched on run; since when (mono ns)
    live: bool,
    since: u64,
    /// where settings go; None under the test hook
    file: Option<PathBuf>,
    /// the OBS socket (Linux), service name (macOS) or pipe (Windows); why OBS doesn't run here, on or off
    sock: Option<PathBuf>,
    no: Option<&'static str>,
    /// macOS: why Syphon doesn't run here (no Syphon.framework)
    #[cfg(target_os = "macos")]
    syno: Option<&'static str>,
    /// macOS and Windows: the plugin X5Desk carries and OBS's copy of it
    #[cfg(not(target_os = "linux"))]
    plug: plugin::Plug,
    show_key: bool,
    /// the statistics shown: the output clock over the preview, each output's counts on its card
    stats: bool,
    pv: Option<Pv>,
    /// test hook: save the next frame's `view` and `360` pictures as `<stem>-view.png`, `<stem>-360.png`
    pub grab: Option<PathBuf>,
    pub pick: Pick,
    /// the place that starts the picked source, asked for on its card: main.rs opens it
    pub go: Option<Pick>,
    /// test hook: both columns scrolled to their end
    pub end: bool,
    /// the source column's height besides the preview, last drawn: the preview takes the rest when it can
    rest: f32,
    /// following a person on the live source (`follow`), and what starting a follower takes
    fol: Option<follow::Follow>,
    cx: stitch::Ctx,
    ctx: egui::Context,
    /// test hook: the following state `follow` asks for, its pick sent, the AI job it started (`wait`)
    hf: Option<String>,
    /// test hook (`lcycle`): when to Stop, Go live again and switch the OBS and Syphon cards off (s after the start),
    /// the steps taken
    hcycle: Option<([f64; 3], Instant, u8)>,
    hsent: bool,
    hjob: Option<Arc<crate::ai::Track>>,
}

/// Where the OBS output serves: the hook's socket or service name, else `live::obs::path` (Linux: the runtime folder's
/// socket, as a hook run's too; the Linux e2e's app relies on it). On macOS a hook run without one serves a name of
/// its own, `io.github.anlumo.x5desk.test.hook.<pid>`: Mach names are per user session, not per HOME, so a test never
/// takes the user's X5Desk's name nor reaches the user's OBS. On Windows the same with a pipe of its own.
fn obs_sock(hook: Option<&Hook>) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    if let Some(h) = hook {
        let own = || format!("io.github.anlumo.x5desk.test.hook.{}", std::process::id()).into();
        return Some(h.sock.clone().unwrap_or_else(own));
    }
    #[cfg(windows)]
    if let Some(h) = hook {
        let own = || format!(r"\\.\pipe\x5desk-test-hook-{}", std::process::id()).into();
        return Some(h.sock.clone().unwrap_or_else(own));
    }
    hook.and_then(|h| h.sock.clone())
        .or_else(|| obs::path().ok())
}

impl Live {
    pub fn new(g: &Arc<Gpu>, cx: &stitch::Ctx, ctx: &egui::Context, hook: Option<Hook>) -> Live {
        // the test hook neither reads nor writes the user's settings (their stream key)
        let file = hook.is_none().then(Set::file).flatten();
        let set = match &hook {
            Some(h) => Set {
                url: h.rtmp.clone().unwrap_or_default(),
                res: h.res.unwrap_or(0).min(RES.len() - 1),
                fps: h.fps.filter(|f| FPS.contains(f)).unwrap_or(30),
                kbps: h.kbps.unwrap_or(6000),
                rtmp: h.rtmp.is_some(),
                obs: h.obs,
                cam: h.cam,
                sy: h.sy,
                bg: h.bg.map_or(Bg::Off, |b| b.0),
                bgr: h.bg.and_then(|b| b.1).unwrap_or(1.5).clamp(BGR[0], BGR[1]),
                ..Set::default()
            },
            None => file
                .as_ref()
                .and_then(|f| std::fs::read_to_string(f).ok())
                .map_or_else(Set::default, |t| Set::parse(&t)),
        };
        let (sock, no) = (obs_sock(hook.as_ref()), (!OBS_HERE).then_some(OBS_ONLY));
        // the framework, opened here once (the UI thread)
        #[cfg(target_os = "macos")]
        let syno = syphon::lib().err().map(missing);
        let pick = hook.as_ref().map_or(Pick::Player, |h| h.pick);
        let stats = hook.as_ref().is_some_and(|h| h.stats);
        let live = hook
            .as_ref()
            .is_some_and(|h| !h.wait && (h.rtmp.is_some() || h.obs || h.cam || h.sy));
        let hf = hook.as_ref().and_then(|h| h.follow.clone());
        let hcycle = hook
            .as_ref()
            .and_then(|h| h.cycle)
            .map(|c| (c, Instant::now(), 0));
        let sh = Arc::new(Mutex::new(Sh {
            set: set.clone(),
            live,
            pick,
            ..Default::default()
        }));
        let mut o = Outs::new(g, cx, ctx, &sh, set.clone(), sock.clone(), hook);
        o.publish();
        let quit = Arc::new(AtomicBool::new(false));
        let q = quit.clone();
        let th = crate::gpu::spawn("live", move || {
            while !q.load(Relaxed) {
                // a surface configure the UI retries waits for this pass, the next pass for it
                let (d, held) = {
                    let _g = crate::GATE.read();
                    (o.step(), o.held.take())
                };
                drop(held);
                thread::park_timeout(d);
            }
        })
        .expect("live thread");
        Live {
            sh,
            quit,
            th: Some(th),
            g: g.clone(),
            set,
            live,
            since: mono(),
            file,
            sock,
            no,
            #[cfg(target_os = "macos")]
            syno,
            #[cfg(not(target_os = "linux"))]
            plug: plugin::Plug::new(),
            show_key: false,
            stats,
            pv: None,
            grab: None,
            pick,
            go: None,
            end: false,
            rest: 300.0,
            fol: None,
            cx: cx.clone(),
            ctx: ctx.clone(),
            hf,
            hcycle,
            hsent: false,
            hjob: None,
        }
    }

    /// Every UI frame: the source the outputs show (the open player), the test hook's grab. Following ends with
    /// another source (another pick, the preview or Webcam Mode stopped or started again), and once its thread ended
    /// unless it failed (the card says why).
    pub fn tick(&mut self, src: Option<Src>) {
        {
            let mut s = self.sh.lock().unwrap();
            s.frames += 1;
            s.src = src.as_ref().map(Arc::downgrade);
            s.pick = self.pick;
            if let Some(f) = self.grab.take() {
                s.grab = Some(f);
            }
        }
        let gone = self.fol.as_ref().is_some_and(|f| {
            let x = f.fs();
            (src.as_ref()).is_none_or(|s| !Weak::ptr_eq(&f.src, &Arc::downgrade(s)))
                || x.over && x.note.is_none()
        });
        if gone {
            self.fol = None;
        }
        if let (Some(h), Some(s)) = (self.hf.clone(), src) {
            self.hooked(&h, &s);
        }
    }

    /// Test hook (`follow`): Pick someone once the live source shows its 360° picture; then the most confident person
    /// found picked, as a click on them; for `wait`, once followed for 2 s, a subject tracking run on
    /// `$X5_SAMPLES/v627.insv` (it holds the models for its run, as the Viewer's does).
    fn hooked(&mut self, h: &str, s: &Src) {
        if self.pick == Pick::Player {
            return;
        }
        let Some(f) = &self.fol else {
            let go = {
                let mut x = s.lock().unwrap();
                x.ready() && x.aim().is_some_and(|a| a.1 > 0)
            };
            if go {
                self.fol = Some(follow::Follow::start(&self.g, &self.ctx, s, true));
            }
            return;
        };
        let mut x = f.fs();
        // nobody there by the time it picked (the boxes are up to 0.3 s old, a UI frame older here): again
        if self.hsent && x.arm && x.at.is_none() && x.note.take().is_some() {
            (self.hsent, x.dets) = (false, None);
        }
        let best = (x.dets.iter().flatten())
            .filter(|d| d.cls == 0)
            .max_by(|a, b| a.score.total_cmp(&b.score))
            .map(|d| d.dir);
        if h != "arm"
            && !self.hsent
            && let Some(d) = best
        {
            (x.at, self.hsent) = (Some(d), true);
        }
        if h == "wait"
            && x.steps >= 60
            && self.hjob.is_none()
            && let Some(d) = std::env::var_os("X5_SAMPLES")
        {
            let s = track::Subject {
                dir: glam::Vec3::NEG_X,
                size: glam::Vec2::new(20.0, 40.0),
                cls: None,
            };
            let f = PathBuf::from(d).join("v627.insv");
            self.hjob = Some(crate::ai::Track::start(
                &self.g,
                &self.cx,
                &self.ctx,
                f,
                (None, 0.0),
                0,
                usize::MAX,
                s,
            ));
        }
    }

    /// What the outputs do now, for other threads (the window's agents' host, `mcp::window`): whether one runs that
    /// encodes (the RTMP stream), and whether one runs on the camera's live preview. As their thread handed it over
    /// last, under its short lock: no UI frame waited for ([`now`]).
    pub fn now(&self) -> impl Fn() -> (bool, bool) + Send + Sync + 'static {
        let sh = self.sh.clone();
        move || now(&sh.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// Go live is on (Stop not pressed since): the outputs switched on run, and a close of the window stops them (the
    /// quit question asks first, `quit::Work::live`).
    pub fn is_live(&self) -> bool {
        self.live
    }

    /// The outputs that stream the Viewer's player now, for other threads (agents' player tools, `library::agent`),
    /// as [`Live::now`] under the short lock ([`streams`]).
    pub fn streams(&self) -> impl Fn() -> Option<String> + Send + Sync + 'static {
        let (sh, k) = (self.sh.clone(), self.kind());
        move || {
            let s = sh.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            streams(&s, k)
        }
    }

    /// What [`states`] takes of this system besides the settings: whether OBS has its socket (or needs none), why OBS
    /// doesn't run here, why Syphon doesn't.
    fn kind(&self) -> Kind {
        #[cfg(target_os = "macos")]
        let syno = self.syno;
        #[cfg(not(target_os = "macos"))]
        let syno = None;
        (self.sock.is_some() || !OBS_HERE, self.no, syno)
    }

    /// Test hook: the following state `follow` asks for is reached (the people boxed, someone followed for 1.5 s and
    /// with a background a frame sent with it, lost, waiting for the models); always without it.
    pub fn idle(&self) -> bool {
        let Some(h) = self.hf.as_deref() else {
            return true;
        };
        let Some(f) = &self.fol else {
            return false;
        };
        let f = f.fs();
        let s = f.smp.map(|s| s.state);
        match h {
            "arm" => f.dets.as_ref().is_some_and(|d| !d.is_empty()),
            "lost" => s == Some(track::State::Lost),
            "wait" => f.wait && self.hjob.is_some(),
            _ => {
                use track::State::*;
                // with a background (`lbg`) that applies, once a frame went out with it (or it failed)
                let sh = self.sh.lock().unwrap();
                let x = &sh.st;
                let bg = match bg_line(&self.set, self.live, x, self.no) {
                    Some((true, _)) => {
                        (x.bg.as_ref()).is_some_and(|b| b.n[0] > 0 || b.err.is_some())
                    }
                    _ => true,
                };
                f.steps >= 45 && matches!(s, Some(Tracked | Checked | Found)) && bg
            }
        }
    }

    /// Go live, as its button: the outputs switched on start (the menus' Go Live too, [`Live::can_go`]).
    pub fn go_live(&mut self) {
        (self.live, self.since) = (true, mono());
        self.hand_live()
    }

    /// Stop: every output, and following (its button, the menus' Stop Streaming).
    pub(crate) fn stop(&mut self) {
        (self.live, self.fol) = (false, None);
        self.hand_live()
    }

    /// Go live or Stop handed to the output thread at once, woken: the menus' run while the Stream place may not draw,
    /// whose pass hands the rest over ([`Live::ui`]).
    fn hand_live(&self) {
        self.sh.lock().unwrap().live = self.live;
        if let Some(t) = &self.th {
            t.thread().unpark();
        }
    }

    /// Whether Go live may be pressed: not live, and an output switched on ready for it (its button's condition, the
    /// outputs' states as the thread handed them over last). The menus read it each UI pass: while live it takes no
    /// lock, and not live the states make no text.
    pub fn can_go(&self) -> bool {
        if self.live {
            return false;
        }
        let (sock, no, syno) = self.kind();
        let s = self.sh.lock().unwrap();
        states(&self.set, false, &s.st, sock, no, syno, LINUX).contains(&On::Ready)
    }

    /// The Stream place: the header (what is live, Go live or Stop), the source (its cards; the preview as sent, with
    /// the lens presets and Dewarp; following a person; the audio) and a card per output.
    pub fn ui(&mut self, ui: &mut egui::Ui, rs: &RenderState, mut src: Srcs) {
        let st = {
            let mut s = self.sh.lock().unwrap();
            s.seen = Some(Instant::now());
            s.st.clone()
        };
        let (was, live) = (self.set.clone(), self.live);
        // test hook `lcycle`: Stop, Go live, the OBS and Syphon cards off
        if let Some((c, t0, k)) = &mut self.hcycle {
            let n = c
                .iter()
                .filter(|&&s| t0.elapsed().as_secs_f64() >= s)
                .count() as u8;
            if n > *k {
                *k = n;
                eprintln!(
                    "x5desk: {}",
                    ["Stop", "Go live", "OBS and Syphon cards off"][n as usize - 1]
                );
                match n {
                    1 => self.stop(),
                    2 => self.go_live(),
                    _ => (self.set.obs, self.set.sy) = (false, false),
                }
            }
        }
        let (sock, no, syno) = self.kind();
        let ons = states(&self.set, self.live, &st, sock, no, syno, LINUX);
        egui::Panel::top("stream head")
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 14)))
            .show(ui, |ui| self.head(ui, &ons));
        let (w, end) = (
            if ui.available_width() >= 1100.0 {
                380.0
            } else {
                300.0
            },
            self.end,
        );
        egui::Panel::right("stream outputs")
            .resizable(false)
            .exact_size(w)
            .frame(egui::Frame::new().fill(PANEL))
            .show(ui, |ui| {
                let cw = ui.available_width();
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .stick_to_bottom(end)
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(20, 18))
                            .show(ui, |ui| {
                                ui.set_max_width(cw - 40.0);
                                self.outputs(ui, &st, &ons)
                            })
                    })
            });
        let new = egui::CentralPanel::no_frame()
            .show(ui, |ui| {
                // the room the preview may take without scrolling; the width as it is now (the scroll area keeps
                // the widest content it had, from a larger window)
                let (vh, cw) = (ui.available_height() - 36.0, ui.available_width());
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .stick_to_bottom(end)
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(20, 18))
                            .show(ui, |ui| {
                                ui.set_max_width(cw - 40.0);
                                self.source(ui, rs, &mut src, &st, vh)
                            })
                            .inner
                    })
                    .inner
            })
            .inner;
        if self.set != was
            && let Some(f) = &self.file
            && let Err(e) = self.set.save(f)
        {
            eprintln!("{}: {e}", f.display());
        }
        if self.set != was || self.live != live || new {
            let mut s = self.sh.lock().unwrap();
            s.set.clone_from(&self.set);
            s.live = self.live;
            s.pv = (self.pv.as_ref())
                .map(|p| (p.view.clone(), [p.tex.width(), p.tex.height()], p.pano));
            drop(s);
            if let Some(t) = &self.th {
                t.thread().unpark();
            }
        }
    }

    /// The header: the place's name and what is live for how long, or how many outputs are ready; Go live, or Stop.
    fn head(&mut self, ui: &mut egui::Ui, ons: &[On; 4]) {
        let ready = ons.iter().filter(|o| **o == On::Ready).count();
        let run: Vec<&str> = (NAMES.iter().zip(ons))
            .filter(|(_, o)| o.runs())
            .map(|(n, _)| t(n))
            .collect();
        let up = (self.live).then(|| mono().saturating_sub(self.since) / 1_000_000_000);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    egui::RichText::new(t("Stream"))
                        .font(semibold(20.0))
                        .color(TEXT),
                );
                let s = line(up, ready, &run);
                match up {
                    Some(_) => drop(ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        dot(ui, RECORD);
                        ui.label(egui::RichText::new(s).size(12.0).color(TEXT));
                    })),
                    None => drop(ui.label(egui::RichText::new(s).size(12.0).color(QUIET))),
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.live {
                    if btn(ui, Some(STOP), "Stop", false, true, None, true)
                        .on_hover_text(t("Stop every output, and following"))
                        .clicked()
                    {
                        self.stop();
                    }
                } else if btn(ui, Some(GO), "Go live", true, false, None, ready > 0)
                    .on_hover_text(t(match ready {
                        0 => "Switch an output on first",
                        _ => "Start the outputs switched on",
                    }))
                    .clicked()
                {
                    self.go_live();
                }
            });
        });
        if self.live {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
    }

    /// The outputs' cards: RTMP with its server, key, size, rate and bitrate; the OBS source (macOS: with the plugin's
    /// install); Syphon (macOS); the PipeWire camera. Each with its switch, its state, its errors and (with the
    /// statistics) its counts.
    fn outputs(&mut self, ui: &mut egui::Ui, st: &Stat, ons: &[On; 4]) {
        ui.spacing_mut().item_spacing.y = 12.0;
        caps(ui, "Outputs");
        let mono12 = egui::FontId::monospace(12.0);
        card(ui, |ui| {
            let ok = self.set.rtmp || !self.set.url.trim().is_empty();
            let tip = match ok {
                true => "Stream to the server below while live",
                false => "Type the server URL first",
            };
            if top(
                ui,
                "RTMP",
                "YouTube, Twitch, any RTMP server",
                self.set.rtmp,
                ok,
                tip,
            ) {
                self.set.rtmp = !self.set.rtmp;
            }
            state(ui, &ons[0]);
            let streaming = st.rtmp.is_some();
            ui.add_enabled_ui(!streaming, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                label(ui, "Server URL");
                let hide = self.set.key.trim().is_empty() && !self.show_key;
                let f = mono12.clone();
                let mut lay = |ui: &egui::Ui, b: &dyn egui::TextBuffer, _: f32| {
                    let t = if hide {
                        mask(b.as_str())
                    } else {
                        b.as_str().into()
                    };
                    let v = ui.visuals();
                    let c = (v.override_text_color).unwrap_or(v.widgets.inactive.text_color());
                    let mut j = egui::text::LayoutJob::simple_singleline(t, f.clone(), c);
                    j.keep_trailing_whitespace = true;
                    ui.fonts_mut(|f| f.layout_job(j))
                };
                ui.add(
                    egui::TextEdit::singleline(&mut self.set.url)
                        .hint_text(t("rtmp://host/app"))
                        .font(mono12.clone())
                        .margin(egui::Margin::symmetric(10, 8))
                        .layouter(&mut lay)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);
                label(ui, "Stream key");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let s = if self.show_key { "Hide" } else { "Show" };
                    let bw = ui
                        .painter()
                        .layout_no_wrap(t(s).into(), medium(13.0), TEXT)
                        .size()
                        .x
                        + 28.0;
                    ui.add(
                        egui::TextEdit::singleline(&mut self.set.key)
                            .password(!self.show_key)
                            .hint_text(t("empty: the URL's last segment"))
                            .font(mono12.clone())
                            .margin(egui::Margin::symmetric(10, 8))
                            .desired_width(ui.available_width() - bw - 6.0),
                    );
                    if btn(ui, None, s, false, false, Some(bw), true).clicked() {
                        self.show_key = !self.show_key;
                    }
                });
                ui.add_space(6.0);
                // size, rate and bitrate in a row, or two rows when three don't fit
                let n = if ui.available_width() >= 300.0 { 3 } else { 2 };
                for row in [0..n, n..3].into_iter().filter(|r| !r.is_empty()) {
                    ui.columns(n, |c| {
                        for (k, ui) in row.clone().zip(c.iter_mut()) {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let w = ui.available_width();
                            label(ui, ["Size", "Rate", "Bitrate"][k]);
                            match k {
                                0 => {
                                    let items = RES.map(|r| t(r.0).to_owned());
                                    // the button without the list's "(360°)": the preview's chip says it
                                    let cur =
                                        (RES[self.set.res].0).split(" (").next().unwrap_or("");
                                    let tip =
                                        "The stream's picture: the view, or the whole 360° picture";
                                    if let Some(i) = choose(ui, w, cur, &items, self.set.res, tip) {
                                        self.set.res = i;
                                    }
                                }
                                1 => {
                                    let items = FPS.map(|f| tr!("{n} fps", n = f));
                                    let i =
                                        FPS.iter().position(|&f| f == self.set.fps).unwrap_or(1);
                                    let tip =
                                        "Every output's rate: RTMP, OBS and the PipeWire camera";
                                    if let Some(i) = choose(ui, w, &items[i], &items, i, tip) {
                                        self.set.fps = FPS[i];
                                    }
                                }
                                _ => drop(
                                    ui.add_sized(
                                        [w, 32.0],
                                        egui::DragValue::new(&mut self.set.kbps)
                                            .range(500..=50000)
                                            .speed(50)
                                            .suffix(t(" kbit/s")),
                                    )
                                    .on_hover_text(t("Drag or type the video's bitrate")),
                                ),
                            }
                        }
                    });
                }
            });
            if let Some(r) = &st.rtmp {
                let s = &r.st;
                for e in [&s.err, &r.err].into_iter().flatten() {
                    note(ui, e, DANGER);
                }
                if self.stats {
                    let up = r.t0.abs_diff(mono()) / 1_000_000_000;
                    stat(
                        ui,
                        &tr!(
                            "{state} {up} · {kbps} kbit/s · {frames} frames to the encoder · sent {video} video, \
                             {audio} audio · dropped {dropped} frames ({net} network, {enc} encoder) · repeated \
                             {rep} (no picture: a seek) · reconnects {re}",
                            state = format_args!("{:?}", s.state),
                            up = clock(up),
                            kbps = format_args!("{:.0}", r.kbps),
                            frames = r.f,
                            video = s.sent[0],
                            audio = s.sent[1],
                            dropped = s.drop[0] + r.skip,
                            net = s.drop[0],
                            enc = r.skip,
                            rep = r.rep,
                            re = s.reconnects
                        ),
                    );
                }
            }
        });
        card(ui, |ui| {
            let (sub, tip) = obs_texts(self.sock.as_deref());
            // where it doesn't run it can be switched off (a settings file from before), not on
            let ok = self.no.is_none() || self.set.obs;
            if top(ui, OBS_NAME, &sub, self.set.obs, ok, &tip) {
                self.set.obs = !self.set.obs;
            }
            state(ui, &ons[1]);
            // macOS and Windows: whether OBS has the plugin X5Desk carries, and its install
            #[cfg(not(target_os = "linux"))]
            self.plug.ui(ui);
            // on macOS Syphon's view has it too: a card of its own
            #[cfg(not(target_os = "macos"))]
            ui.add_enabled_ui(OBS_HERE, |ui| {
                label(ui, BG_NAME);
                self.bg_ui(ui, st)
            });
            if let Some(os) = &st.obs {
                for ((_, name, w, h, _), o) in OBS.iter().zip(os) {
                    if let Some(e) = &o.err {
                        note(ui, &format!("{name}: {e}"), DANGER);
                    }
                    if !self.stats {
                        continue;
                    }
                    let state = t(if o.on { "watched" } else { "not watched" });
                    let s = tr!(
                        "{name} ({w} × {h}): {state}{m} · sent {sent} · skipped {skip} (all buffers held) · missed \
                         {held} (a client holds {hold} frames)",
                        name,
                        w,
                        h,
                        state,
                        m = o.m.map_or(String::new(), |m| format!(", modifier {m:#x}")),
                        sent = o.sent,
                        skip = o.skip,
                        held = o.held,
                        hold = obs::HOLD
                    );
                    stat(ui, &s);
                }
            }
        });
        #[cfg(target_os = "macos")]
        {
            card(ui, |ui| self.sycard(ui, st, &ons[3]));
            card(ui, |ui| {
                label(ui, BG_NAME);
                note(ui, t("For the view that OBS and Syphon get."), QUIET);
                self.bg_ui(ui, st)
            });
        }
        card(ui, |ui| {
            let sub = tr!("Video calls see \"{name}\" as a webcam", name = CAM);
            let tip = "A PipeWire video source: the view at 1920 × 1080, or the 3840 × 1920 equirect, as the app asks";
            let (tip, ok) = (if LINUX { tip } else { ONLY }, LINUX || self.set.cam);
            if top(ui, "PipeWire camera", &sub, self.set.cam, ok, tip) {
                self.set.cam = !self.set.cam;
            }
            state(ui, &ons[2]);
            if let Some(c) = &st.cam {
                if let Some(e) = &c.err {
                    note(ui, e, DANGER);
                }
                if self.stats {
                    let node = c
                        .node
                        .map_or(t("registering").into(), |n| tr!("node {n}", n));
                    let m = match c.mode {
                        Some(m) => tr!(
                            "streaming {fmt} {w} × {h}{m} · sent {sent}",
                            fmt = format_args!("{:?}", m.fmt),
                            w = m.w,
                            h = m.h,
                            m = m
                                .modifier
                                .map_or(" (MemFd)".into(), |x| format!(", modifier {x:#x}")),
                            sent = c.sent
                        ),
                        None => t("no consumer").into(),
                    };
                    stat(
                        ui,
                        &tr!("{node} · {fps} fps · {mode}", node, fps = c.fps, mode = m),
                    );
                }
            }
        });
    }

    /// The background behind the followed person, on the view OBS gets (macOS: and Syphon): its choice, the blur's
    /// radius, and whether it applies now.
    fn bg_ui(&mut self, ui: &mut egui::Ui, st: &Stat) {
        let tips = [
            "The view as it is",
            "The person alone: OBS shows what is below the source through the rest",
            "The rest of the picture blurred behind the person",
        ];
        let cur = Bg::ALL.iter().position(|&b| b == self.set.bg);
        let items = ["Off", "Transparent", "Blur"];
        if let Some(i) = viewer::seg(ui, "obs bg", &items, cur, 3, 13.0, &tips) {
            self.set.bg = Bg::ALL[i];
        }
        if self.set.bg == Bg::Blur {
            let s = tr!("{r} %", r = format_args!("{:.2}", self.set.bgr));
            let (lo, hi) = (BGR[0], BGR[1]);
            crate::export::sheet::bar(
                ui,
                "obs bgr",
                "Radius",
                64.0,
                &mut self.set.bgr,
                lo,
                hi,
                true,
                &s,
            )
            .on_hover_text(t(
                "The blur's spread, as a share of the frame's height: the same look at every size",
            ));
        }
        if OBS_HERE && let Some((ok, l)) = bg_line(&self.set, self.live, st, self.no) {
            note(ui, &l, if ok { SECOND } else { QUIET });
        }
    }

    /// The Syphon card (macOS): its switch (off by default), its state, the notes while it is on (Allow Transparency
    /// with the transparent background, no sound), its errors and counts.
    #[cfg(target_os = "macos")]
    fn sycard(&mut self, ui: &mut egui::Ui, st: &Stat, on: &On) {
        let sub = "For OBS's Syphon Client and other Syphon apps: [X5Desk] view or [X5Desk] 360; frames stay on \
                   the GPU";
        let tip = match self.syno {
            // where the framework was looked for
            Some(_) => syphon::lib().err().unwrap_or_default().to_owned(),
            None => t("Each renders while a Syphon client is connected: in OBS while a Syphon Client source on it \
                       exists, shown or not. Set the same frame rate as OBS. Stop clears the picture in OBS.")
            .to_owned(),
        };
        let ok = self.syno.is_none() || self.set.sy;
        if top(ui, SY_NAME, t(sub), self.set.sy, ok, &tip) {
            self.set.sy = !self.set.sy;
        }
        state(ui, on);
        // Syphon carries straight alpha, which OBS draws opaque unless told otherwise; and no sound. Not while it
        // can't run (the card's state says why) or is off
        if self.syno.is_none() && self.set.sy {
            if self.set.bg == Bg::Clear {
                let s = "In OBS, check Allow Transparency on the Syphon Client source: without it OBS shows the \
                         whole picture.";
                note(ui, t(s), QUIET);
            }
            if self.pick == Pick::Player {
                note(
                    ui,
                    t("Sound doesn't go through Syphon: the OBS source carries it."),
                    QUIET,
                );
            }
        }
        let Some(ss) = &st.sy else { return };
        for ((_, name, w, h, _), o) in OBS.iter().zip(ss) {
            if let Some(e) = &o.err {
                note(ui, &format!("{name}: {e}"), DANGER);
            }
            if !self.stats {
                continue;
            }
            let state = t(if o.on { "watched" } else { "not watched" });
            let s = tr!(
                "{name} ({w} × {h}): {state} · sent {sent} · {uuid}",
                name,
                w,
                h,
                state,
                sent = o.sent,
                uuid = o.desc.as_ref().map_or(String::new(), syphon::Desc::uuid)
            );
            stat(ui, &s);
        }
    }

    /// The source: its cards, the preview as sent (`vh`: the column's height, which it fills when it can), following,
    /// the audio. Whether the preview's picture is new (for the output thread).
    fn source(
        &mut self,
        ui: &mut egui::Ui,
        rs: &RenderState,
        src: &mut Srcs,
        st: &Stat,
        vh: f32,
    ) -> bool {
        ui.spacing_mut().item_spacing.y = 14.0;
        caps(ui, "Source");
        let cap = &*src.cap;
        let have = Have {
            file: (src.player.as_ref()).map(|p| Source::name(&*p.lock().unwrap()).to_owned()),
            cam: cap.on(),
            preview: (cap.feed.as_ref())
                .map(|_| (cap.st.params.as_ref()).map(|x| [x.width, x.height, x.fps])),
            webcam: (cap.web.as_ref()).map(|_| match cap.web_in() {
                crate::webcam::Input::File(f) => Some(
                    f.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ),
                _ => None,
            }),
            uvc: cap.web_ok(),
        };
        // the source cards
        {
            let (w, gap) = (ui.available_width(), 10.0);
            let cw = (w - 2.0 * gap) / 3.0;
            let lay = |ui: &egui::Ui, k: Pick| {
                let (ok, l) = usable(k, &have);
                let (tc, lc) = if ok { (TEXT, SECOND) } else { (SECOND, QUIET) };
                let pt = ui.painter();
                (
                    pt.layout(t(NAME[k as usize]).into(), semibold(13.0), tc, cw - 28.0),
                    pt.layout(l, egui::FontId::proportional(12.0), lc, cw - 28.0),
                )
            };
            let picks = [Pick::Player, Pick::Preview, Pick::Webcam];
            let g: Vec<_> = picks.iter().map(|&p| lay(ui, p)).collect();
            let h = (g.iter())
                .map(|(a, b)| a.size().y + b.size().y + 28.0)
                .fold(56.0, f32::max);
            let (r, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
            for (i, (p, (a, b))) in picks.into_iter().zip(g).enumerate() {
                let c = egui::Rect::from_min_size(
                    r.min + egui::vec2(i as f32 * (cw + gap), 0.0),
                    egui::vec2(cw, h),
                );
                // Webcam Mode where it doesn't run: its line says why, it isn't picked
                let can = p != Pick::Webcam || have.uvc;
                let sense = if can {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                let res = ui.interact(c, ui.make_persistent_id(("source", i)), sense);
                let on = self.pick == p;
                res.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::RadioButton, can, on, t(NAME[i]))
                });
                let hot = can && (res.hovered() || res.has_focus());
                let (fill, line) = match (on, hot) {
                    (true, _) => (AMBER.gamma_multiply(0.10), AMBER),
                    (_, true) => (RAISED, QUIET),
                    _ => (SURFACE, LINE),
                };
                let pt = ui.painter();
                pt.rect(c, 10.0, fill, (2.0, line), egui::StrokeKind::Inside);
                let y = c.top() + 14.0;
                let ah = a.size().y;
                pt.galley(egui::pos2(c.left() + 14.0, y), a, TEXT);
                pt.galley(egui::pos2(c.left() + 14.0, y + ah + 4.0), b, TEXT);
                if can
                    && res
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    self.pick = p;
                }
            }
        }
        let (ok, _) = usable(self.pick, &have);
        let top = ui.min_rect().top();
        let (new, ph) = self.preview(ui, rs, src, st, &have, ok, vh - self.rest);
        self.follow(ui, src, ok);
        // the audio
        let mic = match (self.pick, &src.cap.web) {
            (Pick::Webcam, Some(w)) => w.lock().unwrap().note(),
            _ => None,
        };
        let s = audio_line(self.pick, &have, ok, st, mic.as_deref());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
            icon(ui.painter(), r, MIC, 1.75, SECOND);
            ui.add(egui::Label::new(egui::RichText::new(s).size(13.0).color(SECOND)).wrap());
        });
        self.rest = ui.min_rect().bottom() - top - ph;
        new
    }

    /// The preview as sent (RTMP's picture while it is on, else the view at 1920 × 1080: what OBS's view source and
    /// the PipeWire camera's flat mode get) at its size and rate, with the presets, Dewarp, the statistics menu and, for
    /// the player, play / pause and tracking's boxes; a hand on it turns the view (or, armed, picks someone). With no
    /// picture: why, and the place that starts the source. `room`: the height it may take. Whether its texture is new;
    /// its height.
    #[allow(clippy::too_many_arguments)]
    fn preview(
        &mut self,
        ui: &mut egui::Ui,
        rs: &RenderState,
        src: &mut Srcs,
        st: &Stat,
        have: &Have,
        ok: bool,
        room: f32,
    ) -> (bool, f32) {
        let (_, pw, ph, pano) = match self.set.rtmp {
            true => RES[self.set.res],
            false => RES[0],
        };
        let w = ui.available_width();
        let h = (w * ph as f32 / pw as f32).min(room.max(180.0)).round();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click_and_drag());
        let iw = w.min(h * pw as f32 / ph as f32);
        let r =
            egui::Rect::from_center_size(rect.center(), egui::vec2(iw, iw * ph as f32 / pw as f32));
        let ppp = ui.ctx().pixels_per_point();
        // the texture at the picture's pixels (within 640 and 1920 wide, in steps of 64)
        let tw = (((iw * ppp / 64.0).ceil() * 64.0) as u32).clamp(640, 1920);
        let size = [tw, tw * ph / pw];
        let new = self
            .pv
            .as_ref()
            .is_none_or(|p| [p.tex.width(), p.tex.height()] != size || p.pano != pano);
        if new {
            let t = tex(&self.g, size[0], size[1], wgpu::TextureFormat::Rgba8Unorm);
            let v = t.create_view(&Default::default());
            let id = rs.renderer.write().register_native_texture(
                &self.g.device,
                &v,
                wgpu::FilterMode::Linear,
            );
            self.pv = Some(Pv {
                tex: t,
                view: v,
                id,
                pano,
                rs: rs.clone(),
            });
        }
        let pt = ui.painter_at(rect);
        pt.rect_filled(rect, 10.0, VIDEO);
        let shows = ok && st.name.is_some() && st.ready;
        if !shows {
            self.none(ui, rect, have, ok);
            return (new, h);
        }
        if let Some(v) = &self.pv {
            egui::Image::new((v.id, r.size()))
                .corner_radius(if iw >= w - 1.0 { 10 } else { 0 })
                .paint_at(ui, r);
        }
        // the view's picture in the preview: the player's or the capture's (the one running, as picked)
        let pl = (src.player.clone()).filter(|_| self.pick == Pick::Player);
        let cap = &mut *src.cap;
        let mine = match self.pick {
            Pick::Player => false,
            Pick::Preview => cap.src == crate::capture::Src::Preview,
            Pick::Webcam => cap.src == crate::capture::Src::Webcam,
        };
        let flat = self.pick == Pick::Webcam && cap.flat();
        let eye = match &pl {
            Some(p) => Some(p.lock().unwrap().eye),
            None if mine && !flat => cap.view(|e, _, _| *e),
            None => None,
        }
        .filter(|_| !pano);
        let mut tag = None;
        if let Some(e) = eye {
            let fr = e.fit(r);
            match &pl {
                Some(x) => {
                    let mut x = x.lock().unwrap();
                    let live = x.hand(ui, &resp, fr);
                    tag = x.boxes(&pt, fr, live).map(|b| (b, x.follow, 1.0));
                }
                None => {
                    // a live source: armed, a click picks the person there; a drag steers, taking over from following
                    let (moved, v) =
                        (cap.view(|e, v, _| (e.steer(ui, &resp, fr, v), *v))).unwrap_or_default();
                    if let Some(f) = &self.fol {
                        let mut x = f.fs();
                        x.follow &= !(moved && resp.dragged());
                        if x.arm
                            && resp.clicked()
                            && let Some(q) = resp.interact_pointer_pos().filter(|q| fr.contains(*q))
                        {
                            let (m, mode, f, d) = crate::export::proj(&v);
                            let (u, s) = (q - fr.min, glam::Vec2::new(fr.width(), fr.height()));
                            let w = crate::export::ray(glam::Vec2::new(u.x, u.y), mode, f, d, s);
                            (x.at, x.note) = (Some(m * w), None);
                        }
                        let (on, op) = (x.follow, if x.wait { follow::DIM } else { 1.0 });
                        drop(x);
                        tag = f.boxes(&pt, fr, &v).map(|b| (b, on, op));
                    }
                }
            }
            // the wheel zooms the view here, not the column
            if resp.hovered() {
                ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
            }
        }
        // the followed subject's tag over its box, dimmed with it
        if let Some(((b, s), follow, op)) = tag {
            let mut pt = pt.clone();
            pt.multiply_opacity(op);
            let (c, _) = crate::ai::look(s);
            let n = t(match s {
                track::State::Lost => "Lost",
                track::State::Miss => "Missing",
                _ if follow => "Following",
                _ => "Tracked",
            });
            let g = pt.layout_no_wrap(n.into(), semibold(11.0), c);
            let tr = egui::Rect::from_min_size(
                egui::pos2(b.left(), b.top() - g.size().y - 8.0),
                g.size() + egui::vec2(12.0, 4.0),
            );
            pt.rect_filled(tr, 5.0, SCRIM);
            pt.galley(tr.min + egui::vec2(6.0, 2.0), g, c);
        }
        // its name and its size and rate over the top
        let g = pt.layout_no_wrap(t(lead(&self.set, self.live, st)).into(), medium(12.0), TEXT);
        let c = egui::Rect::from_min_size(
            rect.min + egui::vec2(12.0, 12.0),
            g.size() + egui::vec2(18.0, 8.0),
        );
        pt.rect_filled(c, 6.0, SCRIM);
        pt.galley(c.min + egui::vec2(9.0, 4.0), g, TEXT);
        let sz = match pano {
            true => tr!(
                "{w} × {h} 360° · {fps} fps",
                w = pw,
                h = ph,
                fps = self.set.fps
            ),
            false => tr!("{w} × {h} · {fps} fps", w = pw, h = ph, fps = self.set.fps),
        };
        let g = pt.layout_no_wrap(sz, crate::theme::mono(12.0), TEXT);
        let c2 = egui::Align2::RIGHT_TOP.anchor_size(
            rect.right_top() + egui::vec2(-12.0, 12.0),
            g.size() + egui::vec2(18.0, 8.0),
        );
        pt.rect_filled(c2, 6.0, SCRIM);
        pt.galley(c2.min + egui::vec2(9.0, 4.0), g, TEXT);
        if self.stats && st.made.0 > 0 {
            let s = tr!(
                "Output clock: {made} frames made, {late} of them over a frame late (at most {ms} ms); {missed} ticks \
                 missed (the output thread stalled, or the source had no picture: a seek)",
                made = st.made.0,
                late = st.made.1,
                ms = format_args!("{:.0}", st.made.2 as f64 / 1e6),
                missed = st.missed
            );
            let g = pt.layout(s, egui::FontId::monospace(12.0), TEXT, rect.width() - 50.0);
            let c = egui::Rect::from_min_size(
                egui::pos2(rect.left() + 12.0, c.bottom() + 6.0),
                g.size() + egui::vec2(18.0, 8.0),
            );
            pt.rect_filled(c, 6.0, SCRIM);
            pt.galley(c.min + egui::vec2(9.0, 4.0), g, TEXT);
        }
        // the foot: play / pause (the player), the presets at the left; Dewarp and the menu at the right, a row higher
        // when they don't fit beside them
        let (b, mut x) = (rect.bottom() - 12.0, rect.left() + 12.0);
        if let Some(pl) = &pl {
            let mut p = pl.lock().unwrap();
            let r = egui::Rect::from_min_size(egui::pos2(x, b - 34.0), egui::vec2(34.0, 34.0));
            let playing = p.playing();
            let s = t(if playing { "Pause" } else { "Play" });
            let res = ui.interact(
                r,
                ui.make_persistent_id("stream play"),
                egui::Sense::click(),
            );
            res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, s));
            let hot = res.hovered() || res.has_focus();
            ui.painter()
                .rect_filled(r, 8.0, if hot { RAISED } else { SCRIM });
            let q = |a: f32, b: f32| r.center() + egui::vec2(a - 12.0, b - 12.0) * 0.67;
            match playing {
                true => {
                    for a in [7.0, 14.0] {
                        ui.painter().rect_filled(
                            egui::Rect::from_two_pos(q(a, 5.5), q(a + 3.0, 18.5)),
                            1.0,
                            TEXT,
                        );
                    }
                }
                false => drop(ui.painter().add(egui::Shape::convex_polygon(
                    vec![q(8.0, 5.5), q(18.5, 12.0), q(8.0, 18.5)],
                    TEXT,
                    egui::Stroke::NONE,
                ))),
            }
            if res
                .on_hover_text(t("Play or pause what the Viewer plays"))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                if playing { p.pause() } else { p.play() }
            }
            x = r.right() + 8.0;
        }
        let names = Lens::ALL.map(Lens::name);
        if let Some(e) = eye {
            let lw = pills_w(ui, &names, 12.0);
            let lr = egui::Rect::from_min_size(egui::pos2(x, b - 34.0), egui::vec2(lw, 34.0));
            let cur = (!e.sphere).then_some(e.lens as usize);
            if let Some(i) = pills(ui, lr, "stream lens", &names, cur, true, &[], &[], 12.0) {
                self.turn(
                    src,
                    Eye {
                        lens: Lens::ALL[i],
                        sphere: false,
                        ..e
                    },
                );
            }
            x = lr.right();
        }
        let dw = match eye {
            Some(e) if !e.sphere && e.lens != Lens::Planet => {
                ui.painter()
                    .layout_no_wrap(t("Dewarp").into(), semibold(13.0), TEXT)
                    .size()
                    .x
                    + 51.0
                    + 8.0
            }
            _ => 0.0,
        };
        let up = x + 8.0 > rect.right() - 12.0 - 34.0 - dw;
        let b = if up { b - 42.0 } else { b };
        let m = egui::Rect::from_min_max(
            egui::pos2(rect.right() - 46.0, b - 34.0),
            egui::pos2(rect.right() - 12.0, b),
        );
        ui.painter().rect_filled(m, 8.0, SCRIM);
        // children over the picture that leave the column's cursor where it is
        let mr = viewer::more(
            &mut ui.new_child(egui::UiBuilder::new().max_rect(m)),
            "The outputs' statistics",
        );
        egui::Popup::menu(&mr).show(|ui| {
            if viewer::row(
                ui,
                "Statistics",
                self.stats,
                "The output clock over the preview, each output's counts on its card",
            ) {
                self.stats = !self.stats;
            }
        });
        if let Some(e) = eye.filter(|_| dw > 0.0) {
            // the Dewarp button sits 16 inside its rect's corner
            let dr = egui::Rect::from_min_max(
                rect.left_top(),
                egui::pos2(m.left() - 8.0 + 16.0, b + 16.0),
            );
            if viewer::dewarp(ui, dr, e) {
                self.turn(
                    src,
                    Eye {
                        dewarp: !e.dewarp,
                        ..e
                    },
                );
            }
        }
        if st.name.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        (new, h)
    }

    /// The view turned to preset `to`: the player's, or the capture's picture's.
    fn turn(&self, src: &mut Srcs, to: Eye) {
        match (self.pick, &src.player) {
            (Pick::Player, Some(p)) => p.lock().unwrap().turn(to),
            _ => drop(src.cap.view(|e, v, _| (*v, *e) = (e.turn(to, v), to))),
        }
    }

    /// The preview without a picture: what is missing, and the place that starts the source.
    fn none(&mut self, ui: &mut egui::Ui, rect: egui::Rect, have: &Have, ok: bool) {
        let (s, l, b) = match (self.pick, ok) {
            (_, true) => ("Waiting for the picture…", "", ""),
            (Pick::Player, _) => (
                "Nothing open",
                "Open a video in the Library: what the Viewer plays goes out, reframed.",
                "Open the Library",
            ),
            (Pick::Preview, _) if have.cam => (
                "Live preview off",
                "Start the live preview in the Camera place.",
                "Open the Camera place",
            ),
            (Pick::Preview, _) => (
                "No camera",
                "Connect the X5 in the Camera place, then start its live preview.",
                "Open the Camera place",
            ),
            (Pick::Webcam, _) if !have.uvc => ("Webcam Mode off", crate::webcam::ONLY, ""),
            (Pick::Webcam, _) => (
                "Webcam Mode off",
                "Start Webcam Mode in the Camera place.",
                "Open the Camera place",
            ),
        };
        let p = ui.painter();
        p.text(
            rect.center() - egui::vec2(0.0, 34.0),
            egui::Align2::CENTER_CENTER,
            t(s),
            semibold(15.0),
            SECOND,
        );
        if l.is_empty() {
            return;
        }
        p.text(
            rect.center() - egui::vec2(0.0, 12.0),
            egui::Align2::CENTER_CENTER,
            t(l),
            egui::FontId::proportional(12.0),
            QUIET,
        );
        if b.is_empty() {
            return;
        }
        let w = p.layout_no_wrap(t(b).into(), medium(13.0), TEXT).size().x + 28.0;
        let r = egui::Rect::from_center_size(
            rect.center() + egui::vec2(0.0, 22.0),
            egui::vec2(w, 34.0),
        );
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r));
        if btn(&mut c, None, b, false, false, Some(w), true).clicked() {
            self.go = Some(self.pick);
        }
    }

    /// Following a person: the player's tracking as the Viewer's Follow a subject has it (pick someone on the paused
    /// preview, Pick someone else, the follow switch, the run's state), or a live source's follower (`follow`: pick
    /// someone on the preview as it runs, Pick someone else, the follow switch, its state).
    fn follow(&mut self, ui: &mut egui::Ui, src: &Srcs, ok: bool) {
        let pl = (src.player.as_ref()).filter(|_| ok && self.pick == Pick::Player);
        let mut p = pl.map(|p| p.lock().unwrap());
        // a live source's 360° picture runs: Webcam Mode's flat one has no view to turn
        let flat = self.pick == Pick::Webcam && src.cap.flat();
        let lv = self.pick != Pick::Player && ok && !flat;
        let fs = (self.fol.as_ref()).filter(|_| lv).map(|f| f.fs().clone());
        let main = p.as_ref().is_some_and(|p| !p.work.main.is_empty()) || lv;
        let run = p.as_ref().and_then(|p| p.trk.as_ref().map(|t| t.st()));
        let s: String = match (&p, self.pick) {
            (None, Pick::Player) => t("Open a video to follow someone in it.").into(),
            (None, _) => live_line(fs.as_ref(), ok, flat),
            (Some(_), _) if !main => t("Following needs the main file, not the proxy alone.").into(),
            (Some(p), _) if p.armed() => p.hint(),
            (Some(p), _) => match &run {
                Some(crate::ai::St::Done) if p.follow => {
                    t("Following: the view turns with them, so they stay in frame.").into()
                }
                Some(crate::ai::St::Done) => t("Not following: switch it on to turn the view with them.").into(),
                Some(st) => st.line("Tracking"),
                None if p.framing => t("Auto framing turns the view (the Viewer's Follow a subject).").into(),
                None => t("Pick someone, then click them on the paused preview. The view turns with them, so they \
                           stay in frame while they walk around.")
                .into(),
            },
        };
        let note = match &p {
            Some(p) => p.note().map(str::to_owned),
            None => fs.as_ref().and_then(|f| f.note.clone()),
        };
        // the live follower's: armed (Cancel), following someone (Pick someone else, the switch)
        let (armed, tracking) = fs
            .as_ref()
            .filter(|f| !f.over)
            .map_or((false, false), |f| (f.arm, f.smp.is_some()));
        let mut act = None;
        egui::Frame::new()
            .fill(SURFACE)
            .stroke((1.0, DIVIDER))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                    icon(
                        ui.painter(),
                        r,
                        viewer::PICK,
                        1.75,
                        if main { AMBER } else { OFF },
                    );
                    // the button and the switch at the right
                    let (b, bad) = match (&p, &run) {
                        (Some(_), Some(st)) if !st.over() => (Some("Stop tracking"), true),
                        (Some(p), _) if p.armed() => (Some("Cancel"), false),
                        (Some(_), Some(crate::ai::St::Done)) => (Some("Pick someone else"), false),
                        (Some(_), _) if main => (Some("Pick someone"), false),
                        (None, _) if armed => (Some("Cancel"), false),
                        (None, _) if tracking => (Some("Pick someone else"), false),
                        (None, _) if lv => (Some("Pick someone"), false),
                        _ => (None, false),
                    };
                    let bw = b.map_or(0.0, |b| {
                        ui.painter()
                            .layout_no_wrap(t(b).into(), medium(13.0), TEXT)
                            .size()
                            .x
                            + 28.0
                            + 12.0
                    });
                    let tw = (ui.available_width() - bw - 36.0 - 12.0).max(120.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(tw, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                egui::RichText::new(t("Follow a person"))
                                    .font(semibold(13.0))
                                    .color(TEXT),
                            );
                            ui.add(
                                egui::Label::new(egui::RichText::new(s).size(12.0).color(QUIET))
                                    .wrap(),
                            );
                            if let Some(n) = &note {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(n).size(12.0).color(DANGER),
                                    )
                                    .wrap(),
                                );
                            }
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let done = run == Some(crate::ai::St::Done) || tracking;
                        let on = done
                            && match &p {
                                Some(p) => p.follow,
                                None => fs.as_ref().is_some_and(|f| f.follow),
                            };
                        let tip = match (&p, done) {
                            (None, _) if !lv && self.pick != Pick::Player => {
                                "Start the live source to follow someone in it."
                            }
                            (_, false) => "Pick someone first",
                            (None, true) => "The view the outputs send turns with them",
                            _ => "The view follows them (and so does a flat export)",
                        };
                        if viewer::switch(ui, on, done, "Follow a person")
                            .on_hover_text(t(tip))
                            .clicked()
                        {
                            match &mut p {
                                Some(p) => p.set_follow(!on),
                                None => act = Some(if on { "Off" } else { "On" }),
                            }
                        }
                        if let Some(b) = b
                            && btn(ui, None, b, false, bad, None, true).clicked()
                        {
                            match (&mut p, b) {
                                (Some(p), "Stop tracking") => {
                                    if let Some(t) = &p.trk {
                                        t.stop.store(true, Relaxed)
                                    }
                                }
                                (Some(p), "Cancel") => p.arm(false),
                                (Some(p), _) => p.arm(true),
                                (None, b) => act = Some(b),
                            }
                        }
                    });
                });
            });
        drop(p);
        // the live follower: started armed; armed again (its people found afresh); Cancel ends one that follows
        // nobody yet
        match act {
            Some("Pick someone") => {
                let k = match self.pick {
                    Pick::Webcam => crate::capture::Src::Webcam,
                    _ => crate::capture::Src::Preview,
                };
                self.fol = (src.cap.source(k))
                    .map(|s| follow::Follow::start(&self.g, &self.ctx, &s, false));
            }
            Some("Cancel") if !tracking => self.fol = None,
            Some(a) => {
                if let Some(f) = &self.fol {
                    let mut x = f.fs();
                    match a {
                        "Cancel" => (x.arm, x.at) = (false, None),
                        "Pick someone else" => (x.arm, x.dets, x.note) = (true, None, None),
                        _ => x.follow = a == "On",
                    }
                }
            }
            None => {}
        }
    }
}

/// The sources as the Stream place shows them, each frame: the player open in the Viewer, the Camera place's capture
/// (its live preview, Webcam Mode).
pub struct Srcs<'a> {
    pub player: Option<Arc<Mutex<Player>>>,
    pub cap: &'a mut Capture,
}

/// The sources' names on their cards, in [`Pick`]'s order.
const NAME: [&str; 3] = ["Player", "Camera live preview", "Webcam Mode"];
/// The outputs' names: RTMP, OBS, the camera, Syphon (never on outside macOS).
const NAMES: [&str; 4] = ["RTMP", OBS_NAME, "PipeWire camera", SY_NAME];
/// The background behind the followed person: on the OBS card, on macOS a card for OBS and Syphon both.
const BG_NAME: &str = "Background behind the person";
/// Go live's icon (the rail's Stream), Stop's, the audio line's microphone.
const GO: &str = "M12 10.5a1.5 1.5 0 1 0 0 3a1.5 1.5 0 1 0 0-3z M8.2 8.2a5.4 5.4 0 0 0 0 7.6 M15.8 8.2a5.4 5.4 0 0 1 0 7.6 \
                  M5.4 5.4a9.3 9.3 0 0 0 0 13.2 M18.6 5.4a9.3 9.3 0 0 1 0 13.2";
const STOP: &str = "M7 7h10v10H7z";
const MIC: &str =
    "M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3z M19 11a7 7 0 0 1-14 0 M12 18v3";

/// An output's state on its card and in the header: switched off; on and ready for Go live; on but needing something
/// first; live: starting, running (what it does), reconnecting (its try), failed.
#[derive(Clone, Debug, PartialEq)]
enum On {
    Off,
    Ready,
    Needs(&'static str),
    Starting(String),
    Live(String),
    Retry(u32),
    Failed(String),
}

impl On {
    /// Running for Go live: the header names it.
    fn runs(&self) -> bool {
        matches!(self, On::Starting(_) | On::Live(_) | On::Retry(_))
    }
}

/// The outputs Go live starts (RTMP, OBS, the camera, Syphon): those switched on; none while not live. Syphon only
/// on macOS: a `syphon=1` elsewhere stays off.
fn outs(s: &Set, live: bool) -> [bool; 4] {
    [s.rtmp, s.obs, s.cam, s.sy && cfg!(target_os = "macos")].map(|o| o && live)
}

/// [`states`]' view of this system ([`Live::kind`]): OBS's socket there (or none needed), why OBS doesn't run here,
/// why Syphon doesn't.
type Kind = (bool, Option<&'static str>, Option<&'static str>);

/// The outputs running now (RTMP, OBS, the camera, Syphon) as agents' player tools read them ([`Live::streams`]):
/// those the header names ([`states`]' running ones, from Go live as the screen handed it over, so from the pass that
/// pressed it on, before the thread started any), and RTMP, OBS or the camera the thread still ran at its last pass
/// (one stopping). Syphon's servers, kept across Stop, run only while live.
fn running(s: &Sh, (sock, no, syno): Kind) -> [bool; 4] {
    let o = states(&s.set, s.live, &s.st, sock, no, syno, LINUX);
    let st = &s.st;
    let had = [st.rtmp.is_some(), st.obs.is_some(), st.cam.is_some(), false];
    std::array::from_fn(|i| o[i].runs() || had[i])
}

/// [`Live::now`]: whether an output encodes (the RTMP stream) and whether one runs on the camera's live preview, which
/// the window's host counts as the window using the camera (`main::uses`), as the output thread handed them over last
/// (stage 5's reading, kept: not from Go live as [`running`] counts, and Syphon's servers kept across Stop too).
fn now(s: &Sh) -> (bool, bool) {
    let x = &s.st;
    #[cfg(target_os = "macos")]
    let sy = x.sy.is_some();
    #[cfg(not(target_os = "macos"))]
    let sy = false;
    let on = x.rtmp.is_some() || x.obs.is_some() || x.cam.is_some() || sy;
    (x.rtmp.is_some(), on && s.pick == Pick::Preview)
}

/// [`Live::streams`]: the outputs running ([`running`]) while the source picked is the player ([`NAMES`], joined; with
/// nothing open too: an open would go out); none: none runs, or another source (the preview, Webcam Mode) is picked.
fn streams(s: &Sh, k: Kind) -> Option<String> {
    let n: Vec<&str> = (NAMES.iter().zip(running(s, k)))
        .filter(|x| x.1)
        .map(|x| *x.0)
        .collect();
    (s.pick == Pick::Player && !n.is_empty()).then(|| n.join(", "))
}

/// The outputs' states (RTMP, OBS, the camera, Syphon) from the settings, Go live and the output thread's last state;
/// `sock`: the OBS socket has a path, or none is needed (macOS's service name always has one; where OBS doesn't run
/// `no` says why); `no`: why OBS doesn't run on this system, `syno`: why Syphon doesn't (macOS), `pw`: the camera runs
/// on it (else they say why, on or off).
fn states(
    s: &Set,
    live: bool,
    st: &Stat,
    sock: bool,
    no: Option<&'static str>,
    syno: Option<&'static str>,
    pw: bool,
) -> [On; 4] {
    let rtmp = match (&st.rtmp, &st.err[0]) {
        _ if !s.rtmp => On::Off,
        (None, Some(e)) if live => On::Failed(e.clone()),
        _ if s.url.trim().is_empty() => On::Needs("Needs a server URL"),
        _ if !live => On::Ready,
        (None, _) => On::Starting(t("Waiting for the source's picture…").into()),
        (Some(r), _) => match r.st.state {
            State::Live => {
                let (up, lost) = (r.t0.abs_diff(mono()) / 1_000_000_000, r.st.drop[0] + r.skip);
                let mut l = tr!(
                    "{up} · {kbps} kbit/s",
                    up = clock(up),
                    kbps = format_args!("{:.0}", r.kbps)
                );
                if lost > 0 {
                    l += &trn!(
                        lost,
                        " · {n} frame dropped",
                        " · {n} frames dropped",
                        n = lost
                    );
                }
                On::Live(l)
            }
            State::Retrying => On::Retry(r.st.reconnects),
            State::Connecting if r.st.reconnects > 0 => On::Retry(r.st.reconnects),
            State::Connecting => On::Starting(t("Connecting…").into()),
            State::Stopped => On::Starting(t("Stopping…").into()),
        },
    };
    let obs = match (no, &st.err[1], &st.obs) {
        (Some(w), ..) => On::Needs(w),
        _ if !s.obs => On::Off,
        #[cfg(windows)]
        _ if !sock => On::Needs(NO_USER),
        #[cfg(not(windows))]
        _ if !sock => On::Needs("No runtime folder for its socket (XDG_RUNTIME_DIR)"),
        _ if !live => On::Ready,
        (_, Some(e), _) => On::Failed(e.clone()),
        (.., None) => On::Starting(t("Starting…").into()),
        (.., Some(o)) => On::Live(t(WATCH[o[0].on as usize | (o[1].on as usize) << 1]).into()),
    };
    let cam = match (&st.err[2], &st.cam) {
        _ if !pw => On::Needs(ONLY),
        _ if !s.cam => On::Off,
        _ if !live => On::Ready,
        (Some(e), _) => On::Failed(e.clone()),
        (_, None) => On::Starting(t("Starting…").into()),
        (_, Some(c)) => match (c.node, c.mode) {
            (None, _) => On::Starting(t("Registering with PipeWire…").into()),
            (_, None) => On::Live(t("no app uses it yet").into()),
            (_, Some(m)) => On::Live(tr!("an app takes {w} × {h}", w = m.w, h = m.h)),
        },
    };
    #[cfg(target_os = "macos")]
    let sy = match (syno, &st.err[3], &st.sy) {
        (Some(w), ..) => On::Needs(w),
        _ if !s.sy => On::Off,
        _ if !live => On::Ready,
        (_, Some(e), _) => On::Failed(e.clone()),
        (.., None) => On::Starting(t("Starting…").into()),
        (.., Some(o)) => On::Live(t(SYW[o[0].on as usize | (o[1].on as usize) << 1]).into()),
    };
    #[cfg(not(target_os = "macos"))]
    let sy = syno.map_or(On::Off, On::Needs);
    [rtmp, obs, cam, sy]
}

/// The header's line: live for `up` s and the outputs that `run`, else not live and how many are `ready`.
fn line(up: Option<u64>, ready: usize, run: &[&str]) -> String {
    match up {
        Some(s) if run.is_empty() => tr!("Live for {t} · no output running", t = clock(s)),
        Some(s) => tr!("Live for {t} · {what}", t = clock(s), what = run.join(", ")),
        None if ready == 0 => t("Not live · no output ready").into(),
        None => trn!(
            ready,
            "Not live · {n} output ready",
            "Not live · {n} outputs ready",
            n = ready
        ),
    }
}

/// What the Stream place knows of the sources: the file the Viewer plays, a camera connected, the live preview
/// running (its size and rate once known), Webcam Mode running (the capture it replays, if one), Webcam Mode able to
/// run here (`Capture::web_ok`).
#[derive(Clone, Debug, Default)]
struct Have {
    file: Option<String>,
    cam: bool,
    preview: Option<Option<[u32; 3]>>,
    webcam: Option<Option<String>>,
    uvc: bool,
}

/// A source's card: usable now, and its line (what it gives; else why not and where to start it).
fn usable(p: Pick, h: &Have) -> (bool, String) {
    match p {
        Pick::Player => match &h.file {
            Some(f) => (true, tr!("{file}, as the Viewer frames it", file = f)),
            None => (false, t("Nothing open: open a video in the Library").into()),
        },
        Pick::Preview => match (h.preview, h.cam) {
            (Some(Some([w, hh, fps])), _) => (
                true,
                tr!("{w} × {h} · {fps} fps from the X5", w, h = hh, fps),
            ),
            (Some(None), _) => (true, t("From the X5").into()),
            (None, true) => (false, t("Off: start it in the Camera place").into()),
            (None, false) => (
                false,
                t("No camera: connect the X5 in the Camera place").into(),
            ),
        },
        Pick::Webcam => match &h.webcam {
            Some(Some(f)) => (true, tr!("Replaying {file}", file = f)),
            Some(None) => (
                true,
                t("The X5 as a USB webcam, with its microphone").into(),
            ),
            None if !h.uvc => (false, t(crate::webcam::ONLY).into()),
            None => (false, t("Off: start it in the Camera place").into()),
        },
    }
}

/// The Follow a person card's line on a live source: its follower's state (`f`; None: none runs), the source running
/// (`ok`), Webcam Mode's flat picture (`flat`). While the models are held or loaded, what waits for them.
fn live_line(f: Option<&follow::Fs>, ok: bool, flat: bool) -> String {
    let wait = |what| crate::ai::St::Wait.line(what);
    match f.filter(|f| !f.over) {
        _ if flat => {
            t("Webcam Mode's 1920 × 1080 picture is flat: following needs its 360° picture (2880 × 1440).").into()
        }
        _ if !ok => t("Start the live source to follow someone in it.").into(),
        Some(f) if f.arm || f.at.is_some() || f.smp.is_some() => {
            let busy = f.wait || !crate::ai::MODELS.note().is_empty();
            match f.smp {
                _ if f.at.is_some() && busy => wait("Picking"),
                _ if f.at.is_some() => t("Picking…").into(),
                _ if f.arm && busy => wait("Finding people"),
                _ if f.arm => match &f.dets {
                    Some(d) => tr!(
                        "Click someone on the preview ({n} people and animals found)",
                        n = d.len()
                    ),
                    None => t("Finding people and animals…").into(),
                },
                _ if busy => wait(if f.follow { "Following" } else { "Tracking" }),
                Some(s) if s.state == track::State::Lost => {
                    t("Lost them: looking for them again. Pick someone else to follow another person.").into()
                }
                _ if f.follow => t("Following: the view turns with them, so they stay in frame.").into(),
                _ => t("Not following: switch it on to turn the view with them.").into(),
            }
        }
        _ => t("Pick someone, then click them on the preview. The view turns with them, so they stay in frame while \
                they walk around.")
        .into(),
    }
}

/// The preview's chip: whose picture it shows. RTMP's while RTMP is on; else the view at 1920 × 1080 that OBS's view
/// source and the PipeWire camera get, as OBS's view source gets it while its background applies (the output thread's
/// state: the view follows someone and a mask is there; not on the PipeWire camera).
fn lead(s: &Set, live: bool, st: &Stat) -> &'static str {
    let bg = s.bg != Bg::Off && st.subj && st.bg.as_ref().is_some_and(|b| b.masks > 0);
    match (s.rtmp, live) {
        (true, true) => "Live · as sent to RTMP",
        (true, false) => "Preview · as sent to RTMP",
        _ if bg => "Live · as sent to OBS",
        (_, true) => "Live · as sent",
        _ => "Preview · as sent",
    }
}

/// The background line's reasons that name the outputs with a view (off, starting, the 360° picture watched alone,
/// the view not watched): the OBS source; on macOS it or Syphon.
#[cfg(not(target_os = "macos"))]
const BGW: [&str; 4] = [
    "Switch the OBS source on: the background goes with its view source.",
    "Waiting for the OBS source to start.",
    "OBS shows the 360° picture: the background is for the view source only.",
    "Waiting for OBS to show the view source.",
];
#[cfg(target_os = "macos")]
const BGW: [&str; 4] = [
    "Switch the OBS source or Syphon on: the background goes with their view.",
    "Waiting for the OBS source or Syphon to start.",
    "Only the 360° picture is taken: the background is for the view only.",
    "Waiting for OBS or a Syphon client to take the view.",
];

/// The line under the background (`s.bg`): whether it applies now and what the view source then shows, else
/// why not (the outputs with a view off, not live, nobody followed, only the 360° picture watched or nothing yet, the
/// worker's failure); nothing while it is off, nor while OBS can't run here (`why`, the card's `no`) or failed to start
/// (the card's state says why). On macOS the outputs with a view are the OBS source and Syphon: either on, either
/// watching the view.
fn bg_line(s: &Set, live: bool, st: &Stat, why: Option<&str>) -> Option<(bool, String)> {
    let what = match s.bg {
        Bg::Off => return None,
        Bg::Clear => "Live: the view source shows the person, transparent around them",
        Bg::Blur => "Live: the view source shows the person, the rest blurred",
    };
    let no = |w: &str| Some((false, t(w).into()));
    let pair = |o: &[Os; 2]| [o[0].on, o[1].on];
    #[cfg(not(target_os = "macos"))]
    let (on, watch, failed) = (s.obs, st.obs.as_ref().map(pair), st.err[1].is_some());
    #[cfg(target_os = "macos")]
    let (on, watch, failed) = {
        let sy = st.sy.as_ref().map(|o| [o[0].on, o[1].on]);
        let w = match (st.obs.as_ref().map(pair), sy) {
            (None, None) => None,
            (a, b) => {
                let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
                Some([a[0] || b[0], a[1] || b[1]])
            }
        };
        (s.obs || s.sy, w, st.err[1].is_some() || st.err[3].is_some())
    };
    match (watch, &st.bg) {
        // its switch is disabled while OBS can't run: no "switch it on"
        _ if why.is_some() => None,
        _ if !on => no(BGW[0]),
        _ if !live => no("Applies once live, to the view source, while the view follows someone."),
        (None, _) if failed => None,
        (None, _) => no(BGW[1]),
        _ if !st.subj => no(
            "Nobody followed: the view source goes as it is. Follow a person on the preview first.",
        ),
        (Some([true, false]), _) => no(BGW[2]),
        (Some([_, false]), _) => no(BGW[3]),
        (_, Some(Bgs { err: Some(e), .. })) => Some((false, tr!("Background failed: {e}", e))),
        (_, Some(b)) if b.masks > 0 => Some((true, t(what).into())),
        _ => Some((true, t("Starting: the person network loads…").into())),
    }
}

/// Windows: without this user's SID the pipe has no name.
#[cfg(windows)]
const NO_USER: &str = "Windows didn't tell which user this is, so the pipe for OBS has no name";

/// The name OBS is served under is taken. On Windows by a hung OBS too: its open end keeps the pipe of a server that is
/// gone, which looks like one whose instances are all in use.
#[cfg(target_os = "macos")]
const TAKEN: &str = "OBS: another X5Desk serves OBS";
#[cfg(windows)]
const TAKEN: &str =
    "OBS: another X5Desk serves OBS, or OBS hangs and keeps the last connection: then restart OBS";

/// The OBS card's sub line and its switch's tip: `sock` is `Live.sock` (Linux: the socket, macOS: the service name,
/// Windows: the pipe).
fn obs_texts(sock: Option<&Path>) -> (String, String) {
    let sub = tr!("Add \"{name}\" in OBS; frames stay on the GPU", name = CAM);
    let tip = match sock {
        _ if !OBS_HERE => t(OBS_ONLY).into(),
        #[cfg(target_os = "macos")]
        Some(p) => tr!(
            "Our OBS plugin (x5desk-obs.plugin) shows it: the 360° picture or the view, through {name}",
            name = p.display()
        ),
        #[cfg(windows)]
        Some(p) => tr!(
            "Our OBS plugin (x5desk-obs.dll) shows it: the 360° picture or the view, through {name}",
            name = p.display()
        ),
        #[cfg(target_os = "linux")]
        Some(p) => tr!(
            "Our OBS plugin (x5desk-obs.so) shows it: the 360° picture or the view, through {path}",
            path = p.display()
        ),
        // never on macOS; on Windows only if the system doesn't tell who this user is
        #[cfg(windows)]
        None => t(NO_USER).into(),
        #[cfg(not(windows))]
        None => t("No runtime folder for its socket (XDG_RUNTIME_DIR)").into(),
    };
    (sub, tip)
}

/// The audio line: what the source brings (`rate`: its audio's, Hz), or silent and why (`refused`: the video's sound
/// is in a format the decoder refuses; `mic`: why the microphone is silent); a stream at another rate (`stream`, Hz)
/// says so.
fn audio(
    p: Pick,
    h: &Have,
    ok: bool,
    rate: Option<u32>,
    refused: bool,
    mic: Option<&str>,
    stream: Option<u32>,
) -> String {
    let mut s = match (p, rate) {
        _ if !ok => t("Audio: none until the source runs.").into(),
        (Pick::Preview, _) if !h.uvc => t("Audio: silent for this source.").into(),
        (Pick::Preview, _) => {
            t("Audio: silent for this source. The X5's microphone comes with Webcam Mode.").into()
        }
        (Pick::Player, Some(r)) => tr!("Audio: the video's sound, {r} Hz.", r),
        (Pick::Player, None) if refused => t("Audio: no sound (format not supported).").into(),
        (Pick::Player, None) => t("Audio: silent, the video has no sound.").into(),
        (Pick::Webcam, Some(r)) => tr!("Audio: the X5's microphone, {r} Hz.", r),
        (Pick::Webcam, None) => match (mic, &h.webcam) {
            (Some(m), _) => tr!("Audio: silent. {why}.", why = m),
            (_, Some(Some(_))) => t("Audio: silent, a replayed capture has no sound.").into(),
            _ => t("Audio: silent until the microphone starts.").into(),
        },
    };
    if let (Some(a), Some(b)) = (rate, stream)
        && a != b
    {
        s += " ";
        s += &tr!(
            "The stream's is {b} Hz: silence there until it restarts.",
            b
        );
    }
    s
}

/// The Stream place's audio line ([`audio`]) for the outputs' state `st`: its source's rate while the source runs
/// (`ok`), whether the decoder refused its sound, the stream's rate.
fn audio_line(p: Pick, h: &Have, ok: bool, st: &Stat, mic: Option<&str>) -> String {
    let rate = st.rate.filter(|_| ok);
    let stream = st.rtmp.as_ref().map(|r| r.rate);
    audio(p, h, ok, rate, st.refused, mic, stream)
}

/// `0:42`, `1:02:03`: a running time, s.
fn clock(s: u64) -> String {
    crate::camera::dur(s * 1000)
}

/// An output's card: the surface with a line, 14 in.
fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke((1.0, DIVIDER))
        .corner_radius(10)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.0;
            add(ui)
        });
}

/// An output card's top: its name and what it is, its switch at the right (`ok`: usable; `tip` on hover); true when
/// switched.
fn top(ui: &mut egui::Ui, name: &str, sub: &str, on: bool, ok: bool, tip: &str) -> bool {
    ui.horizontal(|ui| {
        let w = ui.available_width() - 36.0 - 12.0;
        ui.vertical(|ui| {
            ui.set_max_width(w);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                egui::RichText::new(t(name))
                    .font(semibold(13.0))
                    .color(TEXT),
            );
            ui.add(egui::Label::new(egui::RichText::new(sub).size(12.0).color(QUIET)).wrap());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            viewer::switch(ui, on, ok, name)
                .on_hover_text(t(tip))
                .clicked()
        })
        .inner
    })
    .inner
}

/// A state's dot, 7 across.
fn dot(ui: &mut egui::Ui, c: egui::Color32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(7.0, 14.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 3.5, c);
}

/// An output's state under its card's top: a dot and the words; nothing while it is switched off.
fn state(ui: &mut egui::Ui, o: &On) {
    let (d, c, s) = match o {
        On::Off => return,
        On::Ready => (QUIET, QUIET, t("Ready: starts with Go live").into()),
        On::Needs(s) => (OFF, QUIET, t(s).into()),
        On::Starting(s) => (SECOND, SECOND, s.clone()),
        On::Live(s) => (RECORD, TEXT, tr!("Live · {what}", what = s)),
        On::Retry(n) => (DANGER, DANGER, tr!("Reconnecting · try {n}", n)),
        On::Failed(e) => (DANGER, DANGER, e.clone()),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        dot(ui, d);
        ui.add(egui::Label::new(egui::RichText::new(s).size(12.0).color(c)).wrap());
    });
}

/// A choice as the design's button, `w` wide, showing `cur`; its menu lists `items`, `at` the picked one. The one
/// picked.
fn choose(
    ui: &mut egui::Ui,
    w: f32,
    cur: &str,
    items: &[String],
    at: usize,
    tip: &str,
) -> Option<usize> {
    let (r, res) = ui.allocate_exact_size(egui::vec2(w, 32.0), egui::Sense::click());
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), cur));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    p.rect(
        r,
        8.0,
        if hot { LINE } else { RAISED },
        (1.0, LINE),
        egui::StrokeKind::Inside,
    );
    p.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        cur,
        medium(12.0),
        TEXT,
    );
    let mut hit = None;
    egui::Popup::menu(&res).show(|ui| {
        for (i, s) in items.iter().enumerate() {
            if ui.selectable_label(i == at, s).clicked() {
                hit = Some(i);
            }
        }
    });
    res.on_hover_text(t(tip));
    hit
}

/// A field's label over it.
fn label(ui: &mut egui::Ui, s: &str) {
    ui.label(egui::RichText::new(t(s)).size(12.0).color(SECOND));
}

/// A line of `s` on a card in colour `c`, wrapped.
fn note(ui: &mut egui::Ui, s: &str, c: egui::Color32) {
    ui.add(egui::Label::new(egui::RichText::new(s).size(12.0).color(c)).wrap());
}

/// A statistics line on a card.
fn stat(ui: &mut egui::Ui, s: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(s)
                .font(egui::FontId::monospace(11.0))
                .color(QUIET),
        )
        .wrap(),
    );
}

impl Drop for Live {
    fn drop(&mut self) {
        self.quit.store(true, Relaxed);
        if let Some(t) = self.th.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

/// The outputs and their frame clock, owned by the output thread ([`Outs::step`]).
struct Outs {
    g: Arc<Gpu>,
    cx: stitch::Ctx,
    ctx: egui::Context,
    sh: Arc<Mutex<Sh>>,
    /// the settings applied; live (Go live pressed), and the outputs started for it: RTMP, OBS, the camera, Syphon
    set: Set,
    live: bool,
    on: [bool; 4],
    /// the OBS socket (Linux), service name (macOS) or pipe (Windows); what the Syphon servers' names end in (macOS,
    /// the test hook's `syname`)
    sock: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    syname: Option<String>,
    src: Option<Weak<Mutex<dyn Source + Send>>>,
    /// the source `step` upgraded, dropped after GATE: dropping a source's last Arc joins its media thread, whose
    /// decoders take GATE around their copies (macOS)
    held: Option<Arc<Mutex<dyn Source + Send>>>,
    asc: Option<Vec<u8>>,
    /// the frame clock: the next tick (mono ns), 0 = stopped
    next: u64,
    tx: Option<Tx>,
    obs: Option<(Server, [Out; 2])>,
    /// macOS: the Syphon servers. macOS and Windows: per size the RGBA scratch the source draws into for the plugin
    /// (and Syphon)
    #[cfg(target_os = "macos")]
    sy: Option<(Sy, [SyOut; 2])>,
    #[cfg(not(target_os = "linux"))]
    scr: [Option<(wgpu::Texture, wgpu::TextureView)>; 2],
    dec: Option<Aac>,
    /// the source whose packets `dec` decoded last: another one's restart it
    from: Option<Weak<Mutex<dyn Source + Send>>>,
    cam: Option<Cam>,
    conv: Option<Conv>,
    /// the Stream place shows (drawn within `SEEN`): its preview renders
    vis: bool,
    pv: Option<(wgpu::TextureView, [u32; 2], bool)>,
    /// the test hook's stream starts once the source shows a picture (its audio config is known then); it had one
    /// at the last pass
    pending: bool,
    ready: bool,
    grab: Option<PathBuf>,
    /// the audio heard since the last pass: per packet its start (ns; None: a restart's, `Source::audio`) and end in
    /// `ab`; their bytes
    ai: Vec<(Option<u64>, usize)>,
    ab: Vec<u8>,
    st: Stat,
    /// test hook: the state on stderr every 5 s (the window may not draw); UI frames so far
    hook: bool,
    told: Instant,
    frames: u64,
    /// held while an output runs, and on macOS while the OBS server or the Syphon servers exist live: App Nap would
    /// stretch the frame clock while the window is hidden (behind OBS, say), and the idle pass that sees a client come
    awake: Option<crate::awake::Hold>,
    /// the background behind the followed person on OBS's view source
    bgo: Option<Bgo>,
}

impl Outs {
    fn new(
        g: &Arc<Gpu>,
        cx: &stitch::Ctx,
        ctx: &egui::Context,
        sh: &Arc<Mutex<Sh>>,
        set: Set,
        sock: Option<PathBuf>,
        hook: Option<Hook>,
    ) -> Outs {
        let live = sh.lock().unwrap().live;
        let mut l = Outs {
            g: g.clone(),
            cx: cx.clone(),
            ctx: ctx.clone(),
            sh: sh.clone(),
            set,
            live,
            on: [false; 4],
            sock,
            #[cfg(target_os = "macos")]
            syname: hook.as_ref().and_then(|h| h.syname.clone()),
            src: None,
            held: None,
            asc: None,
            next: 0,
            tx: None,
            obs: None,
            #[cfg(target_os = "macos")]
            sy: None,
            #[cfg(not(target_os = "linux"))]
            scr: Default::default(),
            dec: None,
            from: None,
            cam: None,
            conv: None,
            vis: false,
            pv: None,
            pending: hook.as_ref().is_some_and(|h| h.rtmp.is_some()),
            ready: false,
            grab: None,
            ai: vec![],
            ab: vec![],
            st: Stat::default(),
            hook: hook.is_some(),
            told: Instant::now() + Duration::from_secs(5),
            frames: 0,
            awake: None,
            bgo: None,
        };
        l.apply();
        l
    }

    /// Starts and stops the outputs as Go live's set asks ([`outs`]): the test hook's stream once the source shows a
    /// picture (its audio config is known then).
    fn apply(&mut self) {
        let w = outs(&self.set, self.live);
        if w[1] != self.on[1] {
            self.obs(w[1]);
        }
        // macOS: Syphon; its servers kept across Stop retire once the card is switched off
        #[cfg(target_os = "macos")]
        {
            if w[3] != self.on[3] {
                self.sy(w[3]);
            }
            if !self.set.sy && self.sy.is_some() {
                self.syretire();
            }
        }
        if w[2] != self.on[2] {
            self.cam(w[2]);
        }
        if w[0] != self.on[0] && !(w[0] && self.pending && !self.ready) {
            self.pending = false;
            self.rtmp(w[0]);
        }
    }

    /// The OBS server (Linux: a socket, macOS: a Mach service, Windows: a named pipe) with sources `360` and `view`,
    /// while live with the card on. Dropped, it says bye to its clients; their frames (pending ones too) go with it.
    fn obs(&mut self, on: bool) {
        self.on[1] = on;
        self.st.err[1] = None;
        if !on {
            self.obs = None;
            return;
        }
        // Windows: without shared textures there is nothing to serve
        #[cfg(windows)]
        if let Err(e) = surf::check(&self.g) {
            self.st.err[1] = Some(tr!("OBS: {e}", e));
            return;
        }
        let sock = self
            .sock
            .as_deref()
            .ok_or(std::io::ErrorKind::NotFound.into());
        match sock.and_then(Server::bind) {
            Ok(mut s) => {
                for (id, name, ..) in OBS {
                    s.add(id, name);
                }
                self.obs = Some((s, Default::default()));
            }
            #[cfg(target_os = "linux")]
            Err(e) => self.st.err[1] = Some(tr!("OBS socket: {e}", e)),
            // the name is checked in by another X5Desk, or by this one (a second Live)
            #[cfg(not(target_os = "linux"))]
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                self.st.err[1] = Some(t(TAKEN).into())
            }
            #[cfg(not(target_os = "linux"))]
            Err(e) => self.st.err[1] = Some(tr!("OBS: {e}", e)),
        }
    }

    /// macOS: the Syphon servers `360` and `view` (and `syname`'s suffix), under the lock on their names. Made at Go
    /// live with the card on and kept across Stop, which clears their pictures (`syclear`) instead of retiring them:
    /// an OBS source keeps its server. Retired when the card is switched off and at the end (`syretire`). Under GATE:
    /// the cleared frames' submits.
    #[cfg(target_os = "macos")]
    fn sy(&mut self, on: bool) {
        self.on[3] = on;
        self.st.err[3] = None;
        match on {
            false if self.set.sy => return self.syclear(),
            false => return self.syretire(),
            true if self.sy.is_some() => return,
            true => {}
        }
        let g = &self.g;
        let sfx = self.syname.as_deref();
        let r = sylock(sfx).and_then(|lock| {
            let mut outs: [SyOut; 2] = Default::default();
            for (o, (_, name, ..)) in outs.iter_mut().zip(OBS) {
                let s = syphon::Server::new(g, &named(name, sfx))?;
                o.s.desc = Some(s.description());
                o.srv = Some(s);
            }
            let sy = Sy {
                _lock: lock,
                t: mono(),
                marks: 0,
            };
            Ok((sy, outs))
        });
        match r {
            Ok(x) => self.sy = Some(x),
            Err(e) => self.st.err[3] = Some(e),
        }
    }

    /// macOS, Stop with the card on: each Syphon server's picture cleared (a client keeps drawing the surface, one
    /// connecting later reads it); the servers and their lock kept. The scratch goes at the next pass unless the
    /// plugin draws into it.
    #[cfg(target_os = "macos")]
    fn syclear(&mut self) {
        let g = &self.g;
        for o in self.sy.iter_mut().flat_map(|(_, o)| o.iter_mut()) {
            if let Some(s) = &mut o.srv {
                s.clear(g);
            }
        }
    }

    /// macOS: the Syphon servers retired, each with a client connected after a cleared frame (OBS keeps drawing a
    /// retired server's surface), then the lock goes.
    #[cfg(target_os = "macos")]
    fn syretire(&mut self) {
        if let Some((sy, outs)) = self.sy.take() {
            for s in outs.into_iter().filter_map(|o| o.srv) {
                s.retire(&self.g);
            }
            drop(sy);
        }
    }

    fn cam(&mut self, on: bool) {
        self.on[2] = on;
        self.st.err[2] = None;
        // the old node goes first: the new one takes its name
        self.cam = None;
        if !on {
            return;
        }
        match pw::Cam::new(self.g.clone(), CAM, &pw::SIZES, self.set.fps) {
            Ok(cam) => {
                self.cam = Some(Cam {
                    cam,
                    fps: self.set.fps,
                    mode: None,
                    pic: None,
                    views: vec![],
                    sent: 0,
                })
            }
            Err(e) => self.st.err[2] = Some(tr!("PipeWire: {e}", e)),
        }
    }

    /// Tells OBS clients each exported source's format again (its audio or rate changed). A Syphon client has no
    /// format but the surface's.
    fn formats(&mut self) {
        let Some((s, outs)) = &mut self.obs else {
            return;
        };
        for ((id, _, w, h, _), o) in OBS.iter().zip(outs.iter()) {
            #[cfg(target_os = "linux")]
            let m = o.ring.as_ref().map(|r| r.0.imgs[0].modifier);
            #[cfg(not(target_os = "linux"))]
            let m = o.ring.as_ref().map(|_| 0);
            if let Some(m) = m {
                s.format(*id, format(m, *w, *h, self.set.fps, self.asc.as_deref()));
            }
        }
    }

    fn start(&mut self) -> Result<Tx, String> {
        let s = &self.set;
        let (_, w, h, pano) = RES[s.res];
        if s.url.trim().is_empty() {
            return Err(t("no RTMP URL").into());
        }
        let c = video::Cfg {
            codec: video::Codec::H264,
            deep: false,
            w,
            h,
            fps: [s.fps, 1],
            gop: 2 * s.fps,
            rate: Rate::Cbr(s.kbps as u64 * 1000),
            vbv: 100,
            quality: 0,
            full: false,
            chroma: 0,
        };
        let e = Encoder::new(&self.g, &c).map_err(|e| tr!("H.264 encoder: {e}", e))?;
        let [sps, pps] = &e.params[..] else {
            return Err(t("H.264 encoder: not one SPS and one PPS").into());
        };
        // the source's rate if the encoder has it, else 48 kHz; always stereo
        let rate = self
            .asc
            .as_deref()
            .and_then(|a| media::mp4::asc_info(a).ok())
            .map_or(48000, |a| if a.0 == 44100 { a.0 } else { 48000 });
        let enc =
            aacenc::Enc::new(rate, 2, AKBPS * 1000).map_err(|e| tr!("AAC encoder: {e}", e))?;
        let meta = flv::Meta {
            w,
            h,
            fps: s.fps as f64,
            vkbps: s.kbps as f64,
            rate,
            ch: 2,
            akbps: AKBPS as f64,
        };
        let cfg = rtmp::Cfg {
            meta,
            avcc: flv::avcc(sps, pps),
            asc: enc.asc().to_vec(),
            lag: 1000,
        };
        let (url, key) = dest(&s.url, &s.key);
        let r = Arc::new(Rtmp::start(url, key, cfg).map_err(|e| tr!("RTMP: {e}", e))?);
        let pic = tex(&self.g, w, h, wgpu::TextureFormat::Rgba8Unorm);
        let pv = pic.create_view(&Default::default());
        let yuv = stitch::Yuv::new(
            &self.cx,
            &pv,
            stitch::Fmt {
                deep: false,
                chroma: 0,
            },
            pano,
        )?;
        let (tx, rx) = mpsc::channel();
        let (done, err) = (Arc::new(AtomicU64::new(0)), Arc::new(Mutex::new(None)));
        let input = e.input.clone();
        let (g, r2, d2, e2) = (self.g.clone(), r.clone(), done.clone(), err.clone());
        let th = crate::gpu::spawn("rtmp encode", move || encode(g, e, rx, r2, d2, e2))
            .map_err(|e| e.to_string())?;
        Ok(Tx {
            rtmp: r,
            input,
            tx: Some(tx),
            th: Some(th),
            w,
            h,
            pano,
            pv,
            yuv,
            f: 0,
            done,
            skip: 0,
            rep: 0,
            // the tick of its first frame, so the session starts with picture and sound (the publisher drops what
            // comes before its first key frame)
            t0: match self.next {
                0 => mono(),
                n => n,
            },
            enc,
            rate,
            fed: 0,
            aud: 0,
            buf: vec![],
            cont: false,
            state: State::Connecting,
            meter: (0, Instant::now(), 0.0),
            err,
            st: Default::default(),
        })
    }

    /// Takes the screen's changes: the source, the preview, the test hook's grab, the settings and Go live (applied).
    fn sync(&mut self) {
        let set = {
            let mut s = self.sh.lock().unwrap();
            self.src.clone_from(&s.src);
            self.pv.clone_from(&s.pv);
            self.frames = s.frames;
            self.vis = s.seen.is_some_and(|t| t.elapsed() < SEEN);
            if let Some(f) = s.grab.take() {
                self.grab = Some(f);
            }
            self.live = s.live;
            (s.set != self.set).then(|| s.set.clone())
        };
        if let Some(n) = set {
            let o = std::mem::replace(&mut self.set, n);
            // the camera announces its rate when it registers, OBS gets it in each source's format
            if o.fps != self.set.fps && self.cam.is_some() {
                self.cam(true);
            }
            if o.fps != self.set.fps {
                self.formats();
            }
        }
        self.apply();
    }

    /// One pass of the output thread: the screen's changes, OBS clients, RTMP state, the source, at a tick of the
    /// frame clock a frame for every output, the audio heard since the last pass, the state for the screen. Returns
    /// how long to wait for the next one.
    ///
    /// The source stays locked only while it is asked (the UI locks it every frame): for its name and audio and, at
    /// a tick, to draw its next picture into the outputs' targets, all made ready before (DMA-BUFs acquired, a
    /// PipeWire buffer dequeued). What follows the draws runs after: conversion, encoding, sending. On macOS and
    /// Windows a frame for OBS goes out at the first pass that sees its GPU work done, which wakes the thread.
    fn step(&mut self) -> Duration {
        self.sync();
        let g = &*self.g;
        let mut watched = false;
        #[cfg(target_os = "linux")]
        if let Some((s, outs)) = &mut self.obs {
            let changed = s.poll();
            for ((id, _, w, h, _), o) in OBS.iter().zip(outs.iter_mut()) {
                o.s.on = s.watched(*id);
                // clients that still read its buffers hold their DMA-BUFs
                if !o.s.on {
                    (o.ring, o.s.m) = (None, None);
                    continue;
                }
                watched = true;
                let m = s.modifiers(*id, Fmt::Rgba.drm());
                if o.ring.as_ref().is_none_or(|r| changed && r.2 != m) {
                    o.ring = None;
                    // a client holding obs::HOLD leaves one to render into
                    match Ring::new(g, Fmt::Rgba, *w, *h, RING, &m, obs::HOLD + 1) {
                        Ok(r) => {
                            let v = r
                                .imgs
                                .iter()
                                .map(|i| i.tex.create_view(&Default::default()))
                                .collect();
                            let x = r.imgs[0].modifier;
                            s.format(*id, format(x, *w, *h, self.set.fps, self.asc.as_deref()));
                            (o.ring, o.s.m, o.s.err) = (Some((r, v, m)), Some(x), None);
                        }
                        Err(e) => o.s.err = Some(e.to_string()),
                    }
                }
            }
        }
        // macOS and Windows: the frames whose GPU work is done sent (oldest first: they complete in commit order),
        // those failed or over 2 s dropped; a ring while a client watches the source. Per size: the plugin watches,
        // Syphon does (macOS, live)
        #[cfg(not(target_os = "linux"))]
        let (pw, sw) = {
            #[cfg_attr(windows, allow(unused_mut))]
            let (mut pw, mut sw) = ([false; 2], [false; 2]);
            if let Some((s, outs)) = &mut self.obs {
                s.poll();
                for (k, ((id, _, w, h, _), o)) in OBS.iter().zip(outs.iter_mut()).enumerate() {
                    while let Some(p) = o.pend.front() {
                        match p.done.ready() {
                            Ok(false) if p.t.elapsed() < Duration::from_secs(2) => break,
                            Ok(false) => o.s.err = Some(t("GPU: a frame took over 2 s").into()),
                            Err(e) => o.s.err = Some(e),
                            Ok(true) => {
                                if let Some(r) = &o.ring {
                                    let c = s.clients(*id);
                                    let h = r.imgs[p.f.buf as usize].handle();
                                    let n = s.frame(*id, &p.f, &[h], None);
                                    o.s.sent += (n > 0) as u64;
                                    o.s.held += c.saturating_sub(n) as u64;
                                }
                            }
                        }
                        o.pend.pop_front();
                    }
                    o.s.on = s.watched(*id);
                    // clients that still read its surfaces hold them
                    if !o.s.on {
                        (o.ring, o.pend) = (None, VecDeque::new());
                        continue;
                    }
                    pw[k] = true;
                    if o.ring.is_none() {
                        // a client holding obs::HOLD leaves one to render into
                        match surf::Ring::new(g, *w, *h, obs::HOLD + 1) {
                            Ok(r) => {
                                s.format(*id, format(0, *w, *h, self.set.fps, self.asc.as_deref()));
                                (o.ring, o.s.err) = (Some(r), None);
                            }
                            Err(e) => o.s.err = Some(e),
                        }
                    }
                }
            }
            #[cfg(target_os = "macos")]
            // Syphon: kept across Stop, when nothing renders; at the marks the servers without a client made again
            if let Some((sy, outs)) = &mut self.sy {
                for (k, o) in outs.iter_mut().enumerate() {
                    o.s.on = o.srv.as_ref().is_some_and(syphon::Server::clients);
                    sw[k] = o.s.on && self.on[3];
                }
                if REMAKE.get(sy.marks).is_some_and(|&d| mono() >= sy.t + d) {
                    if sy.marks == 0 {
                        syphon::announce_request();
                    }
                    (sy.marks, sy.t) = (sy.marks + 1, mono());
                    for ((_, name, ..), o) in OBS.iter().zip(outs.iter_mut()) {
                        if o.s.on {
                            continue;
                        }
                        // the old one retires first: no two of a name
                        o.srv = None;
                        match syphon::Server::new(g, &named(name, self.syname.as_deref())) {
                            Ok(s) => (o.s.desc, o.srv) = (Some(s.description()), Some(s)),
                            Err(e) => (o.s.desc, o.s.err) = (None, Some(e)),
                        }
                    }
                }
            }
            // a size's scratch while either takes it
            for (k, x) in self.scr.iter_mut().enumerate() {
                if !pw[k] && !sw[k] {
                    *x = None;
                }
            }
            watched |= pw.iter().chain(&sw).any(|&x| x);
            (pw, sw)
        };
        // the background: while OBS shows the view (live) and the view follows someone (as of the last pass); on macOS
        // also while a Syphon client takes it
        #[cfg(target_os = "linux")]
        let shown = self.on[1] && (self.obs.as_ref()).is_some_and(|(_, o)| o[1].s.on);
        #[cfg(not(target_os = "linux"))]
        let shown = self.on[1] && pw[1] || self.on[3] && sw[1];
        if (self.set.bg != Bg::Off && shown && self.st.subj) != self.bgo.is_some() {
            self.bgo = self.bgo.is_none().then(|| Bgo::new(&self.g));
        }
        if let Some(t) = &mut self.tx {
            t.st = t.rtmp.stats();
            // a new session starts at a key frame: make one now instead of waiting for the GOP's. The first one has
            // frame 0 unless the publisher dropped video while connecting
            let lost = t.st.reconnects > 0 || t.st.drop[0] > 0;
            if t.st.state == State::Live && t.state != State::Live && lost {
                t.input.key();
            }
            t.state = t.st.state;
            let dt = t.meter.1.elapsed().as_secs_f64();
            if dt >= 1.0 {
                t.meter = (
                    t.st.bytes,
                    Instant::now(),
                    (t.st.bytes - t.meter.0) as f64 * 8e-3 / dt,
                );
            }
        }
        let out = self.tx.is_some() || watched || self.cam.is_some();
        // macOS, Windows: also while the OBS server or the Syphon servers are live, unwatched, for the client that
        // connects
        #[cfg(target_os = "linux")]
        let nap = out;
        #[cfg(windows)]
        let nap = out || self.obs.is_some();
        #[cfg(target_os = "macos")]
        let nap = out || self.obs.is_some() || self.on[3] && self.sy.is_some();
        if nap != self.awake.is_some() {
            self.awake = nap.then(crate::awake::hold);
        }
        let on = out || self.vis;
        let (now, period) = (mono(), 1_000_000_000 / self.set.fps as u64);
        if !on {
            self.next = 0;
        } else if now > self.next + 4 * period {
            // a stall of more than a few frames skips ahead on the grid instead of catching up
            let k = (now - self.next) / period;
            self.st.missed += (self.next > 0) as u64 * k;
            self.next = match self.next {
                0 => now,
                n => n + k * period,
            };
        }
        let due = (on && now >= self.next).then(|| {
            self.next += period;
            self.next - period
        });
        // Syphon carries no sound: a source only it takes decodes none
        #[cfg(target_os = "linux")]
        let aud = self.tx.is_some() || watched;
        #[cfg(not(target_os = "linux"))]
        let aud = self.tx.is_some() || pw.iter().any(|&x| x);
        let src = self.src.as_ref().and_then(Weak::upgrade);
        self.held = src.clone();
        let Outs {
            tx,
            obs,
            #[cfg(target_os = "macos")]
            sy,
            #[cfg(not(target_os = "linux"))]
            scr,
            cam,
            conv,
            vis,
            pv,
            grab,
            ready: was,
            asc,
            from,
            ai,
            ab,
            st,
            set,
            bgo,
            ..
        } = self;
        // the targets (view, size, 360): RTMP, OBS 360 and view (macOS: the scratch, Syphon's too), the camera, the
        // preview, the test hook's grabs
        let mut tg: [Option<(wgpu::TextureView, [u32; 2], bool)>; 7] = Default::default();
        let (mut rt, mut ob, mut cf) = (None, [None; 2], None);
        // per size, Syphon publishes the scratch this tick (macOS)
        #[cfg(not(target_os = "linux"))]
        let mut sk = [false; 2];
        // an output short of GPU time this tick (`Source::strained`)
        let mut strained = false;
        // Linux: how long after its submit a frame still in flight counts as late, as macOS's `gpu_bound`
        #[cfg(target_os = "linux")]
        let half = Duration::from_nanos(period / 2);
        if due.is_some() {
            if let Some(t) = tx.as_mut() {
                match t.f - t.done.load(Relaxed) < video::encode::SLOTS as u64 {
                    true => (tg[0], rt) = (Some((t.pv.clone(), [t.w, t.h], t.pano)), Some(t)),
                    false => {
                        t.skip += 1;
                        strained |= copy_bound(t.input.filled(), t.f);
                    }
                }
            }
            // DMA-BUFs and PipeWire buffers only while the source has a picture (it had one at the last pass): without
            // one they go back unused, and their acquire submits would only keep the queue busy
            #[cfg(target_os = "linux")]
            if let Some((s, outs)) = obs.as_mut().filter(|_| *was) {
                for (k, ((id, _, w, h, pano), o)) in OBS.iter().zip(outs.iter_mut()).enumerate() {
                    let Some((r, v, _)) = &mut o.ring else {
                        continue;
                    };
                    strained |= r.imgs.iter().any(|i| i.late(half));
                    let Some(i) = r.next(|i| s.busy(*id, i as u32)) else {
                        o.s.skip += 1;
                        continue;
                    };
                    match r.imgs[i].acquire() {
                        Ok(()) => {
                            (ob[k], tg[1 + k]) = (Some(i), Some((v[i].clone(), [*w, *h], *pano)))
                        }
                        Err(e) => o.s.err = Some(e.to_string()),
                    }
                }
            }
            // macOS, Windows: the plugin's next free slot (none held by a client nor pending), and the size's scratch,
            // which the source draws once for the plugin and Syphon both. No wait for a reader: a client's done means
            // OBS is past it
            #[cfg(not(target_os = "linux"))]
            if *was {
                for (k, &(id, _, w, h, pano)) in OBS.iter().enumerate() {
                    let plug = obs.as_mut().and_then(|(s, outs)| {
                        let o = &mut outs[k];
                        let i = slot(o.ring.as_mut()?, |b| s.busy(id, b), &o.pend);
                        // every slot held or pending, as Linux's skip
                        o.s.skip += i.is_none() as u64;
                        strained |= gpu_bound(&o.pend, Duration::from_nanos(period));
                        i
                    });
                    if plug.is_some() || sw[k] {
                        let (_, v) = scr[k].get_or_insert_with(|| {
                            let t = tex(g, w, h, wgpu::TextureFormat::Rgba8Unorm);
                            let v = t.create_view(&Default::default());
                            (t, v)
                        });
                        (ob[k], sk[k], tg[1 + k]) = (plug, sw[k], Some((v.clone(), [w, h], pano)));
                    }
                }
            }
            if let Some(Cam {
                cam: c,
                mode,
                pic,
                views,
                sent,
                ..
            }) = cam.as_mut().filter(|_| *was)
            {
                #[cfg(target_os = "linux")]
                {
                    strained |= c.late(half);
                }
                match c.dequeue() {
                    Ok(Some(fr)) => {
                        let m = fr.mode;
                        if *mode != Some(m) {
                            (*mode, *pic) = (Some(m), None);
                        }
                        // the images of buffers PipeWire dropped (a new format, a new consumer)
                        views.retain(|v| Arc::strong_count(&v.0) > 1);
                        let k = match views.iter().position(|v| Arc::ptr_eq(&v.0, &fr.img)) {
                            Some(k) => k,
                            None => {
                                use wgpu::TextureAspect as A;
                                let t = &fr.img.tex;
                                let v = match m.fmt {
                                    Fmt::Nv12 => vec![view(t, A::Plane0), view(t, A::Plane1)],
                                    _ => vec![view(t, A::All)],
                                };
                                views.push((fr.img.clone(), v));
                                views.len() - 1
                            }
                        };
                        // RGBA straight into the buffer's image, the others through the conversion
                        let t = match m.fmt {
                            Fmt::Rgba => views[k].1[0].clone(),
                            _ => pic
                                .get_or_insert_with(|| {
                                    tex(g, m.w, m.h, wgpu::TextureFormat::Rgba8Unorm)
                                        .create_view(&Default::default())
                                })
                                .clone(),
                        };
                        tg[3] = Some((t, [m.w, m.h], m.w == 2 * m.h));
                        cf = Some((fr, k, views, pic, sent));
                    }
                    Ok(None) => {}
                    Err(e) => st.err[2] = Some(tr!("PipeWire frame: {e}", e)),
                }
            }
            // the preview shows the view (RTMP off) as OBS's view source gets it once a mask applies: drawn below from
            // that frame, not by the source; a frame OBS skipped leaves the last one (macOS: the view's scratch)
            #[cfg(target_os = "linux")]
            let drawn = ob[1].is_some();
            #[cfg(not(target_os = "linux"))]
            let drawn = tg[2].is_some();
            if *vis && (set.rtmp || !drawn || !bgo.as_ref().is_some_and(Bgo::on)) {
                tg[4] = pv.clone();
            }
        }
        let gt = (grab.is_some() && *was)
            .then(|| OBS.map(|(.., w, h, _)| tex(g, w, h, wgpu::TextureFormat::Rgba8Unorm)));
        for (k, t) in gt.iter().flatten().enumerate() {
            let v = t.create_view(&Default::default());
            tg[5 + k] = Some((v, [t.width(), t.height()], OBS[k].4));
        }
        // the followed subject's box on the view drawn (asked only for the background); `re`: another source's packets
        // follow
        let (mut ready, mut ac, mut sb, mut re) = (false, false, None, false);
        match &src {
            None => st.name = None,
            Some(m) => {
                let mut s = m.lock().unwrap();
                let n = s.name();
                if st.name.as_deref() != Some(n) {
                    st.name = Some(n.into());
                }
                let a = s.asc();
                if a != asc.as_deref() {
                    *asc = a.map(<[u8]>::to_vec);
                    ac = true;
                }
                if strained {
                    s.strained();
                }
                if let Some(d) = due {
                    s.tick(d);
                }
                ready = s.ready();
                for (v, size, pano) in tg.iter().flatten().filter(|_| ready) {
                    s.draw(v, *size, *pano);
                }
                if set.bg != Bg::Off {
                    sb = s.subject([OBS[1].2, OBS[1].3]);
                }
                if aud {
                    // a source that does not restart there (the webcam, a player paused meanwhile) must not have its
                    // first packet decoded on the overlap of another's last
                    let w = Arc::downgrade(m);
                    if from.as_ref().is_none_or(|f| !Weak::ptr_eq(f, &w)) {
                        (*from, re) = (Some(w), true);
                    }
                    s.audio(&mut |ns, p| {
                        ab.extend_from_slice(p);
                        ai.push((ns, ab.len()));
                    });
                }
            }
        }
        // the last reference to a player the UI closed may be this one
        drop(src);
        st.subj = sb.is_some();
        // the OBS view's background (`Bgo`)
        let back = match set.bg {
            Bg::Blur => effects::Back::Blur(set.bgr / 100.0),
            _ => effects::Back::Clear,
        };
        let mut bga = false;
        if let Some(d) = due {
            match ready {
                true => {
                    let (l, m) = (now - d, &mut st.made);
                    *m = (m.0 + 1, m.1 + (l > period) as u64, m.2.max(l));
                }
                false => st.missed += 1,
            }
            // without a picture (a seek) RTMP repeats its last frame, the others keep showing theirs
            if let Some(t) = rt.filter(|t| ready || t.f > 0) {
                let mut e = g.device.create_command_encoder(&Default::default());
                // the converter's buffer still holds the last frame
                if ready {
                    t.yuv.encode(&mut e);
                }
                let sent = t.input.acquire(g, t.f).and_then(|_| {
                    let cb = t.input.copy_buffer(g, &t.yuv.buf, 0, t.yuv.pitch, t.f)?;
                    g.queue.submit([e.finish(), cb]);
                    t.input.release(g, t.f);
                    Ok(())
                });
                match sent {
                    Ok(()) => {
                        let ms = (d.saturating_sub(t.t0) / 1_000_000) as u32;
                        if t.tx.as_ref().is_some_and(|x| x.send(ms).is_ok()) {
                            t.f += 1;
                            t.rep += !ready as u64;
                        }
                    }
                    Err(video::Error::Full) => t.skip += 1,
                    Err(e) => *t.err.lock().unwrap() = Some(tr!("encoder input: {e}", e)),
                }
            }
            // DMA-BUFs: Linux
            #[cfg(target_os = "linux")]
            if let Some((s, outs)) = obs.as_mut().filter(|_| ready) {
                for (k, ((id, _, w, h, _), o)) in OBS.iter().zip(outs.iter_mut()).enumerate() {
                    let (Some(i), Some((r, vs, _))) = (ob[k], &o.ring) else {
                        continue;
                    };
                    let img = &r.imgs[i];
                    // the view with the background behind the person the view follows
                    if let Some(b) = bgo.as_mut().filter(|_| k == 1 && sb.is_some()) {
                        bga = b.frame(g, conv, &img.tex, &vs[i], sb.flatten(), &back);
                    }
                    let sf = match img.release() {
                        Ok(f) => f,
                        Err(e) => {
                            o.s.err = Some(e.to_string());
                            continue;
                        }
                    };
                    let mut f = Frame {
                        ts: d,
                        modifier: img.modifier,
                        w: *w,
                        h: *h,
                        fourcc: Fmt::Rgba.drm(),
                        buf: i as u32,
                        ..Default::default()
                    };
                    for (k, p) in img.planes.iter().enumerate() {
                        (f.off[k], f.stride[k]) = (p.off, p.stride);
                    }
                    let fd = [img.fd.as_fd(); 4];
                    let c = s.clients(*id);
                    let n = s.frame(*id, &f, &fd[..img.planes.len()], Some(sf.as_fd()));
                    o.s.sent += (n > 0) as u64;
                    o.s.held += c.saturating_sub(n) as u64;
                }
            }
            // macOS and Windows, per size drawn: the view's background on its scratch, once for both; the plugin's slot
            // converted from it ("rgb" into Bgra8Unorm, alpha kept), its frame pending until that GPU work is done;
            // Syphon published from it. All on wgpu's queue after the draws' submits, which they follow there
            #[cfg(not(target_os = "linux"))]
            if ready {
                for (k, &(_, _, w, h, _)) in OBS.iter().enumerate() {
                    let Some((t, v)) = scr[k].as_ref().filter(|_| ob[k].is_some() || sk[k]) else {
                        continue;
                    };
                    if let Some(b) = bgo.as_mut().filter(|_| k == 1 && sb.is_some()) {
                        bga = b.frame(g, conv, t, v, sb.flatten(), &back);
                    }
                    if let (Some(i), Some((_, outs))) = (ob[k], obs.as_mut())
                        && let Some(r) = outs[k].ring.as_ref()
                    {
                        let img = &r.imgs[i];
                        #[cfg(windows)]
                        img.acquire(g);
                        let mut e = g.device.create_command_encoder(&Default::default());
                        let c = conv.get_or_insert_with(|| Conv::new(g));
                        c.encode(g, &mut e, v, std::slice::from_ref(&img.view), 0);
                        g.queue.submit([e.finish()]);
                        match img.release(g, &thread::current()) {
                            Ok(done) => {
                                let f = Frame {
                                    ts: d,
                                    w,
                                    h,
                                    fourcc: OBS_FMT.drm(),
                                    buf: i as u32,
                                    ..img.layout()
                                };
                                outs[k].pend.push_back(Pend {
                                    f,
                                    done,
                                    t: Instant::now(),
                                });
                            }
                            Err(e) => outs[k].s.err = Some(e),
                        }
                    }
                    #[cfg(target_os = "macos")]
                    if sk[k]
                        && let Some((_, so)) = sy.as_mut()
                        && let Some(srv) = &mut so[k].srv
                    {
                        match srv.publish(g, t) {
                            Ok(()) => so[k].s.sent += 1,
                            Err(e) => so[k].s.err = Some(e),
                        }
                    }
                }
            }
            if let (Some(b), Some((v, ..))) = (
                bgo.as_ref().filter(|_| bga && !set.rtmp),
                pv.as_ref().filter(|_| *vis),
            ) {
                let mut e = g.device.create_command_encoder(&Default::default());
                let c = conv.get_or_insert_with(|| Conv::new(g));
                c.encode(g, &mut e, &b.pv, std::slice::from_ref(v), 4);
                g.queue.submit([e.finish()]);
            }
        }
        // unless drawn, the frame goes back to PipeWire unused
        if let (Some((fr, k, views, pic, sent)), Some(d)) = (cf.filter(|_| ready), due) {
            if let Some(p) = pic.as_ref().filter(|_| fr.mode.fmt != Fmt::Rgba) {
                let cv = conv.get_or_insert_with(|| Conv::new(g));
                let mut e = g.device.create_command_encoder(&Default::default());
                let v = &views[k].1;
                cv.encode(g, &mut e, p, v, (v.len() == 2) as usize);
                g.queue.submit([e.finish()]);
            }
            match fr.queue(d) {
                Ok(()) => *sent += 1,
                Err(e) => st.err[2] = Some(tr!("PipeWire frame: {e}", e)),
            }
        }
        if let Some(ts) = gt.filter(|_| ready)
            && let Some(f) = grab.take()
        {
            // the view as OBS gets it, its background on (alpha kept)
            if let Some(b) = bgo.as_ref().filter(|_| bga) {
                let mut e = g.device.create_command_encoder(&Default::default());
                let v = ts[1].create_view(&Default::default());
                let c = conv.get_or_insert_with(|| Conv::new(g));
                c.encode(g, &mut e, &b.pv, &[v], 3);
                g.queue.submit([e.finish()]);
            }
            let stem = f.file_stem().unwrap_or_default().to_string_lossy();
            for (t, (_, name, w, h, _)) in ts.iter().zip(OBS) {
                let px = stitch::read_texture(&g.device, &g.queue, t);
                let p = f.with_file_name(format!("{stem}-{name}.png"));
                match crate::png::write(&p, w, h, &px) {
                    Ok(()) => eprintln!("x5desk: {name} picture → {}", p.display()),
                    Err(e) => eprintln!("x5desk: {}: {e}", p.display()),
                }
            }
        }
        if ac {
            // the audio's decoder, its rate for the screen: a track it refuses is no sound, and the screen says so
            let d = self.asc.as_deref().map(Aac::new);
            self.st.rate = d.as_ref().and_then(|d| d.as_ref().ok()).map(|d| d.rate);
            self.st.refused = matches!(d, Some(Err(_)));
            self.dec = d.and_then(Result::ok);
            self.formats();
        }
        if re && let Some(d) = &mut self.dec {
            d.reset();
        }
        (self.ready, self.st.ready) = (ready, ready);
        if aud {
            self.audio(now);
        }
        if due.is_some() && self.vis {
            self.ctx.request_repaint();
        }
        self.publish();
        self.tell();
        match on {
            true => Duration::from_nanos(self.next.saturating_sub(mono())),
            false => IDLE,
        }
    }

    /// The audio heard since the last pass (`ai`, `ab`), decoded once on two channels ([`hear`], the decoder made
    /// when the source's ASC changed, restarted where the source's packets do and where another source's follow): to
    /// the RTMP stream on its timeline (silence where none came, at `now`), f32 to OBS.
    fn audio(&mut self, now: u64) {
        let Outs {
            tx,
            obs,
            dec,
            ai,
            ab,
            ..
        } = self;
        let mut ob = obs
            .as_mut()
            .filter(|(s, _)| OBS.iter().any(|o| s.watched(o.0)));
        let mut rt = tx.as_mut();
        if let Some(d) = dec.as_mut() {
            let mut at = 0;
            for &(ns, end) in ai.iter() {
                let (pkt, rate) = (&ab[at..end], d.rate);
                at = end;
                let Some((ns, x)) = hear(d, ns, pkt) else {
                    continue;
                };
                if let Some(t) = rt.as_deref_mut().filter(|t| t.rate == rate) {
                    t.pcm(ns, x);
                }
                if let Some((s, _)) = ob.as_deref_mut() {
                    for (id, ..) in OBS {
                        if s.watched(id) {
                            s.audio(id, ns, rate, 2, x);
                        }
                    }
                }
            }
        }
        ai.clear();
        ab.clear();
        if let Some(t) = rt {
            t.quiet(now);
        }
    }

    fn rtmp(&mut self, on: bool) {
        self.on[0] = on;
        self.st.err[0] = None;
        // the publisher may take rtmp::STOP to send what's queued: not on this thread
        if let Some(t) = self.tx.take() {
            drop(crate::gpu::spawn("rtmp stop", move || drop(t)).expect("rtmp stop thread"))
        }
        if on {
            match self.start() {
                Ok(t) => self.tx = Some(t),
                Err(e) => self.st.err[0] = Some(e),
            }
        }
    }

    /// Hands the screen the outputs' state.
    fn publish(&mut self) {
        let st = &mut self.st;
        st.rtmp = self.tx.as_ref().map(|t| Rs {
            st: t.st.clone(),
            kbps: t.meter.2,
            f: t.f,
            skip: t.skip,
            rep: t.rep,
            t0: t.t0,
            rate: t.rate,
            err: t.err.lock().unwrap().clone(),
        });
        st.obs = self
            .obs
            .as_ref()
            .map(|(_, o)| [o[0].s.clone(), o[1].s.clone()]);
        #[cfg(target_os = "macos")]
        {
            st.sy = (self.sy.as_ref()).map(|(_, o)| [o[0].s.clone(), o[1].s.clone()]);
        }
        st.bg = self.bgo.as_ref().map(Bgo::stat);
        st.cam = self.cam.as_ref().map(|c| Cs {
            node: c.cam.node(),
            mode: c.cam.mode(),
            fps: c.fps,
            sent: c.sent,
            err: c.cam.error(),
        });
        let st = st.clone();
        self.sh.lock().unwrap().st = st;
    }

    /// Test hook: the outputs' state on stderr every 5 s.
    fn tell(&mut self) {
        if !self.hook || Instant::now() < self.told {
            return;
        }
        self.told += Duration::from_secs(5);
        let m = &self.st.made;
        let mut s = format!(
            "x5desk live: {} UI frames; clock {} made, {} late (max {:.0} ms), {} missed",
            self.frames,
            m.0,
            m.1,
            m.2 as f64 / 1e6,
            self.st.missed
        );
        if let Some(t) = &self.tx {
            let st = &t.st;
            let _ = write!(
                s,
                "; RTMP {:?} sent {} video {} audio, {} repeated, dropped {} network {} encoder, reconnects {}",
                st.state, st.sent[0], st.sent[1], t.rep, st.drop[0], t.skip, st.reconnects
            );
        }
        if let Some((_, outs)) = &self.obs {
            for ((_, name, ..), o) in OBS.iter().zip(outs) {
                let _ = write!(
                    s,
                    "; OBS {name} sent {} skipped {} missed {}",
                    o.s.sent, o.s.skip, o.s.held
                );
            }
        }
        #[cfg(target_os = "macos")]
        if let Some((_, outs)) = &self.sy {
            for ((_, name, ..), o) in OBS.iter().zip(outs) {
                let _ = write!(
                    s,
                    "; Syphon {name} {} sent {} {}",
                    if o.s.on { "watched" } else { "not watched" },
                    o.s.sent,
                    o.s.desc.as_ref().map_or(String::new(), syphon::Desc::uuid)
                );
            }
        }
        if let Some(c) = &self.cam {
            let _ = write!(s, "; camera sent {}", c.sent);
        }
        if let Some(b) = &self.st.bg {
            let _ = write!(
                s,
                "; background {:?}: {} masks, {} frames with one, {} without (none yet), mask ms under BURN \
                 (p50, p99, max) {:?}, waiting for BURN {:?}{}",
                self.set.bg,
                b.masks,
                b.n[0],
                b.n[1],
                b.ms[0],
                b.ms[1],
                b.err
                    .as_ref()
                    .map_or(String::new(), |e| format!(", failed: {e}"))
            );
        }
        eprintln!("{s}");
    }
}

/// macOS: at the end (Live dropped, also by Cmd-Q: eframe drops the app on exit) the Syphon servers clear their
/// pictures and retire, as when the card is switched off. Their submits under GATE, as `step`'s. The plugin's pending
/// frames go with `obs` (a completed handler that later wakes the ended thread does nothing).
#[cfg(target_os = "macos")]
impl Drop for Outs {
    fn drop(&mut self) {
        let _g = crate::GATE.read();
        self.syretire();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use child::Only;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd;

    #[test]
    fn settings() {
        let s = Set {
            url: "rtmp://a.example/live".into(),
            key: "abc\ndef".into(),
            res: 2,
            fps: 60,
            kbps: 9000,
            rtmp: false,
            obs: false,
            cam: true,
            // Syphon's switch is kept on macOS only
            sy: cfg!(target_os = "macos"),
            bg: Bg::Blur,
            bgr: 2.25,
        };
        let t = Set::parse(&s.text());
        assert_eq!(
            t,
            Set {
                key: "abcdef".into(),
                ..s.clone()
            }
        );
        // elsewhere the file is as before Syphon, and a `syphon=1` in it starts nothing
        assert_eq!(s.text().contains("\nsyphon=1\n"), cfg!(target_os = "macos"));
        if !cfg!(target_os = "macos") {
            assert!(!s.text().contains("syphon") && s.text().ends_with("\nbgr=2.25\n"));
        }
        let sy = Set::parse("syphon=1\n");
        assert!(sy.sy && !Set::default().sy);
        assert_eq!(outs(&sy, true)[3], cfg!(target_os = "macos"));
        // out of range values fall back; a file from before the background has it off
        let t = Set::parse("res=9\nfps=31\nkbps=1\nobs=0\nbg=green\nbgr=9\n");
        assert_eq!(
            (t.res, t.fps, t.kbps, t.rtmp, t.obs, t.cam, t.bg, t.bgr),
            (2, 30, 500, false, false, false, Bg::Off, BGR[1])
        );
        let t = Set::parse("obs=1\nbg=clear\n");
        assert_eq!((t.bg, t.bgr), (Bg::Clear, 1.5));
        assert_eq!(Set::parse("obs=1\n").bg, Bg::Off);
        // a file from before RTMP's switch: on when it holds a URL
        assert!(Set::parse("url=rtmp://a.example/live/k\nobs=1\n").rtmp);
        assert!(!Set::parse("url= \n").rtmp);
        let d = Rm(std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-live-{}", std::process::id())));
        let f = d.0.join("live");
        // an existing directory and file with looser permissions end up owner-only too
        std::fs::create_dir_all(&d.0).unwrap();
        std::fs::write(&f, "").unwrap();
        #[cfg(unix)]
        {
            let mode =
                |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
            mode(&d.0, 0o755).unwrap();
            mode(&f, 0o644).unwrap();
        }
        s.save(&f).unwrap();
        #[cfg(unix)]
        {
            let got = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((got(&d.0), got(&f)), (0o700, 0o600));
        }
        assert_eq!(
            Set::parse(&std::fs::read_to_string(&f).unwrap()).key,
            "abcdef"
        );
    }

    /// A stream key in the URL (key field empty) is its last path segment after the app, trailing '/' ignored; a URL
    /// with the app only has none.
    #[test]
    fn key_in_url() {
        for (u, k) in [
            (
                "rtmp://a.example/live2/abcd-efgh-ijkl",
                Some("abcd-efgh-ijkl"),
            ),
            ("rtmp://a.example:1935/app/inst/k3y?x=1", Some("k3y?x=1")),
            ("rtmp://[::1]/app/key", Some("key")),
            ("rtmps://a.example/app/s3cr3t/", Some("s3cr3t")),
            ("rtmp://a.example/app/s3cr3t//", Some("s3cr3t")),
            ("rtmp://a.example/app", None),
            ("rtmp://a.example/app/", None),
            ("rtmp://a.example/app//", None),
            ("rtmp://a.example//", None),
            ("rtmp://a.example", None),
            ("", None),
        ] {
            assert_eq!(kat(u).map(|r| &u[r]), k, "{u}");
        }
    }

    /// The URL field masks the key the stream goes with, also with whitespace around the URL (the start trims it),
    /// keeping its character count; a URL without a key shows as it is.
    #[test]
    fn masked() {
        for (u, m) in [
            (
                "rtmps://a.example/app/s3cr3t/ ",
                "rtmps://a.example/app/••••••/ ",
            ),
            (
                " rtmp://a.example/app/s3cr3t\t",
                " rtmp://a.example/app/••••••\t",
            ),
            (
                "rtmp://a.example/app/s3cr3t// \n",
                "rtmp://a.example/app/••••••// \n",
            ),
            ("rtmp://a.example/app/k3y", "rtmp://a.example/app/•••"),
            ("rtmp://a.example/app/ ", "rtmp://a.example/app/ "),
            ("rtmp://a.example/app", "rtmp://a.example/app"),
        ] {
            assert_eq!(mask(u), m, "{u:?}");
            // the key the stream goes with is the one hidden
            let k = dest(u, "").1;
            assert!(
                k.is_empty() == (m == u) && (k.is_empty() || !m.contains(k)),
                "{u:?}"
            );
        }
        assert_eq!(
            dest("rtmps://a.example/app/s3cr3t/ ", ""),
            ("rtmps://a.example/app", "s3cr3t")
        );
        assert_eq!(
            dest(" rtmp://a.example/app/ ", " k "),
            ("rtmp://a.example/app/", "k")
        );
    }

    /// A URL with the app but nothing after it, the key field empty: the Live screen says the key is missing, quoting
    /// the server only.
    #[test]
    fn no_key() {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        // no audio
        let p = pat(&g, Path::new("/nonexistent"));
        for u in ["rtmp://127.0.0.1:9/app/", "rtmp://127.0.0.1:9/app "] {
            let hook = Hook {
                rtmp: Some(u.into()),
                ..Default::default()
            };
            let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
            l.tick(Some(p.clone() as Src));
            let t = Instant::now();
            let e = loop {
                if let Some(e) = l.sh.lock().unwrap().st.err[0].clone() {
                    break e;
                }
                assert!(t.elapsed() < Duration::from_secs(10), "{u}: no error");
                thread::sleep(Duration::from_millis(10));
            };
            assert_eq!(e, "RTMP: no stream key: rtmp://127.0.0.1:9", "{u}");
        }
    }

    /// Every size and rate the screen offers gets an H.264 encoder (level, size and bitrate limits).
    #[test]
    fn encoders() {
        let g = Gpu::new().unwrap();
        let mut bad = vec![];
        for (name, w, h, _) in RES {
            for fps in FPS {
                let c = video::Cfg {
                    codec: video::Codec::H264,
                    deep: false,
                    w,
                    h,
                    fps: [fps, 1],
                    gop: 2 * fps,
                    rate: Rate::Cbr(50_000_000),
                    vbv: 100,
                    quality: 0,
                    full: false,
                    chroma: 0,
                };
                if let Err(e) = Encoder::new(&g, &c) {
                    bad.push(format!("{name} at {fps} fps: {e}"));
                }
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }

    fn samples() -> Option<PathBuf> {
        let d = std::env::var_os("X5_SAMPLES").map(PathBuf::from);
        if d.is_none() {
            eprintln!("X5_SAMPLES not set: skipping");
        }
        d
    }

    fn out(name: &str) -> PathBuf {
        std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-{}-{name}", std::process::id()))
    }

    /// A directory of the test's: dropping it removes it with what it holds, also when the test fails.
    struct Rm(PathBuf);

    impl Drop for Rm {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A test tool's process and the file it writes: dropping it kills and reaps the one, then removes the other,
    /// also when the test fails.
    struct Kid(std::process::Child, PathBuf);

    impl Kid {
        /// Spawns `c`. The child also gets SIGKILL when this thread ends, so a test process that dies without
        /// unwinding (killed, aborted) leaves no listener behind.
        #[cfg(unix)]
        fn new(c: &mut std::process::Command, f: &Path) -> Kid {
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                let pp = std::process::id();
                // only async-signal-safe calls between fork and exec
                unsafe {
                    c.pre_exec(move || {
                        #[cfg(target_os = "linux")]
                        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                        if libc::getppid() as u32 != pp {
                            libc::_exit(1);
                        }
                        Ok(())
                    })
                };
            }
            Kid(c.spawn().unwrap(), f.into())
        }

        /// Spawns `c`; with no fork to hook, a test process that dies without unwinding can leave its listener.
        #[cfg(not(unix))]
        fn new(c: &mut std::process::Command, f: &Path) -> Kid {
            Kid(c.spawn().unwrap(), f.into())
        }
    }

    impl Drop for Kid {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
            let _ = std::fs::remove_file(&self.1);
        }
    }

    /// Every packet heard once, in order, each when the clock passes its start and timed by it; a seek or a jump
    /// restarts at the clock (the unheard packets before: `tap_restarts`).
    #[test]
    fn tap() {
        let Some(d) = samples() else { return };
        let mut t = Tap::open(&d.join("v635.insv")).unwrap();
        let tr = t.m.tracks[t.t].clone();
        let ts = tr.timescale as f64;
        let start = |i: usize| tr.samples[i].dts as f64 / ts;
        let base = 1_000_000_000_000u64;
        let mut got = vec![];
        let run = |t: &mut Tap, a: f64, b: f64, got: &mut Vec<(u64, f64, usize)>| {
            let mut c = a;
            while c < b {
                let now = base + (c * 1e9) as u64;
                t.take(c, now, &mut |ns, p| {
                    got.extend(ns.map(|ns| (ns, c, p.len())))
                });
                c += 0.016;
            }
        };
        run(&mut t, 0.0, 2.0, &mut got);
        let n = tr
            .samples
            .iter()
            .filter(|s| s.dts as f64 / ts <= 1.999)
            .count();
        assert!(n > 80 && got.len().abs_diff(n) <= 1, "{} of {n}", got.len());
        for (i, &(ns, c, len)) in got.iter().enumerate() {
            assert_eq!(len, tr.samples[i].size as usize);
            // handed out within one step of its start, timed at its start
            assert!(c >= start(i) && c < start(i) + 0.0161, "packet {i} at {c}");
            assert!(
                (ns as f64 - base as f64 - start(i) * 1e9).abs() < 2e3,
                "packet {i}"
            );
        }
        // back to 0.5 s: from the first packet starting there
        got.clear();
        run(&mut t, 0.5, 0.6, &mut got);
        let k = tr.samples.partition_point(|s| (s.dts as f64) < 0.5 * ts);
        assert_eq!(got[0].2, tr.samples[k].size as usize);
        assert!((got[0].0 as f64 - base as f64 - start(k) * 1e9).abs() < 2e3);
        // a jump forward over 0.5 s skips what lies between
        got.clear();
        run(&mut t, 3.0, 3.05, &mut got);
        let k = tr.samples.partition_point(|s| (s.dts as f64) < 3.0 * ts);
        assert!((got[0].0 as f64 - base as f64 - start(k) * 1e9).abs() < 2e3);
        // a seek to 1 s holds the clock there (40 ms here) until its frame shows: nothing is heard meanwhile, and the
        // packets after are timed from when it moves again
        got.clear();
        for i in 0..3 {
            t.take(1.0, base + 3_100_000_000 + i * 16_000_000, &mut |ns, p| {
                got.extend(ns.map(|ns| (ns, 1.0, p.len())))
            });
        }
        assert!(got.is_empty());
        let resume = base as f64 + 3.14e9;
        let mut c = 1.016;
        while c < 1.1 {
            t.take(c, (resume + (c - 1.0) * 1e9) as u64, &mut |ns, p| {
                got.extend(ns.map(|ns| (ns, c, p.len())))
            });
            c += 0.016;
        }
        let k = tr.samples.partition_point(|s| (s.dts as f64) < 1.0 * ts);
        assert_eq!(got[0].2, tr.samples[k].size as usize);
        assert!((got[0].0 as f64 - resume - (start(k) - 1.0) * 1e9).abs() < 2e3);
        // a clock that moves in 20 ms device buffers, read every 16 ms: the times stay evenly spaced
        let mut t = Tap::open(&d.join("v635.insv")).unwrap();
        got.clear();
        let mut c = 0.0;
        while c < 2.0 {
            let k = (c / 0.02f64).floor() * 0.02;
            t.take(k, base + (c * 1e9) as u64, &mut |ns, _| {
                got.extend(ns.map(|ns| (ns, c, 0)))
            });
            c += 0.016;
        }
        let dur = tr.samples[0].dur as f64 / ts * 1e9;
        let dev = got[8..]
            .windows(2)
            .map(|w| (w[1].0 as f64 - w[0].0 as f64 - dur).abs())
            .fold(0.0, f64::max);
        println!(
            "tap: {n} packets in 2 s at {} Hz, each handed out within 16 ms of its start; on a 20 ms stepped clock \
             spaced {:.2} ms ± {:.2} ms",
            tr.timescale,
            dur / 1e6,
            dev / 1e6
        );
        assert!(dev < 2e6);
    }

    /// After every jump (the first call, a seek back, a jump forward over 0.5 s, a loop to the start) the tap hands the
    /// packet before the first heard, unheard (before the track's first: an empty one), and nowhere else; on the
    /// outputs' decoder ([`hear`]) every packet heard is bit-exact with a decode from the track's start, so none
    /// decodes on the overlap of a packet from elsewhere. The sound: the workspace encoder's stereo.
    #[test]
    fn tap_restarts() {
        let p = out("tap-restarts.m4a");
        let asc = media::synth::m4a(&p, &[500.0, 700.0]);
        let mut t = Tap::open(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        let tr = t.m.tracks[t.t].clone();
        let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        let (mut d, mut b) = (Aac::new(&asc).unwrap(), vec![]);
        let pkts: Vec<Vec<u8>> = (tr.samples.iter())
            .map(|s| t.m.read(s, &mut b).map(|_| b.clone()).unwrap())
            .collect();
        let want: Vec<_> = pkts.iter().map(|x| bits(d.stereo(x).unwrap())).collect();
        let base = 1_000_000_000_000u64;
        let mut d = Aac::new(&asc).unwrap();
        // the clock from `a` to `b` s in 16 ms steps: the packets heard (by their time) and the unheard ones' bytes
        let mut play = |t: &mut Tap, a: f64, b: f64| {
            let (mut got, mut c) = (vec![], a);
            while c < b {
                t.take(
                    c,
                    base + (c * 1e9) as u64,
                    &mut |ns, x| match hear(&mut d, ns, x) {
                        Some((at, y)) => {
                            let k = ((at - base) as f64 * 48e-6 / 1024.0).round() as usize;
                            assert_eq!(bits(y), want[k], "packet {k} heard at {c} s");
                            got.push(Ok(k));
                        }
                        None => {
                            assert_eq!(ns, None, "a packet refused");
                            got.push(Err(x.to_vec()));
                        }
                    },
                );
                c += 0.016;
            }
            got
        };
        for (a, b) in [(0.0, 0.6), (0.3, 0.5), (1.2, 1.4), (0.0, 0.2)] {
            let got = play(&mut t, a, b);
            let k = tr.samples.partition_point(|s| (s.dts as f64) < a * 48000.0);
            let before = k.checked_sub(1).map_or(vec![], |i| pkts[i].clone());
            assert!(got.len() > 5, "{a} s: {} packets", got.len());
            assert_eq!(got[0], Err(before), "{a} s: the restart's packet");
            assert_eq!(
                got[1..],
                (k..k + got.len() - 1).map(Ok).collect::<Vec<_>>(),
                "{a} s"
            );
        }
    }

    /// A packet that fails to read is never heard, and the tap restarts after it: an empty packet before the next
    /// heard (the one before that, the failed one, fails again), so the next decodes on no overlap, as a fresh
    /// decoder's ([`hear`]), not on that of the packet before the failed one. The sound: the workspace encoder's
    /// stereo.
    #[test]
    fn tap_unread() {
        let p = out("tap-unread.m4a");
        let asc = media::synth::m4a(&p, &[500.0, 700.0]);
        let mut t = Tap::open(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        let b = &mut vec![];
        let pkts: Vec<Vec<u8>> = (t.m.tracks[t.t].samples.iter())
            .map(|s| t.m.read(s, b).map(|_| b.clone()).unwrap())
            .collect();
        // a decode from packet `k` on
        let from = |k: usize| {
            let mut d = Aac::new(&asc).unwrap();
            pkts[k..]
                .iter()
                .map(|x| bits(d.stereo(x).unwrap()))
                .collect::<Vec<_>>()
        };
        let (want, k) = (from(0), 20);
        let after = from(k + 1);
        assert_ne!(after[0], want[k + 1], "the overlap changes nothing");
        // packet k (0.43 s) lies past the file's end now
        t.m.tracks[t.t].samples[k].off = u64::MAX / 4;
        let (mut d, mut got, mut c) = (Aac::new(&asc).unwrap(), vec![], 0.0);
        let base = 1_000_000_000_000u64;
        while c < 0.6 {
            t.take(c, base + (c * 1e9) as u64, &mut |ns, x| {
                got.push(match hear(&mut d, ns, x) {
                    Some((at, y)) => {
                        let j = ((at - base) as f64 * 48e-6 / 1024.0).round() as usize;
                        let w = if j > k { &after[j - k - 1] } else { &want[j] };
                        assert!(&bits(y) == w, "packet {j} heard at {c} s: not bit-exact");
                        Ok(j)
                    }
                    None => Err(x.to_vec()),
                })
            });
            c += 0.016;
        }
        let n = got.len() - 2;
        assert!(n > k + 3, "{n} packets heard");
        let mut w: Vec<_> = (0..k).map(Ok).collect();
        w.push(Err(vec![]));
        w.extend((k + 1..n + 1).map(Ok));
        assert_eq!(got[1..], w);
        assert_eq!(got[0], Err(vec![]), "the start's restart");
    }

    /// Frame n is the flat colour `col(n)`; audio is a file's AAC on a wall clock from `back` ns before the first
    /// call (`t0`, and its mono ns): what it heard before comes at once with that call. `subj`: the
    /// followed subject's box it reports.
    struct Pat {
        g: Arc<Gpu>,
        n: u32,
        tap: Option<Tap>,
        t0: Option<(Instant, u64)>,
        back: u64,
        subj: Option<Option<[f32; 4]>>,
    }

    fn pat(g: &Arc<Gpu>, d: &Path) -> Arc<Mutex<Pat>> {
        Arc::new(Mutex::new(Pat {
            g: g.clone(),
            n: 0,
            tap: Tap::open(&d.join("v635.insv")),
            t0: None,
            back: 0,
            subj: None,
        }))
    }

    fn col(n: u32) -> [u8; 3] {
        let a = (n * 37 % 200 + 28) as u8;
        [a, 128, 255 - a]
    }

    impl Source for Pat {
        fn name(&self) -> &str {
            "pattern"
        }

        fn tick(&mut self, _: u64) {}

        fn ready(&self) -> bool {
            true
        }

        fn draw(&mut self, t: &wgpu::TextureView, _: [u32; 2], _: bool) {
            let [r, g, b] = col(self.n).map(|x| x as f64 / 255.0);
            self.n += 1;
            let mut e = self.g.device.create_command_encoder(&Default::default());
            e.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: t,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.g.queue.submit([e.finish()]);
        }

        fn asc(&mut self) -> Option<&[u8]> {
            self.tap.as_ref().map(|t| &t.asc[..])
        }

        fn audio(&mut self, f: &mut dyn FnMut(Option<u64>, &[u8])) {
            let (b, first) = (self.back, self.t0.is_none());
            let (t0, a0) = *self
                .t0
                .get_or_insert_with(|| (Instant::now() - Duration::from_nanos(b), mono() - b));
            if let Some(t) = &mut self.tap {
                if first {
                    t.take(0.0, a0, f);
                }
                t.take(t0.elapsed().as_secs_f64(), mono(), f);
            }
        }

        fn subject(&mut self, _: [u32; 2]) -> Option<Option<[f32; 4]>> {
            self.subj
        }
    }

    fn tool(cmd: &str, args: &[&str]) -> Option<String> {
        let o = std::process::Command::new(cmd)
            .stdio_only()
            .args(args)
            .output()
            .ok()?;
        assert!(
            o.status.success(),
            "{cmd}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        Some(String::from_utf8_lossy(&o.stdout).into_owned())
    }

    /// Hands `l` the source `p` as one UI frame would, then lets its output thread run for `secs` without a UI (as
    /// with the window hidden), calling `each` every 2 ms.
    fn run(l: &mut Live, p: &Arc<Mutex<Pat>>, secs: f64, mut each: impl FnMut(&Live)) {
        l.tick(Some(p.clone() as Src));
        let t = Instant::now();
        while t.elapsed().as_secs_f64() < secs {
            each(l);
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// The audio of a file decoded to mono f32 at 8 kHz (ffmpeg, test tool).
    fn pcm8k(f: &Path) -> Vec<f32> {
        let o = std::process::Command::new("ffmpeg")
            .stdio_only()
            .args(["-v", "error", "-i"])
            .arg(f)
            .args(["-map", "0:a", "-ac", "1", "-ar", "8000", "-f", "f32le", "-"])
            .output()
            .unwrap();
        o.stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect()
    }

    /// 4 s of the pattern with a file's AAC through the whole RTMP path into `ffmpeg -listen` (test tool), with no
    /// UI running: H.264 1920 × 1080, every frame in order on the 30 fps grid, timestamps rising; the audio
    /// re-encoded, continuous, and the file's own audio at the time it was heard.
    #[test]
    fn rtmp() {
        stream(30, 0);
    }

    /// The same at 60 fps: the output thread keeps a clock faster than the display's.
    #[test]
    fn rtmp60() {
        stream(60, 0);
    }

    /// The same with the source's first audio the 0.4 s it heard before the stream started, at once (the Webcam
    /// Mode's microphone, which nobody took): what came before the stream is cut off exactly, the rest heard when it
    /// was.
    #[test]
    fn rtmp_backlog() {
        stream(30, 400_000_000);
    }

    fn stream(fps: u32, back: u64) {
        let Some(d) = samples() else { return };
        if tool("ffprobe", &["-version"]).is_none() {
            eprintln!("no ffprobe: skipping");
            return;
        }
        let file = out(&format!("live-rtmp{fps}-{back}.flv"));
        let f = file.to_str().unwrap();
        let (mut ff, url, _) = serve(&file);
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let hook = Hook {
            rtmp: Some(url),
            fps: Some(fps),
            kbps: Some(4000),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        let p = pat(&g, &d);
        p.lock().unwrap().back = back;
        run(&mut l, &p, 4.0, |_| {});
        // the thread's last pass hands over the final state
        let sh = l.sh.clone();
        drop(l);
        let s = sh.lock().unwrap().st.clone();
        let t = s.rtmp.as_ref().unwrap();
        // frames the encoder had no room for, ticks the clock missed (a stalled thread), frames made late
        let (st, kbps, missed, skip, made, t0) =
            (t.st.clone(), t.kbps, s.missed, t.skip, s.made, t.t0);
        let (n, a0) = {
            let p = p.lock().unwrap();
            (p.n, p.t0.unwrap().1)
        };
        println!(
            "RTMP {fps} fps: {n} frames drawn, {st:?}, {skip} not encoded, {kbps:.0} kbit/s; clock: {} made, {} \
             late (max {:.1} ms), {missed} missed",
            made.0,
            made.1,
            made.2 as f64 / 1e6
        );
        assert_eq!(st.state, State::Live);
        reap(&mut ff.0);
        let st = tool(
            "ffprobe",
            &[
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,profile,width,height,sample_rate,channels",
                "-of",
                "csv=p=0",
                f,
            ],
        )
        .unwrap();
        println!("streams: {}", st.trim().replace('\n', " | "));
        assert!(
            st.lines().any(|l| l.starts_with("h264,High,1920,1080")),
            "{st}"
        );
        assert!(st.lines().any(|l| l.starts_with("aac,LC,48000,2")), "{st}");
        let (v, a) = packets(f);
        // gaps in frame periods (FLV has whole ms)
        let per = 1e3 / fps as f64;
        let gaps: Vec<f64> = v.windows(2).map(|w| (w[1].0 - w[0].0) * 1e3).collect();
        let off = gaps.iter().map(|g| (g - (g / per).round() * per).abs());
        let miss: u64 = gaps.iter().map(|g| (g / per).round() as u64 - 1).sum();
        println!(
            "video: {} packets, {} key, {miss} frame periods left out (encoder behind: {skip}), gaps off the \
             {fps} fps grid by up to {:.2} ms; audio: {} packets over {:.2} s",
            v.len(),
            v.iter().filter(|x| x.1).count(),
            off.clone().fold(0.0, f64::max),
            a.len(),
            a.last().unwrap_or(&0.0) - a.first().unwrap_or(&0.0)
        );
        assert!(v[0].1, "starts with a key frame");
        // every frame drawn went out but those the encoder had no room for (the first ones may predate the
        // connection's first key frame)
        assert!(
            v.len() as u64 + 2 + skip >= n as u64 && v.len() as u32 <= n,
            "{} of {n}",
            v.len()
        );
        // the clock's frames, each on the grid; only the ones the UI reports as dropped are missing
        assert!(off.fold(0.0, f64::max) <= 1.0 && gaps.iter().all(|&g| g > per - 1.0));
        assert!(
            miss <= skip + missed && v.len() as u64 >= skip,
            "{miss} missing, {skip} dropped, {missed} missed"
        );
        // continuous: 1024 samples at 48 kHz each, from the start (FLV has whole ms)
        let ag: Vec<f64> = a.windows(2).map(|w| (w[1] - w[0]) * 1e3).collect();
        assert!(a[0] < 0.03 && ag.iter().all(|&g| g < 22.5), "{a:?}");
        let secs = v[v.len() - 1].0 - v[0].0 + 1.0 / fps as f64;
        assert!(
            (a.len() as f64 - secs * 46.875).abs() < 10.0,
            "{} audio packets",
            a.len()
        );
        // the file's audio as it was heard: the received audio at stream time τ is the file's at τ − (a0 − t0); the
        // best match of 1.5 s from 1 s in, at 8 kHz, within ±0.3 s of that
        let (rx, fx) = (pcm8k(&file), pcm8k(&d.join("v635.insv")));
        let (r0, w, j0) = (
            8000,
            12000,
            8000 - ((a0 as f64 - t0 as f64) / 1e9 * 8000.0).round() as i64,
        );
        let x = &rx[r0..r0 + w];
        let ex = x.iter().map(|v| v * v).sum::<f32>().sqrt();
        let (k, c) = (-2400..=2400i64)
            .filter_map(|k| {
                let y = fx.get((j0 + k).try_into().ok()?..)?.get(..w)?;
                let xy: f32 = x.iter().zip(y).map(|(a, b)| a * b).sum();
                Some((
                    k,
                    xy / (ex * y.iter().map(|v| v * v).sum::<f32>().sqrt()).max(1e-9),
                ))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        // decoded, the stream starts with the encoder's priming frame (1024 samples before sample 0)
        let off = k as f64 / 8.0 + 1024.0 / 48.0;
        println!(
            "audio: {} packets, gaps {:.0}..{:.0} ms, level {:.3} rms; the file's audio heard {off:.1} ms off \
             (correlation {c:.3})",
            a.len(),
            ag.iter().copied().fold(f64::MAX, f64::min),
            ag.iter().copied().fold(0.0, f64::max),
            ex / (w as f32).sqrt()
        );
        assert!(c > 0.8 && off.abs() < 5.0, "{off} ms, {c}");
        // the colours, in order
        let raw = std::process::Command::new("ffmpeg")
            .stdio_only()
            .args(["-v", "error", "-i", f, "-map", "0:v"])
            // one picture per packet, none repeated into the gaps
            .args(["-fps_mode", "passthrough"])
            .args([
                "-vf",
                "scale=16:9:in_color_matrix=bt709:in_range=tv,format=rgb24",
            ])
            .args(["-f", "rawvideo", "-"])
            .output()
            .unwrap()
            .stdout;
        let frames: Vec<[u8; 3]> = raw.chunks(16 * 9 * 3).map(|c| [c[0], c[1], c[2]]).collect();
        assert_eq!(frames.len(), v.len());
        let first = (0..8).min_by_key(|&n| err(frames[0], col(n))).unwrap();
        // a frame drawn while the encoder's input was full never went out: the next may skip patterns
        let (mut k, mut worst) = (first, err(frames[0], col(first)));
        for &c in &frames[1..] {
            k = (k + 1..=k + 1 + skip as u32)
                .min_by_key(|&j| err(c, col(j)))
                .unwrap();
            worst = worst.max(err(c, col(k)));
        }
        println!(
            "decoded: frame 0 is pattern {first}, max colour error {worst} over {}",
            frames.len()
        );
        // 60 fps has half the bits per frame, and frames the encoder left out make the next one's change larger;
        // patterns lie 37 or more apart
        assert!(worst <= if fps > 30 { 10 } else { 4 });
    }

    /// RTMP hears a source on two channels: a mono file's sound on both sides (the stream's AAC as ffmpeg decodes it
    /// has the left as the right, their difference 40 dB under their sum), a stereo one's as it is (its 500 Hz on the
    /// left, its 700 Hz on the right), 360° audio's omni channel (500 Hz, the first of its four, none of the others) on
    /// both sides, one the decoder refuses (a layout in a PCE) not at all: the stream's audio is silence, and the
    /// screen's state says it was refused; every time it is 48 kHz stereo AAC-LC. The sound: the workspace encoder's
    /// (ffmpeg and ffprobe: test tools).
    // `listen` finds ffmpeg's socket through `/proc` or `lsof`: neither on Windows
    #[cfg(unix)]
    #[test]
    fn rtmp_on_two() {
        if tool("ffprobe", &["-version"]).is_none() {
            eprintln!("no ffprobe: skipping");
            return;
        }
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        for f in [
            &[300.0][..],
            &[500.0, 700.0],
            &[500.0, 700.0, 900.0, 1100.0],
            &[],
        ] {
            let c = f.len();
            let (sf, file) = (
                out(&format!("rtmp-two-{c}.m4a")),
                out(&format!("rtmp-two-{c}.flv")),
            );
            media::synth::m4a(&sf, f);
            let (mut ff, url, _) = serve(&file);
            let hook = Hook {
                rtmp: Some(url),
                fps: Some(30),
                kbps: Some(2000),
                ..Default::default()
            };
            let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
            let p = Arc::new(Mutex::new(Pat {
                g: g.clone(),
                n: 0,
                tap: Tap::open(&sf),
                t0: None,
                back: 0,
                subj: None,
            }));
            run(&mut l, &p, 2.5, |_| {});
            let stat = l.sh.lock().unwrap().st.clone();
            drop(l);
            reap(&mut ff.0);
            let fs = file.to_str().unwrap();
            let st = tool(
                "ffprobe",
                &[
                    "-v",
                    "error",
                    "-show_entries",
                    "stream=codec_name,profile,sample_rate,channels",
                    "-of",
                    "csv=p=0",
                    fs,
                ],
            )
            .unwrap();
            let o = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-i", fs, "-map", "0:a", "-f", "f32le", "-"])
                .stdio_only()
                .output()
                .unwrap();
            std::fs::remove_file(&sf).unwrap();
            std::fs::remove_file(&file).unwrap();
            // the decoder took the source, or refused it, and the screen's audio line says so
            assert_eq!(
                (stat.rate, stat.refused),
                [(Some(48000), false), (None, true)][(c == 0) as usize],
                "{c} channel(s)"
            );
            let have = Have {
                file: Some("x".into()),
                ..Have::default()
            };
            assert_eq!(
                audio_line(Pick::Player, &have, true, &stat, None),
                [
                    "Audio: the video's sound, 48000 Hz.",
                    "Audio: no sound (format not supported)."
                ][(c == 0) as usize],
                "{c} channel(s)"
            );
            let x: Vec<f32> = (o.stdout.as_chunks::<4>().0.iter())
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            let side = |k: usize| x.iter().skip(k).step_by(2).copied().collect::<Vec<f32>>();
            let (l, r) = (side(0), side(1));
            // Goertzel amplitude of `hz` over the first 1.5 s
            let amp = |y: &[f32], hz: f64| {
                let w = std::f64::consts::TAU * hz / 48000.0;
                let (mut a, mut b) = (0.0, 0.0);
                let n = y.len().min(72000);
                for &v in &y[..n] {
                    let s = v as f64 + 2.0 * w.cos() * a - b;
                    (b, a) = (a, s);
                }
                (a * a + b * b - 2.0 * w.cos() * a * b).sqrt() * 2.0 / n as f64
            };
            // the sides' difference against their sum, dB (the encoder codes dual mono nearly, not exactly, as such)
            let e = |s: f32| {
                l.iter()
                    .zip(&r)
                    .map(|(a, b)| ((a + s * b) as f64).powi(2))
                    .sum::<f64>()
            };
            let diff = 10.0 * (e(-1.0) / e(1.0).max(1e-300)).log10();
            let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
            println!(
                "{c} channel(s): {} | {} frames, peak {peak:.2e}; left − right at {diff:.1} dB; 300 Hz {:.3} / {:.3}, \
                 500 Hz {:.3} / {:.3}, 700 Hz {:.3} / {:.3}",
                st.trim().replace('\n', " | "),
                l.len(),
                amp(&l, 300.0),
                amp(&r, 300.0),
                amp(&l, 500.0),
                amp(&r, 500.0),
                amp(&l, 700.0),
                amp(&r, 700.0)
            );
            assert!(st.lines().any(|l| l.starts_with("aac,LC,48000,2")), "{st}");
            assert!(l.len() > 48000, "{} frames", l.len());
            match c {
                1 => assert!(diff < -40.0 && amp(&l, 300.0) > 0.05, "mono"),
                4 => {
                    let w = amp(&l, 500.0);
                    let rest = [700.0, 900.0, 1100.0].map(|f| amp(&l, f));
                    assert!(diff < -40.0 && w > 0.05, "360° audio");
                    assert!(rest.iter().all(|&x| x < 0.01 * w), "{rest:?} of {w}");
                }
                // −90 dBFS
                0 => assert!(peak < 3.2e-5, "a PCE: not silent"),
                _ => assert!(
                    diff > -10.0
                        && amp(&l, 500.0) > 10.0 * amp(&r, 500.0)
                        && amp(&r, 700.0) > 10.0 * amp(&l, 700.0),
                    "stereo"
                ),
            }
        }
    }

    /// `ffmpeg -listen` (test tool) on `port` into `file` once it listens, and its URL; None when it ends before it
    /// listens (the port is taken). Forked before `go` runs, ffmpeg started after it: a fork of this process took up
    /// to 0.6 s in the suite (its threads and GPU mappings; 1 ms in a process of its own, 2026-12-01), so a listener
    /// taking over a port `go` frees listens within 50 ms of it.
    fn listen(port: u16, file: &Path, go: impl FnOnce()) -> Option<(Kid, String)> {
        let url = format!("rtmp://127.0.0.1:{port}/live/test");
        let mut ff = Kid::new(
            std::process::Command::new("sh")
                .stdio_only()
                .args(["-c", "read _ && exec \"$0\" \"$@\" </dev/null", "ffmpeg"])
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-listen",
                    "1",
                    "-i",
                    &url,
                ])
                .args(["-c", "copy"])
                .arg(file)
                .stdin(std::process::Stdio::piped()),
            file,
        );
        go();
        ff.0.stdin.take().unwrap().write_all(b"\n").unwrap();
        // until it listens, on a socket of its own: another run's listener may hold the port. A probe connection
        // would be taken as the publisher
        let pid = ff.0.id();
        let t = Instant::now();
        while !listens(pid, port) {
            if ff.0.try_wait().unwrap().is_some() {
                return None;
            }
            assert!(
                t.elapsed() < Duration::from_secs(10),
                "ffmpeg isn't listening"
            );
            thread::sleep(Duration::from_millis(20));
        }
        Some((ff, url))
    }

    /// Whether process `pid` has a socket of its own listening on 127.0.0.1:`port`: on Linux through `/proc` (the
    /// socket's inode among the process's fds), elsewhere through `lsof`.
    fn listens(pid: u32, port: u16) -> bool {
        if cfg!(target_os = "linux") {
            let hex = format!("0100007F:{port:04X}");
            let own = |i: &str| {
                let s = format!("socket:[{i}]");
                std::fs::read_dir(format!("/proc/{pid}/fd"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|e| std::fs::read_link(e.path()).is_ok_and(|l| l.as_os_str() == &*s))
            };
            return std::fs::read_to_string("/proc/net/tcp")
                .unwrap()
                .lines()
                .map(|l| l.split_whitespace().collect::<Vec<_>>())
                .any(|l| l.len() > 9 && l[1] == hex && l[3] == "0A" && own(l[9]));
        }
        std::process::Command::new("lsof")
            .stdio_only()
            .args(["-nP", "-a", "-p", &pid.to_string()])
            .args([
                format!("-iTCP@127.0.0.1:{port}"),
                "-sTCP:LISTEN".into(),
                "-t".into(),
            ])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == pid.to_string())
    }

    /// A listener into `file` on a port the kernel found free, its URL and the port; should another process take it
    /// before ffmpeg does, on another.
    fn serve(file: &Path) -> (Kid, String, u16) {
        (0..5)
            .find_map(|_| {
                let p = std::net::TcpListener::bind("127.0.0.1:0")
                    .unwrap()
                    .local_addr()
                    .unwrap()
                    .port();
                listen(p, file, || {}).map(|(k, u)| (k, u, p))
            })
            .expect("no port ffmpeg could listen on")
    }

    /// A socket already listening on the port is not taken for ffmpeg's: `listen` waits for ffmpeg to give up.
    #[test]
    fn port_taken() {
        if tool("ffmpeg", &["-version"]).is_none() {
            eprintln!("no ffmpeg: skipping");
            return;
        }
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let p = l.local_addr().unwrap().port();
        assert!(listen(p, &out("live-taken.flv"), || {}).is_none());
    }

    fn reap(c: &mut std::process::Child) {
        let t = Instant::now();
        while c.try_wait().unwrap().is_none() {
            assert!(t.elapsed() < Duration::from_secs(10), "ffmpeg kept running");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Video (pts s, key) and audio (pts s) packets of a file (ffprobe, test tool).
    fn packets(f: &str) -> (Vec<(f64, bool)>, Vec<f64>) {
        let pk = tool(
            "ffprobe",
            &[
                "-v",
                "error",
                "-show_entries",
                "packet=codec_type,pts_time,flags",
                "-of",
                "csv=p=0",
                f,
            ],
        )
        .unwrap();
        let (mut v, mut a) = (vec![], vec![]);
        for l in pk.lines() {
            let x: Vec<&str> = l.split(',').collect();
            let t: f64 = x[1].parse().unwrap();
            match x[0] {
                "video" => v.push((t, x[2].starts_with('K'))),
                _ => a.push(t),
            }
        }
        (v, a)
    }

    /// The server goes away mid-stream and another takes its port: the publisher reconnects, and the new session
    /// starts with an IDR made for it, not at the next GOP's.
    #[test]
    fn rtmp_reconnect() {
        let Some(d) = samples() else { return };
        if tool("ffprobe", &["-version"]).is_none() {
            eprintln!("no ffprobe: skipping");
            return;
        }
        let (fa, fb) = (out("live-a.flv"), out("live-b.flv"));
        let (a, url, port) = serve(&fa);
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let hook = Hook {
            rtmp: Some(url),
            kbps: Some(4000),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        let p = pat(&g, &d);
        // between IDRs (0 and 60): what's queued at the reconnect holds none. The publisher retries 1 s after the
        // server goes
        let (mut b, _) = listen(port, &fb, || {
            run(&mut l, &p, 2.3, |_| {});
            drop(a)
        })
        .expect("the port was taken");
        // the frame handed to the encoder when the new session went live
        let mut at = None;
        run(&mut l, &p, 5.0, |l| {
            let s = l.sh.lock().unwrap();
            let t = s.st.rtmp.as_ref().unwrap();
            if at.is_none() && t.st.state == State::Live && t.st.reconnects == 1 {
                at = Some(t.f);
            }
        });
        let sh = l.sh.clone();
        drop(l);
        let s = sh.lock().unwrap().st.clone();
        let t = s.rtmp.as_ref().unwrap();
        let (f, st) = (t.f, t.st.clone());
        reap(&mut b.0);
        let at = at.expect("never live again");
        let (v, _) = packets(fb.to_str().unwrap());
        let keys: Vec<usize> = (0..v.len()).filter(|&i| v[i].1).collect();
        println!(
            "reconnect: {st:?}; live again at frame {at}, {} frames since; the new session has {} video packets, \
             key frames at {keys:?}",
            f - at,
            v.len()
        );
        assert_eq!(st.reconnects, 1);
        assert!(v[0].1);
        // from about the moment it went live, not from the next GOP (up to 60 frames later)
        assert!(v.len() as u64 + 3 >= f - at, "{} of {}", v.len(), f - at);
    }

    /// The X5 in Webcam Mode as the source (skipped without it; it shows and hears whoever is there: the listener's
    /// file is removed with it, nothing else is written), 20 s through the whole RTMP path at 1920 × 1080 (a view of
    /// the 2880 × 1440 equirect, the flat 1920 × 1080 picture) into `ffmpeg -listen`, no UI running: the size, the
    /// 30 fps grid, the duration, the publisher's and the source's counts; the microphone's sound in it from the first
    /// picture on, far above silence, and heard as long after it came as the pictures are shown after theirs, within a
    /// frame 1 s in and 1 s before the end.
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn rtmp_webcam() {
        use crate::webcam::{CAM, Input, Webcam};
        if media::uvc::Uvc::find().is_err() || tool("ffprobe", &["-version"]).is_none() {
            eprintln!("no X5 in Webcam Mode or no ffprobe: skipping");
            return;
        }
        let _cam = CAM.lock().unwrap_or_else(|e| e.into_inner());
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let (secs, per) = (20.0, 1.0 / 30.0);
        for (w, h) in [(2880, 1440), (1920, 1080)] {
            let file = out(&format!("live-webcam{w}.flv"));
            let f = file.to_str().unwrap();
            let (mut ff, url, _) = serve(&file);
            let hook = Hook {
                rtmp: Some(url),
                ..Default::default()
            };
            let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
            let src = Arc::new(Mutex::new(Webcam::new(
                &g,
                &cx,
                Input::Uvc(w, h),
                true,
                || {},
            )));
            l.tick(Some(src.clone() as Src));
            // the Live screen shows (the hook's stream starts once the source has a picture)
            let (t, mut on) = (Instant::now(), None);
            while on.is_none_or(|o: Instant| o.elapsed().as_secs_f64() < secs) {
                assert!(
                    on.is_some() || t.elapsed() < Duration::from_secs(10),
                    "{w}: never live"
                );
                let mut s = l.sh.lock().unwrap();
                s.seen = Some(Instant::now());
                if on.is_none() && s.st.rtmp.is_some() {
                    on = Some(Instant::now());
                }
                drop(s);
                thread::sleep(Duration::from_millis(2));
            }
            let sh = l.sh.clone();
            drop(l);
            let s = sh.lock().unwrap().st.clone();
            let r = s.rtmp.as_ref().unwrap();
            // the sound's delay (ns), the pictures' arrival → tick (ms)
            let (rep, raw, ad, olat) = {
                let c = src.lock().unwrap();
                (c.report(), c.raw(), c.delay().unwrap(), c.olat.pct())
            };
            drop(src);
            println!(
                "{w}: {:?}, {:.0} kbit/s, {} frames to the encoder, {} not encoded, {} repeated; clock {} made, {} \
                 missed; {rep}",
                r.st, r.kbps, r.f, r.skip, r.rep, s.made.0, s.missed
            );
            assert_eq!(r.st.state, State::Live);
            assert!(!rep.contains("NaN") && !rep.contains("No sound"), "{rep}");
            reap(&mut ff.0);
            let st = tool(
                "ffprobe",
                &[
                    "-v",
                    "error",
                    "-show_entries",
                    "stream=codec_name,profile,width,height,r_frame_rate,sample_rate,channels",
                    "-of",
                    "csv=p=0",
                    f,
                ],
            )
            .unwrap();
            println!("{w}: streams {}", st.trim().replace('\n', " | "));
            assert!(
                st.lines()
                    .any(|l| l.starts_with("h264,High,1920,1080,30/1")),
                "{st}"
            );
            assert!(st.lines().any(|l| l.starts_with("aac,LC,48000,2")), "{st}");
            let (v, a) = packets(f);
            let gaps: Vec<f64> = v.windows(2).map(|w| (w[1].0 - w[0].0) / per).collect();
            let miss: f64 = gaps.iter().map(|g| g.round() - 1.0).sum();
            let dur = v[v.len() - 1].0 - v[0].0 + per;
            let ag = a
                .windows(2)
                .map(|w| (w[1] - w[0]) * 1e3)
                .fold(0.0, f64::max);
            println!(
                "{w}: video {} packets over {dur:.2} s ({:.2} fps), first at {:.3} s, {miss} frame periods left out, \
                 gaps off the grid by up to {:.2} ms; audio {} packets, first at {:.3} s, gaps up to {ag:.0} ms; \
                 sent {:?}",
                v.len(),
                v.len() as f64 / dur,
                v[0].0,
                gaps.iter()
                    .map(|g| (g - g.round()).abs() * per * 1e3)
                    .fold(0.0, f64::max),
                a.len(),
                a[0],
                r.st.sent
            );
            // what the publisher had sent by the last pass arrived and what it sent after (the frames the encoder had
            // in flight), one frame a tick from the first to the last (but those the encoder had no room for, the ticks
            // the clock missed), for as long as it streamed
            assert!(v.len() as u64 >= r.st.sent[0] && a.len() as u64 >= r.st.sent[1]);
            assert!(v[0].1 && gaps.iter().all(|g| (g - g.round()).abs() * per < 1e-3));
            assert!(miss as u64 <= r.skip + s.missed, "{miss} left out");
            assert!(
                v.len() as u64 + 3 >= r.f && v.len() as u64 <= r.f,
                "{} of {}",
                v.len(),
                r.f
            );
            assert!((dur - secs).abs() < 0.5, "{dur} s");
            // audio from the stream's start with its first picture, continuous (FLV has whole ms)
            assert!((a[0] - v[0].0).abs() < per && ag < 22.5, "{a:?}");
            assert!(
                (a.len() as f64 - dur * 46.875).abs() < 10.0,
                "{} audio packets",
                a.len()
            );
            // the sound: its level, and where the microphone's own samples are in it. Decoded, the stream starts with
            // the encoder's priming frame (1024 samples before sample 0); both differenced (the room's rumble left
            // out of the match)
            let o = std::process::Command::new("ffmpeg")
                .stdio_only()
                .args([
                    "-v", "error", "-i", f, "-map", "0:a", "-ac", "1", "-f", "f32le", "-",
                ])
                .output()
                .unwrap();
            let rx: Vec<f32> = o
                .stdout
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            let db = |x: &[f32]| {
                10.0 * (x.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / x.len() as f64)
                    .log10()
            };
            let d = |x: &[f32]| x.windows(2).map(|w| w[1] - w[0]).collect::<Vec<f32>>();
            let rd = d(&rx);
            // the microphone's samples (mono) and when each period's first came
            let (tm, mono_): (Vec<u64>, Vec<Vec<f32>>) = raw
                .into_iter()
                .map(|(t, x)| (t, x.chunks(2).map(|c| (c[0] + c[1]) / 2.0).collect()))
                .unzip();
            // the sound's delay at stream time `at` s (ms after it came, the match): the best match of 0.5 s of the
            // microphone from the period heard then, within ±100 ms of where `ad` placed it
            let delay = |at: f64| {
                let x = (r.t0 + (at * 1e9) as u64).saturating_sub(ad);
                let c = tm.partition_point(|&t| t < x);
                let rf = d(&mono_[c..].concat()[..24001]);
                let e = ((tm[c] + ad - r.t0) as f64 * 48e-6).round() as i64 + 1024;
                let er = rf.iter().map(|v| v * v).sum::<f32>().sqrt();
                let (k, cc) = (-4800..=4800i64)
                    .filter_map(|k| {
                        let y = rd.get(usize::try_from(e + k).ok()?..)?.get(..rf.len())?;
                        let xy: f32 = rf.iter().zip(y).map(|(a, b)| a * b).sum();
                        Some((
                            k,
                            xy / (er * y.iter().map(|v| v * v).sum::<f32>().sqrt()).max(1e-12),
                        ))
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap();
                (ad as f64 / 1e6 + k as f64 / 48.0, cc)
            };
            let e: Vec<(f64, f64, f64)> = (0..10)
                .map(|i| 1.0 + i as f64 * (dur - 2.0) / 9.0)
                .map(|at| {
                    let (a, c) = delay(at);
                    (at, a, c as f64)
                })
                .collect();
            println!(
                "{w}: the sound heard (ms after it came) at s: {}",
                e.iter()
                    .map(|x| format!("{:.1}: {:.1} ({:.2})", x.0, x.1, x.2))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let ((a1, c1), (a2, c2)) = (delay(1.0), delay(dur - 1.0));
            let [o50, o99, om] = olat.map(f64::from);
            println!(
                "{w}: sound {:.1} dB RMS (1 s from 1 s in: {:.1} dB); heard {a1:.1} ms after it came 1 s in (match \
                 {c1:.2}), {a2:.1} ms at {:.1} s ({c2:.2}): drift {:+.1} ms; placed {:.1} ms after; the pictures \
                 arrival → tick ms p50 {o50:.1} p99 {o99:.1} max {om:.1}: sound − pictures {:+.1} and {:+.1} ms",
                db(&rx),
                db(&rx[48000..96000]),
                dur - 1.0,
                a2 - a1,
                ad as f64 / 1e6,
                a1 - o50,
                a2 - o50
            );
            // far above the silent track's −91 dB
            assert!(db(&rx) > -70.0 && db(&rx[48000..96000]) > -70.0);
            assert!(c1 > 0.5 && c2 > 0.5, "no match");
            assert!(
                (a1 - o50).abs() < per * 1e3
                    && (a2 - o50).abs() < per * 1e3
                    && (a2 - a1).abs() < per * 1e3
            );
        }
    }

    fn err(a: [u8; 3], b: [u8; 3]) -> u8 {
        a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
    }

    /// OBS's view source with a background behind the followed person, read as `obs` reads it (its top left pixel):
    /// transparent, frames go as drawn (alpha 255) until the worker published its first mask, then with alpha 0 there,
    /// far from the subject's box, in the frame's own colour (straight alpha); blurred, alpha 255 in the frame's
    /// colour (a flat picture blurred); nobody followed, as drawn again, the worker gone. The Stream place's preview
    /// with it: over the checkerboard where transparent, blurred as blurred; with RTMP on, RTMP's picture (the view
    /// as drawn) while OBS keeps the background. On macOS and Windows through the surface or texture the frame
    /// names, on a test's own service or pipe name, with the pattern's sound left out.
    #[test]
    fn obs_bg() {
        #[cfg(target_os = "linux")]
        let Some(d) = samples() else { return };
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let (_dir, sock) = obs_addr("obsbg");
        let hook = Hook {
            obs: true,
            sock: Some(sock.clone()),
            bg: Some((Bg::Clear, None)),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        #[cfg(target_os = "linux")]
        let p = pat(&g, &d);
        #[cfg(not(target_os = "linux"))]
        let p = silent(&g);
        p.lock().unwrap().subj = Some(Some([800.0, 200.0, 1100.0, 1000.0]));
        l.tick(Some(p.clone() as Src));
        // the Stream place's preview at 1024 × 576 (RTMP off: the view), shown; two pixels of its top left, a square
        // of the checkerboard (1024 / 48 px) apart
        let pvt = tex(&g, 1024, 576, wgpu::TextureFormat::Rgba8Unorm);
        l.sh.lock().unwrap().pv = Some((pvt.create_view(&Default::default()), [1024, 576], false));
        let pvpx = || {
            let px = stitch::read_texture(&g.device, &g.queue, &pvt);
            [10, 32].map(|x| {
                let o = (10 * 1024 + x) * 4;
                [px[o], px[o + 1], px[o + 2], px[o + 3]]
            })
        };
        let checker = |p: [[u8; 4]; 2]| {
            let grey = |q: [u8; 4], v: u8| q[..3].iter().all(|c| c.abs_diff(v) <= 2) && q[3] == 255;
            (grey(p[0], 153) && grey(p[1], 102)) || (grey(p[0], 102) && grey(p[1], 153))
        };
        let mut c = obs::Client::connect(&sock, 0, &[]).unwrap();
        // the top left pixels of the frames since the last call, the background's state
        let mut sel = false;
        let mut frames = |c: &mut obs::Client, l: &Live| {
            let mut v = vec![];
            while let Ok(m) = c.recv(Some(Duration::ZERO)) {
                match m {
                    obs::Msg::Hello(_) if !sel => {
                        c.select(2).unwrap();
                        sel = true;
                    }
                    #[cfg(target_os = "linux")]
                    obs::Msg::Frame {
                        src: 2,
                        f,
                        planes,
                        sync,
                    } => {
                        let fd = planes[0].as_ref().unwrap().as_fd();
                        let mut pf = libc::pollfd {
                            fd: sync.as_ref().unwrap().as_fd().as_raw_fd(),
                            events: libc::POLLIN,
                            revents: 0,
                        };
                        assert_eq!(unsafe { libc::poll(&mut pf, 1, 1000) }, 1, "sync_file");
                        let n = (f.off[0] + 4) as usize;
                        v.push(unsafe {
                            let m = libc::mmap(
                                std::ptr::null_mut(),
                                n,
                                libc::PROT_READ,
                                libc::MAP_SHARED,
                                fd.as_raw_fd(),
                                0,
                            );
                            assert_ne!(m, libc::MAP_FAILED);
                            let b = std::slice::from_raw_parts(m.cast::<u8>(), n);
                            let o = f.off[0] as usize;
                            let px = [b[o], b[o + 1], b[o + 2], b[o + 3]];
                            libc::munmap(m, n);
                            px
                        });
                        c.done(2, f.buf).unwrap();
                    }
                    // sent once written: no fence to wait for
                    #[cfg(not(target_os = "linux"))]
                    obs::Msg::Frame {
                        src: 2, f, planes, ..
                    } => {
                        v.push(surf_px(&planes, &[(0, 0)])[0]);
                        c.done(2, f.buf).unwrap();
                    }
                    _ => {}
                }
            }
            let mut s = l.sh.lock().unwrap();
            s.seen = Some(Instant::now());
            (v, s.st.bg.clone())
        };
        // until `f` holds for a frame (the first mask: the network built and its kernels compiled, a debug build)
        let mut until =
            |what: &str, secs: u64, f: &mut dyn FnMut([u8; 4], Option<&Bgs>) -> bool| {
                let t = Instant::now();
                let (mut n, mut last) = (0, None);
                loop {
                    let (v, b) = frames(&mut c, &l);
                    n += v.len();
                    if let Some(px) = v.iter().find(|px| f(**px, b.as_ref())) {
                        println!(
                            "{what}: after {:.1} s, {n} frames: {px:?}, {b:?}",
                            t.elapsed().as_secs_f64()
                        );
                        return *px;
                    }
                    last = v.last().copied().or(last);
                    assert!(
                        t.elapsed() < Duration::from_secs(secs),
                        "{what}: {n} frames, the last {last:?}, {b:?}"
                    );
                    thread::sleep(Duration::from_millis(5));
                }
            };
        let flat = |px: [u8; 4]| (0..200).any(|n| err(px[..3].try_into().unwrap(), col(n)) <= 2);
        let px = until("as drawn first", 30, &mut |px, b| {
            px[3] == 255 && b.is_none_or(|b| b.n[0] == 0)
        });
        assert!(flat(px));
        let px = until("transparent", 300, &mut |px, _| px[3] == 0);
        assert!(flat(px), "straight alpha: the frame's own colour {px:?}");
        // the preview as OBS gets it: the checkerboard where the view source is transparent
        until("the preview over the checkerboard", 10, &mut |_, _| {
            checker(pvpx())
        });
        let s = l.sh.lock().unwrap().st.clone();
        assert!(
            s.subj
                && s.bg
                    .as_ref()
                    .is_some_and(|b| b.masks > 0 && b.err.is_none())
        );
        let th = l.th.as_ref().unwrap().thread().clone();
        l.sh.lock().unwrap().set.bg = Bg::Blur;
        th.unpark();
        let px = until("blurred", 10, &mut |px, _| px[3] == 255);
        assert!(flat(px), "{px:?}");
        until("the preview blurred", 10, &mut |_, _| {
            pvpx().iter().all(|q| q[3] == 255 && flat(*q))
        });
        l.sh.lock().unwrap().set.bg = Bg::Clear;
        th.unpark();
        until("transparent again", 10, &mut |px, _| px[3] == 0);
        until(
            "the preview over the checkerboard again",
            10,
            &mut |_, _| checker(pvpx()),
        );
        // RTMP on (it fails: no URL): the preview shows its picture, the view without the background, which OBS keeps
        l.sh.lock().unwrap().set.rtmp = true;
        th.unpark();
        until("RTMP's picture in the preview", 10, &mut |px, _| {
            px[3] == 0 && pvpx().iter().all(|q| q[3] == 255 && flat(*q))
        });
        l.sh.lock().unwrap().set.rtmp = false;
        th.unpark();
        until(
            "the preview over the checkerboard, RTMP off",
            10,
            &mut |_, _| checker(pvpx()),
        );
        p.lock().unwrap().subj = None;
        until("nobody followed", 10, &mut |px, b| {
            px[3] == 255 && b.is_none()
        });
        let s = l.sh.lock().unwrap().st.clone();
        println!(
            "clock: {} made, {} late (max {:.1} ms), {} missed; view: sent {}, skipped {}, missed {}",
            s.made.0,
            s.made.1,
            s.made.2 as f64 / 1e6,
            s.missed,
            s.obs.as_ref().unwrap()[1].sent,
            s.obs.as_ref().unwrap()[1].skip,
            s.obs.as_ref().unwrap()[1].held
        );
    }

    /// An OBS client on our socket: the source list, the `view` source's frames (DMA-BUF, LINEAR, read through a
    /// mapping after their sync_file) in order and paced at 30 fps, its audio as f32; nothing is rendered once it
    /// selects no source. The client runs on a thread of its own, blocked in `recv`, and reads each frame the moment
    /// it comes. macOS and Windows: on a test's own service or pipe name, BGRA IOSurfaces or D3D11 textures (read as
    /// OBS opens them: a frame goes out once its GPU work is done, one sent before reads stale), the 10th frame kept to
    /// the end as OBS keeps the one it shows (its surface unchanged then: no slot a client holds is drawn into), the
    /// sound from a generated tone (no samples needed), its timestamps on mono's clock.
    #[test]
    fn obs() {
        #[cfg(target_os = "linux")]
        let Some(d) = samples() else { return };
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let (dir, sock) = obs_addr("obs");
        let hook = Hook {
            obs: true,
            sock: Some(sock.clone()),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        assert_eq!(l.sh.lock().unwrap().st.err[1], None);
        #[cfg(target_os = "linux")]
        let p = pat(&g, &d);
        #[cfg(not(target_os = "linux"))]
        let p = toned(&g);
        let c = obs::Client::connect(&sock, 0, &[]).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        // the client until `stop`: what it got, and on macOS whether the kept frame's surface changed meanwhile
        let th = thread::spawn({
            let stop = stop.clone();
            move || {
                use std::io::ErrorKind::{Interrupted, TimedOut};
                let mut c = c;
                let (mut list, mut fmt, mut frames, mut pcm) =
                    (vec![], None, vec![], (0usize, 0u32, 0u32));
                // the audio's timestamps: one went back, the last, how far behind mono() each came (least, most)
                let (mut back, mut ats, mut lag) = (false, 0u64, (i64::MAX, i64::MIN));
                let mut sel = false;
                #[cfg(not(target_os = "linux"))]
                let mut kept = None;
                while !stop.load(Relaxed) {
                    let m = match c.recv(Some(Duration::from_millis(5))) {
                        Ok(m) => m,
                        Err(e) if matches!(e.kind(), TimedOut | Interrupted) => continue,
                        Err(e) => panic!("recv: {e}"),
                    };
                    match m {
                        obs::Msg::Hello(v) => list = v,
                        obs::Msg::Format(2, f) => fmt = Some(f),
                        #[cfg(not(target_os = "linux"))]
                        obs::Msg::Frame {
                            src: 2, f, planes, ..
                        } => {
                            let at = [(0, 0), (f.w / 2, f.h / 2)];
                            let [a, b] = surf_px(&planes, &at)[..] else {
                                unreachable!()
                            };
                            frames.push((f.ts, [a[0], a[1], a[2], b[0], b[1], b[2]]));
                            match frames.len() {
                                10 => kept = Some((f.buf, planes, at, [a, b])),
                                _ => c.done(2, f.buf).unwrap(),
                            }
                        }
                        #[cfg(target_os = "linux")]
                        obs::Msg::Frame {
                            src: 2,
                            f,
                            planes,
                            sync,
                        } => {
                            let fd = planes[0].as_ref().unwrap().as_fd();
                            let mut pf = libc::pollfd {
                                fd: sync.as_ref().unwrap().as_fd().as_raw_fd(),
                                events: libc::POLLIN,
                                revents: 0,
                            };
                            assert_eq!(unsafe { libc::poll(&mut pf, 1, 1000) }, 1, "sync_file");
                            let n = (f.stride[0] * f.h) as usize;
                            let px = unsafe {
                                let m = libc::mmap(
                                    std::ptr::null_mut(),
                                    n,
                                    libc::PROT_READ,
                                    libc::MAP_SHARED,
                                    fd.as_raw_fd(),
                                    0,
                                );
                                assert_ne!(m, libc::MAP_FAILED);
                                let b = std::slice::from_raw_parts(m.cast::<u8>(), n);
                                let o =
                                    (f.off[0] + f.stride[0] * (f.h / 2) + 4 * (f.w / 2)) as usize;
                                let px = [b[0], b[1], b[2], b[o], b[o + 1], b[o + 2]];
                                libc::munmap(m, n);
                                px
                            };
                            frames.push((f.ts, px));
                            c.done(2, f.buf).unwrap();
                        }
                        obs::Msg::Audio {
                            src: 2,
                            ts,
                            rate,
                            ch,
                            pcm: x,
                        } => {
                            pcm = (pcm.0 + x.len(), rate, ch);
                            let d = mono() as i64 - ts as i64;
                            (back, ats, lag) = (back || ts < ats, ts, (lag.0.min(d), lag.1.max(d)));
                        }
                        _ => {}
                    }
                    if !list.is_empty() && !sel {
                        c.select(2).unwrap();
                        sel = true;
                    }
                }
                // the kept frame's surface as it came, then given back
                #[cfg(not(target_os = "linux"))]
                let kept = kept.map(|(buf, planes, at, was)| {
                    let now = surf_px(&planes, &at);
                    c.done(2, buf).unwrap();
                    (was, [now[0], now[1]])
                });
                #[cfg(target_os = "linux")]
                let kept: Option<([[u8; 4]; 2], [[u8; 4]; 2])> = None;
                (c, list, fmt, frames, pcm, (back, lag), kept)
            }
        });
        run(&mut l, &p, 2.5, |_| {});
        stop.store(true, Relaxed);
        let (mut c, list, fmt, frames, pcm, (back, lag), kept) = th.join().unwrap();
        let names: Vec<&str> = list.iter().map(|x| x.1.as_str()).collect();
        assert_eq!(names, ["360", "view"]);
        let f = fmt.unwrap();
        assert_eq!(
            (f.w, f.h, f.fourcc, f.modifier, f.rate, f.ch),
            (1920, 1080, OBS_FMT.drm(), obs::MOD_LINEAR, 48000, 2)
        );
        if !cfg!(target_os = "linux") {
            assert_eq!(f.fourcc, Fmt::Bgra.drm());
        }
        let gaps: Vec<u64> = frames.windows(2).map(|w| w[1].0 - w[0].0).collect();
        // frames drawn while the client held obs::HOLD never reached it (the output thread doesn't wait for it)
        let held = l.sh.lock().unwrap().st.obs.as_ref().unwrap()[1].held as u32;
        let px = |i: usize| -> [u8; 3] { frames[i].1[..3].try_into().unwrap() };
        let first = (0..30).min_by_key(|&n| err(px(0), col(n))).unwrap();
        // in order: the next frame may skip what was held back
        let (mut k, mut bad) = (first, 0);
        for (i, (_, p)) in frames.iter().enumerate() {
            if i > 0 {
                k = (k + 1..=k + 1 + held)
                    .min_by_key(|&j| err(px(i), col(j)))
                    .unwrap();
            }
            bad += (p[..3] != col(k) || p[3..] != col(k)) as usize;
        }
        println!(
            "OBS: {} frames from pattern {first}, {bad} not matching ({held} held back); ts gaps {:?} ns; audio {} \
             samples at {} Hz × {}",
            frames.len(),
            gaps.iter().min().zip(gaps.iter().max()),
            pcm.0,
            pcm.1,
            pcm.2
        );
        assert!(frames.len() >= 40 && bad == 0);
        // macOS and Windows: the frame the client kept, as it came until it gave it back
        assert_eq!(kept.is_some(), !cfg!(target_os = "linux"));
        if let Some((was, now)) = kept {
            assert_eq!(was, now, "the kept frame's surface was drawn into");
        }
        // on the clock's grid; a longer gap only where the clock missed ticks or every buffer was held
        let per = 1_000_000_000 / 30;
        let extra: u64 = gaps.iter().map(|g| g / per - 1).sum();
        assert!(gaps.iter().all(|&g| g >= per && g % per == 0), "{gaps:?}");
        let s = l.sh.lock().unwrap().st.clone();
        let v = &s.obs.as_ref().unwrap()[1];
        assert!(extra <= s.missed + v.skip + v.held);
        assert_eq!((pcm.1, pcm.2), (48000, 2));
        assert!(pcm.0 > 48000 * 2 * 3 / 2, "{} samples", pcm.0);
        // macOS and Windows: heard a moment before they came (a pass, the decode), on the clock OBS's own goes by,
        // rising
        println!(
            "audio: timestamps {:.1} to {:.1} ms behind mono",
            lag.0 as f64 / 1e6,
            lag.1 as f64 / 1e6
        );
        if !cfg!(target_os = "linux") {
            assert!(
                !back && lag.0 > -5_000_000 && lag.1 < 1_000_000_000,
                "{lag:?}"
            );
        }
        // no source selected: nothing renders
        c.select(0).unwrap();
        run(&mut l, &p, 0.2, |_| {
            while c.recv(Some(Duration::ZERO)).is_ok() {}
        });
        let n = p.lock().unwrap().n;
        run(&mut l, &p, 0.3, |_| {
            while c.recv(Some(Duration::ZERO)).is_ok() {}
        });
        assert_eq!(p.lock().unwrap().n, n, "rendered without a watcher");
        drop((c, l));
        // the socket gone with the server
        if let Some(d) = &dir {
            std::fs::remove_dir(&d.0).unwrap();
        }
    }

    /// A source whose every draw keeps the GPU busy by `spin` rounds a pixel; how often the outputs called it strained.
    #[cfg(target_os = "linux")]
    struct Load {
        g: Arc<Gpu>,
        pipe: wgpu::RenderPipeline,
        bg: wgpu::BindGroup,
        u: wgpu::Buffer,
        spin: u32,
        strained: u32,
    }

    #[cfg(target_os = "linux")]
    impl Load {
        fn new(g: &Arc<Gpu>) -> Load {
            const S: &str = r#"
@group(0) @binding(0) var<uniform> spin: vec4u;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) q: vec4f) -> @location(0) vec4f {
    var h = (u32(q.x) * 65599u + u32(q.y)) | 1u;
    for (var k = 0u; k < spin.x; k++) { h *= 747796405u; }
    return vec4f(select(1.0, 0.0, h == 0u));
}"#;
            let d = &g.device;
            let m = d.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(S.into()),
            });
            let pipe = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: None,
                vertex: wgpu::VertexState {
                    module: &m,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &m,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            let u = d.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bg = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipe.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: u.as_entire_binding(),
                }],
            });
            Load {
                g: g.clone(),
                pipe,
                bg,
                u,
                spin: 0,
                strained: 0,
            }
        }

        /// The `spin` whose 1080p draw takes the GPU 50 ms or more, longer than a tick at 30 fps: the quickest of 8 in a
        /// row, as an idle GPU clocks up first.
        fn slow(&mut self) -> u32 {
            let t = tex(&self.g, 1920, 1080, wgpu::TextureFormat::Rgba8Unorm);
            let v = t.create_view(&Default::default());
            self.spin = 1000;
            loop {
                let dt = (0..8)
                    .map(|_| {
                        let t = Instant::now();
                        self.draw(&v, [1920, 1080], false);
                        let w = wgpu::PollType::wait_indefinitely();
                        self.g.device.poll(w).unwrap();
                        t.elapsed()
                    })
                    .min()
                    .unwrap();
                if dt >= Duration::from_millis(50) {
                    println!("spin {}: {dt:?} a draw", self.spin);
                    return std::mem::take(&mut self.spin);
                }
                self.spin = self.spin * 3 / 2;
            }
        }
    }

    #[cfg(target_os = "linux")]
    impl Source for Load {
        fn name(&self) -> &str {
            "load"
        }

        fn tick(&mut self, _: u64) {}

        fn ready(&self) -> bool {
            true
        }

        fn draw(&mut self, t: &wgpu::TextureView, _: [u32; 2], _: bool) {
            let g = &self.g;
            let b = [self.spin, 0, 0, 0].map(u32::to_ne_bytes).concat();
            g.queue.write_buffer(&self.u, 0, &b);
            let mut e = g.device.create_command_encoder(&Default::default());
            {
                let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: t,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                p.set_pipeline(&self.pipe);
                p.set_bind_group(0, &self.bg, &[]);
                p.draw(0..3, 0..1);
            }
            g.queue.submit([e.finish()]);
        }

        fn asc(&mut self) -> Option<&[u8]> {
            None
        }

        fn audio(&mut self, _: &mut dyn FnMut(Option<u64>, &[u8])) {}

        fn strained(&mut self) {
            self.strained += 1;
        }
    }

    /// Linux: each output alone (RTMP, the OBS plugin, the PipeWire camera) calls its source strained
    /// ([`Source::strained`]) while the GPU takes longer than a tick for a frame, often enough for a RAFT back-off (a
    /// tenth of the ticks), and not while it keeps up, before or after.
    #[cfg(target_os = "linux")]
    #[test]
    fn strained() {
        // timed, and it starves the GPU: not beside the footage tests
        let _e = crate::gpu::Engine::alone();
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let spin = Load::new(&g).slow();
        for what in ["rtmp", "obs", "camera"] {
            let need = match what {
                "rtmp" => Some(("ffmpeg", "-version")),
                "camera" => Some(("gst-launch-1.0", "--version")),
                _ => None,
            };
            if let Some((c, _)) = need.filter(|(c, v)| tool(c, &[v]).is_none()) {
                eprintln!("no {c}: {what} skipped");
                continue;
            }
            let mut hook = Hook::default();
            let (mut _kid, mut _dir) = (None, None);
            let sock = match what {
                "rtmp" => {
                    let (k, url, _) = serve(&out("live-strained.flv"));
                    (_kid, hook.rtmp, hook.kbps) = (Some(k), Some(url), Some(4000));
                    None
                }
                "obs" => {
                    let (d, s) = obs_addr("strained");
                    (_dir, hook.obs, hook.sock) = (d, true, Some(s.clone()));
                    Some(s)
                }
                _ => {
                    hook.cam = true;
                    None
                }
            };
            let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
            let p = Arc::new(Mutex::new(Load::new(&g)));
            l.tick(Some(p.clone() as Src));
            if what == "camera" {
                let t = Instant::now();
                while last(&l).cam.is_none_or(|c| c.node.is_none()) {
                    assert!(t.elapsed() < Duration::from_secs(5), "no camera node");
                    thread::sleep(Duration::from_millis(10));
                }
                let mut c = std::process::Command::new("gst-launch-1.0");
                c.stdio_only().args([
                    "-q",
                    "pipewiresrc",
                    "target-object=x5desk.x5-camera--x5desk-",
                    "!",
                    "video/x-raw,format=NV12,width=1920,height=1080",
                    "!",
                    "fakesink",
                ]);
                _kid = Some(Kid::new(&mut c, &out("live-strained-camera")));
            }
            let mut c = sock.map(|s| obs::Client::connect(&s, 0, &[]).unwrap());
            let sent = |l: &Live| {
                let s = l.sh.lock().unwrap();
                match what {
                    "rtmp" => s.st.rtmp.as_ref().map_or(0, |t| t.f),
                    "obs" => s.st.obs.as_ref().map_or(0, |o| o[1].sent),
                    _ => s.st.cam.as_ref().map_or(0, |c| c.sent),
                }
            };
            // the OBS client takes the view and gives each frame back at once
            let mut run = |secs: f64| {
                let t = Instant::now();
                while t.elapsed().as_secs_f64() < secs {
                    while let Some(c) = &mut c {
                        match c.recv(Some(Duration::ZERO)) {
                            Ok(obs::Msg::Hello(_)) => c.select(2).unwrap(),
                            Ok(obs::Msg::Frame { src, f, .. }) => c.done(src, f.buf).unwrap(),
                            Ok(_) => {}
                            Err(_) => break,
                        }
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            };
            let t = Instant::now();
            while sent(&l) < 10 {
                assert!(t.elapsed() < Duration::from_secs(10), "{what}: no frames");
                run(0.05);
            }
            // strained calls and frames sent over 2 s of 60 ticks: the GPU keeping up, not, again
            let n = [0, spin, 0].map(|spin| {
                p.lock().unwrap().spin = spin;
                run(1.0);
                let a = (p.lock().unwrap().strained, sent(&l));
                run(2.0);
                (p.lock().unwrap().strained - a.0, sent(&l) - a.1)
            });
            println!("{what}: strained calls, frames sent in 2 s: {n:?}");
            assert!(n[0].0 < 6 && n[1].0 >= 12 && n[2].0 < 6, "{what}: {n:?}");
        }
    }

    /// macOS and Windows: the plugin's slot ([`slot`]) in a ring for a client holding HOLD: never one the client holds
    /// nor one whose frame is pending (a frame's GPU work takes about 1 ms, so `obs` can't catch this), round robin
    /// over the rest; none when each is one or the other (the tick skips). A strain on the GPU ([`gpu_bound`]) when a
    /// frame's work is still pending a period on, whether a slot is free or not; not right after its submit, nor when
    /// the client holds them all.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn slots() {
        let g = Gpu::new().unwrap();
        let mut r = surf::Ring::new(&g, 16, 16, obs::HOLD + 1).unwrap();
        let n = r.imgs.len();
        // frames of slots `bufs` pending as step leaves them: converted, their completion committed a period ago
        let per = Duration::from_millis(33);
        let pend = |r: &surf::Ring, bufs: &[usize]| -> VecDeque<Pend> {
            (bufs.iter())
                .map(|&b| Pend {
                    f: Frame {
                        buf: b as u32,
                        ..Default::default()
                    },
                    done: r.imgs[b].release(&g, &thread::current()).unwrap(),
                    t: Instant::now() - per,
                })
                .collect()
        };
        let none = |_| false;
        let all: Vec<_> = (0..n)
            .map(|_| slot(&mut r, none, &VecDeque::new()))
            .collect();
        assert_eq!(all, (0..n).map(Some).collect::<Vec<_>>());
        // slot 1 held, 2 pending: neither, over two rounds
        let p = pend(&r, &[2]);
        let got: Vec<_> = (0..2 * n).map(|_| slot(&mut r, |b| b == 1, &p)).collect();
        assert!(
            got.iter().all(|i| i.is_some_and(|i| i != 1 && i != 2)),
            "{got:?}"
        );
        let free: Vec<_> = (0..n).filter(|&i| i != 1 && i != 2).map(Some).collect();
        assert_eq!(got[..n - 2], free);
        // all but one held, that one pending a period on: none, and the GPU is to blame (RAFT backs off)
        let p = pend(&r, &[n - 1]);
        let i = slot(&mut r, |b| (b as usize) < n - 1, &p);
        assert_eq!((i, gpu_bound(&p, per)), (None, true));
        // the same on a catch-up tick right after the one that submitted it: not yet the GPU's doing
        let mut q = pend(&r, &[n - 1]);
        q[0].t = Instant::now();
        let i = slot(&mut r, |b| (b as usize) < n - 1, &q);
        assert_eq!((i, gpu_bound(&q, per)), (None, false));
        // all held by the client (OBS stalled), none pending: none, but not the GPU's doing
        let i = slot(&mut r, |_| true, &VecDeque::new());
        assert_eq!((i, gpu_bound(&VecDeque::new(), per)), (None, false));
        // a free slot: the GPU still to blame for a frame pending a period on, not for one just submitted
        let i = slot(&mut r, |b| b != 0, &p);
        assert_eq!(
            (i, gpu_bound(&p, per), gpu_bound(&q, per)),
            (Some(0), true, false)
        );
        // every slot pending: none; its GPU work done (the frame sent, out of `pend`): free again
        let p = pend(&r, &(0..n).collect::<Vec<_>>());
        let i = slot(&mut r, none, &p);
        assert_eq!((i, gpu_bound(&p, per)), (None, true));
        // RTMP's full encoder: the GPU's doing while a frame before the last lacks its copy, not VideoToolbox's
        // backlog (all copied) nor the frame of the tick just before
        assert!(copy_bound(5, 8) && copy_bound(0, 2));
        assert!(!copy_bound(8, 8) && !copy_bound(7, 8));
        let t = Instant::now();
        while !p.iter().all(|x| x.done.ready().unwrap()) {
            assert!(t.elapsed() < Duration::from_secs(5), "GPU work not done");
            thread::sleep(Duration::from_millis(1));
        }
        assert!(slot(&mut r, none, &VecDeque::new()).is_some());
    }

    /// macOS and Windows: a second X5Desk on the name one serves (here a second Live in this process) fails to serve
    /// OBS, its card saying another X5Desk does (§9); the first keeps serving: a client still connects to it.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn obs_taken() {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let (_, sock) = obs_addr("taken");
        let hook = Hook {
            obs: true,
            sock: Some(sock.clone()),
            ..Default::default()
        };
        let l = Live::new(&g, &cx, &egui::Context::default(), Some(hook.clone()));
        let s = last(&l);
        assert!(s.err[1].is_none() && s.obs.is_some(), "{:?}", s.err);
        let l2 = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        let s2 = last(&l2);
        let e = TAKEN;
        assert!(
            s2.obs.is_none() && s2.err[1].as_deref() == Some(e),
            "{:?}",
            s2.err
        );
        assert_eq!(
            states(&l2.set, true, &s2, true, None, None, false)[1],
            On::Failed(e.into())
        );
        drop(l2);
        assert!(last(&l).obs.is_some());
        let c = obs::Client::connect(&sock, 0, &[]).unwrap();
        drop((c, l));
    }

    /// Where a test's OBS server listens: Linux a socket in a dir of its own (removed with it), macOS a Mach service
    /// name of its own (`io.github.anlumo.x5desk.test.live-<what>.<pid>`), Windows a pipe of its own, never the user's.
    #[cfg(target_os = "linux")]
    fn obs_addr(what: &str) -> (Option<Rm>, PathBuf) {
        let run_dir =
            std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = Rm(run_dir.join(format!("x5desk-live-{what}-{}", std::process::id())));
        let sock = dir.0.join("obs.sock");
        (Some(dir), sock)
    }

    #[cfg(target_os = "macos")]
    fn obs_addr(what: &str) -> (Option<Rm>, PathBuf) {
        let n = format!(
            "io.github.anlumo.x5desk.test.live-{what}.{}",
            std::process::id()
        );
        (None, n.into())
    }

    #[cfg(windows)]
    fn obs_addr(what: &str) -> (Option<Rm>, PathBuf) {
        let n = format!(r"\\.\pipe\x5desk-test-live-{what}-{}", std::process::id());
        (None, n.into())
    }

    /// Windows: the pixels `at` (RGBA) of a frame's texture, opened by its share handle on a D3D11 device of the
    /// thread's own, as OBS does.
    #[cfg(windows)]
    fn surf_px(planes: &[Option<obs::Handle>; 4], at: &[(u32, u32)]) -> Vec<[u8; 4]> {
        thread_local!(static R: surf::Reader = surf::Reader::new(&Gpu::new().unwrap()).unwrap());
        let (b, w) = R.with(|r| r.read(planes[0].expect("no plane").raw()).unwrap());
        (at.iter())
            .map(|&(x, y)| {
                let o = ((y * w + x) * 4) as usize;
                [b[o + 2], b[o + 1], b[o], b[o + 3]]
            })
            .collect()
    }

    /// macOS: the pixels `at` (RGBA) of a frame's IOSurface, which its first plane's port names. The app sent it once
    /// its GPU work was done, so the read-only lock has nothing to wait for in this process.
    #[cfg(target_os = "macos")]
    fn surf_px(planes: &[Option<obs::Handle>; 4], at: &[(u32, u32)]) -> Vec<[u8; 4]> {
        let s = surf::lookup(planes[0].as_ref().expect("no plane").raw()).expect("no IOSurface");
        surf::read(&s, |b, stride| {
            (at.iter())
                .map(|&(x, y)| {
                    let o = y as usize * stride + x as usize * 4;
                    [b[o + 2], b[o + 1], b[o], b[o + 3]]
                })
                .collect()
        })
    }

    /// macOS: a 3 s 48 kHz stereo sine as AAC in an .m4a, made once per process in the temp dir (a WAV written here,
    /// `afconvert`): the pattern's sound for the OBS tests, which then need no samples.
    #[cfg(target_os = "macos")]
    fn tone() -> &'static Path {
        static T: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        T.get_or_init(|| {
            let d = std::env::temp_dir().join(format!("x5desk-tone-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            let (wav, m4a) = (d.join("tone.wav"), d.join("tone.m4a"));
            let (rate, n) = (48000u32, 3 * 48000u32);
            let mut b = Vec::with_capacity(44 + n as usize * 4);
            let u32le = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
            b.extend_from_slice(b"RIFF");
            u32le(&mut b, 36 + n * 4);
            b.extend_from_slice(b"WAVEfmt ");
            u32le(&mut b, 16);
            b.extend_from_slice(&[1, 0, 2, 0]);
            u32le(&mut b, rate);
            u32le(&mut b, rate * 4);
            b.extend_from_slice(&[4, 0, 16, 0]);
            b.extend_from_slice(b"data");
            u32le(&mut b, n * 4);
            for i in 0..n {
                let v = (0.3
                    * (i as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin()
                    * 32767.0) as i16;
                b.extend_from_slice(&[v.to_le_bytes(), v.to_le_bytes()].concat());
            }
            std::fs::write(&wav, b).unwrap();
            tool(
                "/usr/bin/afconvert",
                &[
                    "-f",
                    "m4af",
                    "-d",
                    "aac",
                    wav.to_str().unwrap(),
                    m4a.to_str().unwrap(),
                ],
            )
            .expect("afconvert");
            let _ = std::fs::remove_file(&wav);
            m4a
        })
    }

    /// Windows: the same length and layout from the workspace's encoder.
    #[cfg(windows)]
    fn tone() -> &'static Path {
        static T: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        T.get_or_init(|| {
            let p = out("tone.m4a");
            media::synth::m4a(&p, &[440.0, 440.0]);
            p
        })
    }

    /// macOS and Windows: the pattern with the tone's sound.
    #[cfg(not(target_os = "linux"))]
    fn toned(g: &Arc<Gpu>) -> Arc<Mutex<Pat>> {
        let p = silent(g);
        let tap = Tap::open(tone());
        assert!(tap.is_some(), "{}: no AAC track", tone().display());
        p.lock().unwrap().tap = tap;
        p
    }

    /// macOS: Syphon.framework, which the Syphon tests need: they fail without it, naming the script that builds it.
    #[cfg(target_os = "macos")]
    fn framework() {
        if let Err(e) = syphon::lib() {
            panic!("{e}")
        }
    }

    /// macOS: what the hook's Syphon names end in, a test's own (`syname`); dropping it removes their lock's file (the
    /// app removes it too when it gives the lock back).
    #[cfg(target_os = "macos")]
    struct Sfx(String);

    #[cfg(target_os = "macos")]
    impl Sfx {
        fn new(test: &str) -> Sfx {
            Sfx(format!("{test}-{}", std::process::id()))
        }
    }

    #[cfg(target_os = "macos")]
    impl Sfx {
        fn lock(&self) -> PathBuf {
            sydir().unwrap().join(format!("syphon-{}.lock", self.0))
        }
    }

    #[cfg(target_os = "macos")]
    impl Drop for Sfx {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.lock());
        }
    }

    /// macOS and Windows: the pattern without sound (Syphon carries none).
    #[cfg(not(target_os = "linux"))]
    fn silent(g: &Arc<Gpu>) -> Arc<Mutex<Pat>> {
        Arc::new(Mutex::new(Pat {
            g: g.clone(),
            n: 0,
            tap: None,
            t0: None,
            back: 0,
            subj: None,
        }))
    }

    /// The outputs' state as the thread's last pass handed it over.
    fn last(l: &Live) -> Stat {
        l.sh.lock().unwrap().st.clone()
    }

    /// macOS: pixel `(x, y)` (RGBA) of a Syphon surface's bytes (BGRA) `w` wide.
    #[cfg(target_os = "macos")]
    fn rgba(b: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let o = ((y * w + x) * 4) as usize;
        [b[o + 2], b[o + 1], b[o], b[o + 3]]
    }

    /// macOS: the Syphon servers through the hook, a client of the framework in this process standing in for OBS's
    /// Syphon Client: named `360 <sfx>` and `view <sfx>`; nothing rendered or published without a client; the view's
    /// frames in order (the pattern's flat colours, the same at the top left and the centre, opaque), one new-frame
    /// call per frame published, at the clock's rate; nothing rendered once the client left; a second X5Desk with
    /// the same names fails to start them; Stop clears the surface a client kept and keeps the servers, which Go live
    /// publishes on again; the card switched off retires them (live or stopped), the lock's file removed.
    #[cfg(target_os = "macos")]
    #[test]
    fn syphon() {
        framework();
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let sfx = Sfx::new("syphon");
        let hook = Hook {
            sy: true,
            syname: Some(sfx.0.clone()),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook.clone()));
        let s = last(&l);
        assert_eq!(s.err[3], None);
        assert!(s.obs.is_none(), "the OBS source started too");
        let desc = s.sy.unwrap().map(|o| o.desc.unwrap());
        for (d, (_, name, ..)) in desc.iter().zip(OBS) {
            let (n, app) = syphon::names(d).unwrap();
            assert_eq!(n, format!("{name} {}", sfx.0));
            assert!(!app.is_empty() && d.uuid().starts_with("info.v002.Syphon."));
        }
        let p = silent(&g);
        run(&mut l, &p, 0.3, |_| {});
        let s = last(&l);
        assert_eq!(p.lock().unwrap().n, 0, "rendered without a client");
        assert!(s.sy.unwrap().iter().all(|o| !o.on && o.sent == 0));

        // a client of the view: the top left and the centre of each frame it read, the pattern's index there
        let c = syphon::Client::new(&g, &desc[1]).unwrap();
        let (_, _, w, h, _) = OBS[1];
        let (mut seen, mut read, mut k) = (vec![], 0, None);
        let mut f0 = None;
        // 2.5 s, longer until 20 frames were read (a read takes long in a loaded debug run)
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(2500)
            || seen.len() < 20 && t.elapsed() < Duration::from_secs(10)
        {
            run(&mut l, &p, 0.5, |l| {
                let n = c.frames();
                if n == read {
                    return;
                }
                read = n;
                f0 = f0.or(Some((n, Instant::now(), last(l).missed)));
                let (b, _) = syphon::read(&g, &c.image().unwrap()).unwrap();
                let px = [rgba(&b, w, 0, 0), rgba(&b, w, w / 2, h / 2)];
                let drawn = p.lock().unwrap().n;
                let j = (k.map_or(0, |k| k + 1)..drawn).find(|&j| px[0][..3] == col(j));
                seen.push((px, j));
                k = j.or(k);
            });
        }
        let (frames, t1, s) = (c.frames(), Instant::now(), last(&l));
        let (n0, t0, m0) = f0.expect("no frame");
        let v = &s.sy.as_ref().unwrap()[1];
        let (dt, missed) = ((t1 - t0).as_secs_f64(), s.missed - m0);
        let bad: Vec<_> = (seen.iter())
            .filter(|(px, j)| j.is_none() || px[0] != px[1] || px[0][3] != 255)
            .collect();
        println!(
            "Syphon view: {} frames heard, {} read, sent {}; {:.1} fps over {dt:.2} s, {missed} ticks missed; {} not \
             in order: {:?}",
            frames,
            seen.len(),
            v.sent,
            (frames - n0) as f64 / dt,
            bad.len(),
            bad.first()
        );
        assert!(seen.len() >= 20 && bad.is_empty());
        assert!(v.on && frames.abs_diff(v.sent as usize) <= 2);
        // the clock's rate, where it missed no ticks (a stalled thread)
        assert!(
            (frames - n0) as f64 + missed as f64 >= 27.0 * dt,
            "{frames} frames"
        );
        assert!(!s.sy.as_ref().unwrap()[0].on && s.sy.as_ref().unwrap()[0].sent == 0);

        // the client leaves: nothing renders
        c.stop();
        run(&mut l, &p, 0.3, |_| {});
        let n = p.lock().unwrap().n;
        run(&mut l, &p, 0.3, |_| {});
        assert_eq!(p.lock().unwrap().n, n, "rendered without a client");
        assert!(!last(&l).sy.unwrap()[1].on);

        // another X5Desk with the same names
        let l2 = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        let s2 = last(&l2);
        let e = "another X5Desk publishes the Syphon sources";
        assert!(
            s2.sy.is_none() && s2.err[3].as_deref() == Some(e),
            "{:?}",
            s2.err
        );
        assert_eq!(
            states(&l2.set, true, &s2, true, None, None, false)[3],
            On::Failed(e.into())
        );
        drop(l2);
        assert!(last(&l).sy.is_some());

        // Stop: the surface a client keeps (as OBS does) cleared, the servers kept (the UUIDs OBS saved stay theirs),
        // nothing rendered. The view as it is now: without a client it may have been made again at a mark (`REMAKE`)
        let view = last(&l).sy.unwrap()[1].desc.clone().unwrap();
        let c = syphon::Client::new(&g, &view).unwrap();
        run(&mut l, &p, 0.5, |_| {});
        let kept = c.image().expect("no frame");
        let nz = || {
            (syphon::read(&g, &kept).unwrap().0.iter())
                .filter(|&&x| x != 0)
                .count()
        };
        assert!(nz() > 0);
        let go = |l: &Live, live: bool, sy: bool| {
            let mut s = l.sh.lock().unwrap();
            (s.live, s.set.sy) = (live, sy);
            drop(s);
            l.th.as_ref().unwrap().thread().unpark();
        };
        // the view's UUID (the 360's, unwatched, changes at the marks)
        let ids = |l: &Live| {
            last(l)
                .sy
                .map(|o| o[1].desc.as_ref().map(syphon::Desc::uuid))
        };
        let wait = |what: &str, f: &dyn Fn() -> bool| {
            let t = Instant::now();
            while !f() {
                assert!(t.elapsed() < Duration::from_secs(3), "{what}");
                thread::sleep(Duration::from_millis(5));
            }
        };
        let ids0 = ids(&l);
        assert!(ids0.is_some());
        assert_eq!(l.streams()().as_deref(), Some(SY_NAME), "live");
        go(&l, false, true);
        // stopped, its servers kept: nothing streams the player (agents' player tools may change it)
        assert_eq!(l.streams()(), None, "Stop: kept servers stream nothing");
        wait("not cleared at Stop", &|| nz() == 0);
        let n = p.lock().unwrap().n;
        run(&mut l, &p, 0.3, |_| {});
        assert_eq!(p.lock().unwrap().n, n, "rendered while stopped");
        assert!(c.valid() && ids(&l) == ids0, "Stop retired the servers");
        assert_eq!(nz(), 0);
        assert_eq!(l.streams()(), None, "Stop: kept servers stream nothing");
        // Go live: the same servers, the client hears of frames again
        let f = c.frames();
        go(&l, true, true);
        assert_eq!(l.streams()().as_deref(), Some(SY_NAME), "Go live");
        run(&mut l, &p, 0.5, |_| {});
        assert!(
            c.frames() > f + 5,
            "{} frames after Go live",
            c.frames() - f
        );
        assert!(c.valid() && ids(&l) == ids0 && nz() > 0);
        // the card switched off: cleared, then retired, the lock's file gone
        go(&l, true, false);
        wait("not retired at the switch", &|| {
            last(&l).sy.is_none() && !c.valid()
        });
        assert_eq!(nz(), 0, "retired, the kept surface not cleared");
        assert!(!sfx.lock().exists());
        // on again: new servers; Stop keeps them, the card off then retires them
        go(&l, true, true);
        wait("not started again", &|| last(&l).sy.is_some());
        assert!(ids(&l).is_some_and(|v| v != ids0.clone().unwrap()));
        go(&l, false, true);
        run(&mut l, &p, 0.2, |_| {});
        assert!(last(&l).sy.is_some() && sfx.lock().exists());
        go(&l, false, false);
        wait("not retired at the switch, stopped", &|| {
            last(&l).sy.is_none()
        });
        assert!(!sfx.lock().exists());
        drop(l);
    }

    /// macOS: the Syphon view source with a background behind the followed person, read as a Syphon client reads it
    /// (its top left pixel; Allow Transparency in OBS shows the alpha): transparent, frames go as drawn (alpha 255)
    /// until the worker published its first mask, then with alpha 0 there, far from the subject's box, in the frame's
    /// own colour (straight alpha); blurred, alpha 255 in the frame's colour; nobody followed, as drawn again, the
    /// worker gone. The Stream place's preview with it (RTMP's picture while RTMP is on), as `obs_bg` checks it.
    #[cfg(target_os = "macos")]
    #[test]
    fn syphon_bg() {
        framework();
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let sfx = Sfx::new("syphon-bg");
        let hook = Hook {
            sy: true,
            syname: Some(sfx.0.clone()),
            bg: Some((Bg::Clear, None)),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        let p = silent(&g);
        p.lock().unwrap().subj = Some(Some([800.0, 200.0, 1100.0, 1000.0]));
        l.tick(Some(p.clone() as Src));
        let pvt = tex(&g, 1024, 576, wgpu::TextureFormat::Rgba8Unorm);
        l.sh.lock().unwrap().pv = Some((pvt.create_view(&Default::default()), [1024, 576], false));
        let pvpx = || {
            let px = stitch::read_texture(&g.device, &g.queue, &pvt);
            [10, 32].map(|x| {
                let o = (10 * 1024 + x) * 4;
                [px[o], px[o + 1], px[o + 2], px[o + 3]]
            })
        };
        let checker = |p: [[u8; 4]; 2]| {
            let grey = |q: [u8; 4], v: u8| q[..3].iter().all(|c| c.abs_diff(v) <= 2) && q[3] == 255;
            (grey(p[0], 153) && grey(p[1], 102)) || (grey(p[0], 102) && grey(p[1], 153))
        };
        let desc = last(&l).sy.unwrap()[1].desc.clone().unwrap();
        let c = syphon::Client::new(&g, &desc).unwrap();
        let w = OBS[1].2;
        // the top left pixel of the frame the client heard of last, if new since the last call; the background's state
        let mut read = 0;
        let mut frame = |l: &Live| {
            let n = c.frames();
            let px = (n > read).then(|| {
                read = n;
                rgba(&syphon::read(&g, &c.image().unwrap()).unwrap().0, w, 0, 0)
            });
            let mut s = l.sh.lock().unwrap();
            s.seen = Some(Instant::now());
            (px, s.st.bg.clone())
        };
        let mut until =
            |what: &str, secs: u64, f: &mut dyn FnMut([u8; 4], Option<&Bgs>) -> bool| {
                let t = Instant::now();
                let (mut n, mut last) = (0, None);
                loop {
                    let (px, b) = frame(&l);
                    if let Some(px) = px {
                        n += 1;
                        if f(px, b.as_ref()) {
                            println!(
                                "{what}: after {:.1} s, {n} frames: {px:?}, {b:?}",
                                t.elapsed().as_secs_f64()
                            );
                            return px;
                        }
                        last = Some(px);
                    }
                    assert!(
                        t.elapsed() < Duration::from_secs(secs),
                        "{what}: {n} frames, the last {last:?}, {b:?}"
                    );
                    thread::sleep(Duration::from_millis(5));
                }
            };
        let flat = |px: [u8; 4]| (0..200).any(|n| err(px[..3].try_into().unwrap(), col(n)) <= 2);
        let px = until("as drawn first", 30, &mut |px, b| {
            px[3] == 255 && b.is_none_or(|b| b.n[0] == 0)
        });
        assert!(flat(px));
        let px = until("transparent", 300, &mut |px, _| px[3] == 0);
        assert!(flat(px), "straight alpha: the frame's own colour {px:?}");
        until("the preview over the checkerboard", 10, &mut |_, _| {
            checker(pvpx())
        });
        let s = last(&l);
        assert!(s.subj && (s.bg.as_ref()).is_some_and(|b| b.masks > 0 && b.err.is_none()));
        let th = l.th.as_ref().unwrap().thread().clone();
        l.sh.lock().unwrap().set.bg = Bg::Blur;
        th.unpark();
        let px = until("blurred", 10, &mut |px, _| px[3] == 255);
        assert!(flat(px), "{px:?}");
        until("the preview blurred", 10, &mut |_, _| {
            pvpx().iter().all(|q| q[3] == 255 && flat(*q))
        });
        l.sh.lock().unwrap().set.bg = Bg::Clear;
        th.unpark();
        until("transparent again", 10, &mut |px, _| px[3] == 0);
        until(
            "the preview over the checkerboard again",
            10,
            &mut |_, _| checker(pvpx()),
        );
        // RTMP on (it fails: no URL): the preview shows its picture, the view without the background, which OBS keeps
        l.sh.lock().unwrap().set.rtmp = true;
        th.unpark();
        until("RTMP's picture in the preview", 10, &mut |px, _| {
            px[3] == 0 && pvpx().iter().all(|q| q[3] == 255 && flat(*q))
        });
        l.sh.lock().unwrap().set.rtmp = false;
        th.unpark();
        until(
            "the preview over the checkerboard, RTMP off",
            10,
            &mut |_, _| checker(pvpx()),
        );
        p.lock().unwrap().subj = None;
        until("nobody followed", 10, &mut |px, b| {
            px[3] == 255 && b.is_none()
        });
        let s = last(&l);
        let v = &s.sy.as_ref().unwrap()[1];
        println!(
            "clock: {} made, {} late (max {:.1} ms), {} missed; view: sent {}",
            s.made.0,
            s.made.1,
            s.made.2 as f64 / 1e6,
            s.missed,
            v.sent
        );
    }

    /// A frame of the Stream place, 1600 × 2000, with the events `ev`: its AccessKit tree (AccessKit on in `ctx`).
    fn screen(
        ctx: &egui::Context,
        rs: &RenderState,
        cap: &mut Capture,
        l: &mut Live,
        t: &mut f64,
        ev: Vec<egui::Event>,
    ) -> egui::accesskit::TreeUpdate {
        *t += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 2000.0),
            )),
            time: Some(*t),
            events: ev,
            ..Default::default()
        };
        let mut o = ctx.run_ui(raw, |ui| l.ui(ui, rs, Srcs { player: None, cap }));
        o.textures_delta.clear();
        o.platform_output.accesskit_update.expect("AccessKit is on")
    }

    /// A frame's texts: its nodes' values and labels.
    fn texts(u: &egui::accesskit::TreeUpdate) -> Vec<String> {
        (u.nodes.iter())
            .flat_map(|(_, x)| [x.value(), x.label()])
            .flatten()
            .map(str::to_owned)
            .collect()
    }

    /// macOS: the Syphon card's lines beside the OBS source's card: its name and what it is, ready (Syphon.framework
    /// there) or why it can't run (missing), its switch's setting; with it on, Allow Transparency with the transparent
    /// background, the sound note with the Player as the source; none with it off, nor with the background off and the
    /// live preview as the source. The background both take has a card of its own, once. Nothing names the Linux plugin.
    #[cfg(target_os = "macos")]
    #[test]
    fn syphon_card() {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let rs = crate::capture::tests::render(&g);
        let mut cap = Capture::new(&g, &cx, &ctx, Default::default(), None);
        let hook = Hook {
            sy: true,
            wait: true,
            bg: Some((Bg::Clear, None)),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &ctx, Some(hook));
        let mut t = 0.0;
        let mut texts = |l: &mut Live| texts(&screen(&ctx, &rs, &mut cap, l, &mut t, vec![]));
        let x = texts(&mut l);
        let has = |x: &[String], s: &str| x.iter().any(|v| v.starts_with(s));
        let ready = match syphon::lib() {
            Ok(_) => "Ready: starts with Go live",
            Err(_) => "Syphon.framework missing: packaging/macos/syphon.sh builds it",
        };
        for s in [
            "Syphon",
            "OBS source",
            "For OBS's Syphon Client and other Syphon apps: [X5Desk] view or [X5Desk] 360",
            ready,
            "In OBS, check Allow Transparency on the Syphon Client source",
            BG_NAME,
            "For the view that OBS and Syphon get.",
            "Sound doesn't go through Syphon: the OBS source carries it.",
        ] {
            assert!(has(&x, s), "no {s:?} in {x:#?}");
        }
        // the card's old name had OBS in brackets after Syphon
        assert!(!has(&x, "Syphon (") && !x.iter().any(|v| v.contains("x5desk-obs.so")));
        // the PipeWire camera's card: Linux only
        assert!(has(&x, "Linux only (PipeWire)"));
        let quiet = |x: &[String]| {
            !has(x, "In OBS, check Allow Transparency") && !has(x, "Sound doesn't go")
        };
        // one label: AccessKit has its node and its text run
        assert_eq!(x.iter().filter(|v| *v == BG_NAME).count(), 2, "{x:#?}");
        // switched off: no note
        l.set.sy = false;
        let x = texts(&mut l);
        assert!(quiet(&x), "{x:#?}");
        (l.set.sy, l.set.bg, l.pick) = (true, Bg::Off, Pick::Preview);
        let x = texts(&mut l);
        assert!(quiet(&x));
        assert_eq!(
            missing(
                "Syphon.framework missing (app frameworks: none): packaging/macos/syphon.sh builds it"
            ),
            "Syphon.framework missing: packaging/macos/syphon.sh builds it"
        );
        assert_eq!(missing("Syphon: dlopen failed"), "Syphon: dlopen failed");
        assert_eq!(SYW[2], "a client takes the view");
        assert_eq!(WATCH[2], "OBS shows the view");
    }

    /// The OBS card: what it is (add "X5 Camera (X5Desk)" in OBS), never "Linux only" on macOS, its switch flips the
    /// setting, Ready while on and not live; its switch's tip names the plugin and where it is served (macOS: the
    /// .plugin and the service name; Windows: the .dll and the pipe; never "only"; Linux: the .so and the socket).
    /// macOS and Windows: the plugin's line (one of its states) on the card.
    #[test]
    fn obs_card() {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let rs = crate::capture::tests::render(&g);
        let mut cap = Capture::new(&g, &cx, &ctx, Default::default(), None);
        // a socket or name of its own: on Linux the default needs XDG_RUNTIME_DIR, which a bare ssh run lacks
        let (_dir, sock) = obs_addr("card");
        let hook = Hook {
            obs: true,
            wait: true,
            sock: Some(sock.clone()),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &ctx, Some(hook));
        assert_eq!(l.sock.as_deref(), Some(sock.as_path()));
        let mut t = 0.0;
        let u = screen(&ctx, &rs, &mut cap, &mut l, &mut t, vec![]);
        // macOS and Windows: the plugin's line (one of its states) once a thread read it
        #[cfg(not(target_os = "linux"))]
        let u = {
            let mut u = u;
            let st = [
                "No OBS plugin here to install",
                "OBS doesn't have the plugin yet",
                "OBS has ",
            ];
            let t0 = Instant::now();
            while !texts(&u)
                .iter()
                .any(|v| st.iter().any(|s| v.starts_with(s)))
            {
                let x = texts(&u);
                assert!(
                    t0.elapsed() < Duration::from_secs(10),
                    "no plugin line in {x:#?}"
                );
                thread::sleep(Duration::from_millis(10));
                u = screen(&ctx, &rs, &mut cap, &mut l, &mut t, vec![]);
            }
            u
        };
        let x = texts(&u);
        let has = |s: &str| x.iter().any(|v| v.starts_with(s));
        assert!(
            has("OBS source") && has("Add \"X5 Camera (X5Desk)\" in OBS; frames stay on the GPU"),
            "{x:#?}"
        );
        assert_eq!(
            states(&l.set, false, &Stat::default(), true, None, None, LINUX)[1],
            On::Ready
        );
        assert!(has("Ready: starts with Go live"));
        if cfg!(target_os = "macos") {
            // only the PipeWire camera's card says so
            assert!(
                x.iter().filter(|v| v.contains("Linux")).all(|v| v == ONLY),
                "{x:#?}"
            );
        }
        // a click on its switch turns it off
        let (_, n) = (u.nodes.iter())
            .find(|(_, n)| n.role() == egui::Role::Switch && n.label() == Some(OBS_NAME))
            .expect("no switch");
        let b = n.bounds().unwrap();
        let m = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
        let press = |pressed| egui::Event::PointerButton {
            pos: m,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        assert!(l.set.obs);
        for ev in [egui::Event::PointerMoved(m), press(true), press(false)] {
            screen(&ctx, &rs, &mut cap, &mut l, &mut t, vec![ev]);
        }
        assert!(!l.set.obs);
        let (sub, tip) = obs_texts(l.sock.as_deref());
        assert_eq!(
            sub,
            "Add \"X5 Camera (X5Desk)\" in OBS; frames stay on the GPU"
        );
        let at = l.sock.clone().unwrap();
        assert!(tip.contains(&at.display().to_string()), "{tip}");
        #[cfg(target_os = "macos")]
        assert!(
            tip.contains("x5desk-obs.plugin") && !tip.contains("only"),
            "{tip}"
        );
        #[cfg(windows)]
        assert!(
            tip.contains("x5desk-obs.dll") && !tip.contains("only"),
            "{tip}"
        );
        #[cfg(target_os = "linux")]
        assert!(tip.contains("x5desk-obs.so"), "{tip}");
        let n = obs_texts(Some(Path::new("io.github.anlumo.x5desk.test.card"))).1;
        assert!(n.contains("io.github.anlumo.x5desk.test.card"), "{n}");
    }

    /// Where the OBS output serves: a hook run's own name on macOS and Windows (never the user's), the hook's when it
    /// names one, `live::obs::path` without the hook; on Linux the hook's socket, else the runtime folder's, as before.
    #[test]
    fn obs_sock() {
        let x = PathBuf::from("io.github.anlumo.x5desk.test.sock.1");
        let named = Hook {
            sock: Some(x.clone()),
            ..Default::default()
        };
        assert_eq!(super::obs_sock(Some(&named)), Some(x));
        assert_eq!(super::obs_sock(None), obs::path().ok());
        let own = super::obs_sock(Some(&Hook::default()));
        #[cfg(target_os = "macos")]
        {
            let own = own.unwrap();
            let n = format!("io.github.anlumo.x5desk.test.hook.{}", std::process::id());
            assert_eq!(own, PathBuf::from(n));
            assert_ne!(Some(own), obs::path().ok());
            assert_eq!(
                obs::path().unwrap(),
                PathBuf::from("io.github.anlumo.x5desk.obs")
            );
        }
        #[cfg(windows)]
        {
            let n = format!(r"\\.\pipe\x5desk-test-hook-{}", std::process::id());
            assert_eq!(own, Some(n.into()));
            assert_ne!(own, obs::path().ok());
        }
        #[cfg(target_os = "linux")]
        assert_eq!(own, obs::path().ok());
    }

    /// macOS: the OBS source and Syphon on the view at once, as the plugin and an in-process Syphon client take them:
    /// the source draws the view once per tick for both (one scratch); every Syphon frame is one of the plugin's (but
    /// those the plugin skipped or missed; the plugin's last few, still on their way as the run ends, received before
    /// they are compared); the tone's sound through the plugin, 48000 × 2, of the view only;
    /// both watched. With Transparent, alpha 0 at the top left on both.
    #[cfg(target_os = "macos")]
    #[test]
    fn both() {
        framework();
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let sfx = Sfx::new("both");
        let (_, sock) = obs_addr("both");
        let hook = Hook {
            obs: true,
            sy: true,
            sock: Some(sock.clone()),
            syname: Some(sfx.0.clone()),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        let s = last(&l);
        assert_eq!((&s.err[1], &s.err[3]), (&None, &None));
        let p = toned(&g);
        let desc = s.sy.unwrap()[1].desc.clone().unwrap();
        let sc = syphon::Client::new(&g, &desc).unwrap();
        let mut c = obs::Client::connect(&sock, 2, &[]).unwrap();
        let w = OBS[1].2;
        // the plugin's frames (pattern index, alpha at the top left), the audio, Syphon's frames (the same)
        let (mut pf, mut pcm, mut sf, mut read) = (vec![], (0usize, 0u32, 0u32, 0usize), vec![], 0);
        let at = |px: [u8; 4], drawn: u32| {
            (0..drawn).find(|&j| err(px[..3].try_into().unwrap(), col(j)) <= 2)
        };
        type Seen = Vec<(Option<u32>, u8)>;
        // `sy`: Syphon's new frame read too
        let mut take =
            |pf: &mut Seen, sf: &mut Seen, pcm: &mut (usize, u32, u32, usize), sy: bool| {
                let drawn = p.lock().unwrap().n;
                while let Ok(m) = c.recv(Some(Duration::ZERO)) {
                    match m {
                        obs::Msg::Frame { src, f, planes, .. } => {
                            assert_eq!(src, 2);
                            let px = surf_px(&planes, &[(0, 0)])[0];
                            pf.push((at(px, drawn + 1), px[3]));
                            c.done(src, f.buf).unwrap();
                        }
                        obs::Msg::Audio {
                            src,
                            rate,
                            ch,
                            pcm: x,
                            ..
                        } => *pcm = (pcm.0 + x.len(), rate, ch, pcm.3 + (src != 2) as usize),
                        _ => {}
                    }
                }
                let n = sc.frames();
                if sy && n > read {
                    read = n;
                    let px = rgba(&syphon::read(&g, &sc.image().unwrap()).unwrap().0, w, 0, 0);
                    sf.push((at(px, drawn + 1), px[3]));
                }
            };
        // past the first tick, which has no target yet
        run(&mut l, &p, 0.5, |_| take(&mut pf, &mut sf, &mut pcm, true));
        let (n0, m0) = (p.lock().unwrap().n, last(&l).made.0);
        run(&mut l, &p, 2.5, |_| take(&mut pf, &mut sf, &mut pcm, true));
        let (n1, s) = (p.lock().unwrap().n, last(&l));
        // the plugin's frames still on their way (three or so): Syphon's last read may be one of them
        run(&mut l, &p, 0.3, |_| take(&mut pf, &mut sf, &mut pcm, false));
        let (o, y) = (&s.obs.as_ref().unwrap()[1], &s.sy.as_ref().unwrap()[1]);
        println!(
            "both: {} draws in {} ticks; plugin {} frames (sent {}, skipped {}, missed {}), Syphon {} read of {} \
             (sent {}); audio {} samples at {} Hz × {}",
            n1 - n0,
            s.made.0 - m0,
            pf.len(),
            o.sent,
            o.skip,
            o.held,
            sf.len(),
            sc.frames(),
            y.sent,
            pcm.0,
            pcm.1,
            pcm.2
        );
        // one draw a tick for both outputs (the view only: the 360 is watched by none)
        assert!(
            ((n1 - n0) as u64).abs_diff(s.made.0 - m0) <= 1,
            "{} draws, {} ticks",
            n1 - n0,
            s.made.0 - m0
        );
        assert!(o.on && y.on && !s.obs.as_ref().unwrap()[0].on && !s.sy.as_ref().unwrap()[0].on);
        assert!(
            pf.len() >= 40 && pf.iter().all(|f| f.0.is_some() && f.1 == 255),
            "{pf:?}"
        );
        assert!(
            sf.len() >= 5 && sf.iter().all(|f| f.0.is_some() && f.1 == 255),
            "{sf:?}"
        );
        let plug: std::collections::HashSet<u32> = pf.iter().filter_map(|f| f.0).collect();
        let other = sf.iter().filter(|f| !plug.contains(&f.0.unwrap())).count();
        assert!(
            other as u64 <= o.skip + o.held,
            "{other} Syphon frames the plugin never got"
        );
        assert_eq!((pcm.1, pcm.2, pcm.3), (48000, 2, 0));
        assert!(pcm.0 > 48000 * 2 * 3 / 2, "{} samples", pcm.0);
        // Transparent, someone followed: alpha 0 at the top left on both (once the person network loaded)
        p.lock().unwrap().subj = Some(Some([800.0, 200.0, 1100.0, 1000.0]));
        l.sh.lock().unwrap().set.bg = Bg::Clear;
        l.th.as_ref().unwrap().thread().unpark();
        let t = Instant::now();
        let (mut po, mut so) = (false, false);
        while !(po && so) {
            pf.clear();
            sf.clear();
            take(&mut pf, &mut sf, &mut pcm, true);
            po |= pf.iter().any(|f| f.1 == 0 && f.0.is_some());
            so |= po && sf.iter().any(|f| f.1 == 0 && f.0.is_some());
            assert!(
                t.elapsed() < Duration::from_secs(300),
                "transparent: plugin {po}, Syphon {so}"
            );
            thread::sleep(Duration::from_millis(5));
        }
        println!("both transparent after {:.1} s", t.elapsed().as_secs_f64());
        drop((c, sc, l));
    }

    /// macOS: the Syphon names' lock in `x5desk` of the user's own temp dir (both theirs alone, 0700), not in
    /// `/tmp/x5desk-<uid>`, which any other user can make first; a second lock on a name refused; a suffixed one's
    /// file (the test hook's) removed with the lock.
    #[cfg(target_os = "macos")]
    #[test]
    fn sylock_dir() {
        use std::os::unix::fs::MetadataExt;
        let d = sydir().unwrap();
        let me = unsafe { libc::geteuid() };
        assert!(
            !d.canonicalize().unwrap().starts_with("/private/tmp"),
            "{}",
            d.display()
        );
        for p in [&d, d.parent().unwrap()] {
            let m = p.symlink_metadata().unwrap();
            assert!(
                m.is_dir() && m.uid() == me && m.mode() & 0o077 == 0,
                "{}: {:o}",
                p.display(),
                m.mode()
            );
        }
        let sfx = Sfx::new("sylock");
        let a = sylock(Some(&sfx.0)).unwrap();
        assert!(sfx.lock().is_file());
        let e = "another X5Desk publishes the Syphon sources";
        assert_eq!(sylock(Some(&sfx.0)).err().as_deref(), Some(e));
        drop(a);
        assert!(!sfx.lock().exists());
    }

    /// The menus' Go Live and Stop Streaming (`Live::go_live`, `Live::stop`, `Live::can_go`): Go Live may be pressed
    /// exactly while the Stream place's Go live button is enabled (not live, an output ready; none ready with every
    /// output off); each hands live over to the output thread at once, with no pass of the Stream place (the menus
    /// run while another place shows); the button runs the same (live after its click).
    #[test]
    fn menus_go() {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let rs = crate::capture::tests::render(&g);
        let mut cap = Capture::new(&g, &cx, &ctx, Default::default(), None);
        let mut t = 0.0;
        // the Go live button's state as drawn: none while live (Stop shows), else whether it is enabled; its middle
        let mut button = |l: &mut Live, ev| {
            let u = screen(&ctx, &rs, &mut cap, l, &mut t, ev);
            let n = u.nodes.iter().find(|(_, n)| n.label() == Some("Go live"));
            n.map(|(_, n)| {
                let b = n.bounds().unwrap();
                let m = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
                (!n.is_disabled(), m)
            })
        };
        let handed = |l: &Live| l.sh.lock().unwrap().live;
        // every output off: nothing ready
        let hook = Hook {
            wait: true,
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        assert_eq!(
            (l.can_go(), button(&mut l, vec![]).map(|b| b.0)),
            (false, Some(false))
        );
        // RTMP on, waiting for Go live (its stream waits for a source too: none here, nothing is sent)
        let hook = Hook {
            rtmp: Some("rtmp://127.0.0.1:9/live/k".into()),
            wait: true,
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        let (on, at) = button(&mut l, vec![]).unwrap();
        assert!(l.can_go() && on && !l.is_live() && !handed(&l));
        l.go_live();
        assert!(
            l.is_live() && handed(&l) && !l.can_go(),
            "handed over at once"
        );
        assert_eq!(button(&mut l, vec![]), None, "Stop shows");
        l.stop();
        assert!(
            !l.is_live() && !handed(&l) && l.can_go(),
            "handed over at once"
        );
        // the button: the same Go live
        button(&mut l, vec![egui::Event::PointerMoved(at)]);
        let b = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        button(&mut l, vec![b(true)]);
        button(&mut l, vec![b(false)]);
        assert!(l.is_live() && handed(&l) && !l.can_go(), "the button");
    }

    /// Go live starts the outputs switched on, and nothing while not live.
    #[test]
    fn go_live() {
        let s = Set {
            rtmp: true,
            obs: false,
            cam: true,
            ..Set::default()
        };
        assert_eq!(outs(&s, true), [true, false, true, false]);
        assert_eq!(outs(&s, false), [false; 4]);
        assert_eq!(outs(&Set::default(), true), [false, OBS_HERE, false, false]);
        let sy = Set { sy: true, ..s };
        assert_eq!(outs(&sy, true)[3], cfg!(target_os = "macos"));
        assert!(!outs(&sy, false)[3]);
    }

    /// The outputs agents' player tools read as running ([`running`]): Go live from the pass that pressed it, before
    /// the thread started any; one the thread still ran at Stop (stopping); never the Syphon servers kept across Stop,
    /// nor an output that failed or needs something first. The window's use of the camera on the preview ([`now`])
    /// stays the thread's published state (stage 5's): nothing at Go live before the thread runs an output, and the
    /// Syphon servers kept across Stop count.
    #[test]
    fn running_now() {
        let set = Set {
            url: "rtmp://a.example/live/k".into(),
            rtmp: true,
            obs: true,
            sy: true,
            ..Set::default()
        };
        let k: Kind = (true, None, None);
        let mac = cfg!(target_os = "macos");
        // Go live just pressed: the thread has published nothing yet
        let mut s = Sh {
            set,
            live: true,
            pick: Pick::Preview,
            ..Default::default()
        };
        assert_eq!(running(&s, k), [true, true, false, mac]);
        assert_eq!(now(&s), (false, false), "nothing published yet");
        // RTMP failed, OBS's socket missing: neither runs
        s.st.err[0] = Some("refused".into());
        assert_eq!(running(&s, (false, None, None)), [false, false, false, mac]);
        // Stop: OBS still served at the thread's last pass, Syphon's servers kept (cleared)
        s.st = Stat {
            obs: Some(Default::default()),
            ..Default::default()
        };
        #[cfg(target_os = "macos")]
        {
            s.st.sy = Some(Default::default());
        }
        s.live = false;
        assert_eq!(running(&s, k), [false, true, false, false]);
        assert_eq!(now(&s), (false, true), "OBS stopping on the preview");
        s.st.obs = None;
        assert_eq!(running(&s, k), [false; 4]);
        assert_eq!(
            now(&s),
            (false, mac),
            "the kept Syphon servers use the camera"
        );
        // live again: the kept servers run
        s.live = true;
        assert_eq!(running(&s, k), [true, true, false, mac]);
        assert_eq!(now(&s), (false, mac));
    }

    /// What other threads read of the outputs by the source picked ([`streams`], [`now`]): RTMP from Go live, before
    /// the thread published its encoder (none encodes yet), streams the Viewer only while the player is picked; an
    /// output the thread runs (OBS here) uses the camera (`camera_release` leaves it connected) only while the preview
    /// is; Webcam Mode's is neither.
    #[test]
    fn picked() {
        let set = Set {
            url: "rtmp://a.example/live/k".into(),
            rtmp: true,
            obs: false,
            cam: false,
            sy: false,
            ..Set::default()
        };
        let mut s = Sh {
            set,
            live: true,
            ..Default::default()
        };
        let k: Kind = (true, None, None);
        for (p, st) in [
            (Pick::Player, Some("RTMP")),
            (Pick::Preview, None),
            (Pick::Webcam, None),
        ] {
            s.pick = p;
            assert_eq!(streams(&s, k).as_deref(), st, "{p:?}");
            assert_eq!(now(&s), (false, false), "{p:?}: nothing published yet");
        }
        s.st.obs = Some(Default::default());
        for (p, cam) in [
            (Pick::Player, false),
            (Pick::Preview, true),
            (Pick::Webcam, false),
        ] {
            s.pick = p;
            assert_eq!(now(&s), (false, cam), "{p:?}");
        }
        // stopped: nothing
        (s.live, s.st.obs) = (false, None);
        for p in [Pick::Player, Pick::Preview, Pick::Webcam] {
            s.pick = p;
            assert_eq!((streams(&s, k), now(&s)), (None, (false, false)));
        }
    }

    /// The outputs' states and the header's line: switched off, ready, RTMP without a URL, starting, live, reconnecting
    /// with its try, failed; the ready ones counted while not live, the running ones named while live.
    #[test]
    fn header() {
        let set = Set {
            url: "rtmp://a.example/live/k".into(),
            rtmp: true,
            obs: true,
            cam: false,
            ..Set::default()
        };
        let st = Stat::default();
        let o = states(&set, false, &st, true, None, None, true);
        assert_eq!(o, [On::Ready, On::Ready, On::Off, On::Off]);
        assert_eq!(line(None, 2, &[]), "Not live · 2 outputs ready");
        assert_eq!(line(None, 1, &[]), "Not live · 1 output ready");
        assert_eq!(line(None, 0, &[]), "Not live · no output ready");
        // no URL: not ready; no socket path: OBS neither
        let bare = Set {
            url: " ".into(),
            ..set.clone()
        };
        let o = states(&bare, false, &st, false, None, None, true);
        assert!(matches!(o[0], On::Needs(_)) && matches!(o[1], On::Needs(_)));
        // live: RTMP waits for the source's first picture, OBS starts, the camera is off
        let o = states(&set, true, &st, true, None, None, true);
        assert!(matches!(o[0], On::Starting(_)) && matches!(o[1], On::Starting(_)));
        let rs = |state, reconnects| Rs {
            st: rtmp::Stats {
                state,
                reconnects,
                ..Default::default()
            },
            kbps: 5980.4,
            f: 0,
            skip: 2,
            rep: 0,
            // ahead, not behind: the clock counts from boot, which can be less than 754 s ago, and the uptime is t0's
            // distance from now (`abs_diff`), floored; the half second is the time until `states` reads it
            t0: mono() + 754_500_000_000,
            rate: 48000,
            err: None,
        };
        let mut st = Stat {
            rtmp: Some(rs(State::Live, 0)),
            obs: Some([
                Os {
                    on: true,
                    ..Default::default()
                },
                Os::default(),
            ]),
            ..Default::default()
        };
        let o = states(&set, true, &st, true, None, None, true);
        assert_eq!(
            o[0],
            On::Live("12:34 · 5980 kbit/s · 2 frames dropped".into())
        );
        assert_eq!(o[1], On::Live(WATCH[1].into()));
        let run: Vec<&str> = (NAMES.iter().zip(&o))
            .filter(|(_, o)| o.runs())
            .map(|(n, _)| *n)
            .collect();
        assert_eq!(
            line(Some(3723), 0, &run),
            format!("Live for 1:02:03 · RTMP, {OBS_NAME}")
        );
        assert_eq!(line(Some(5), 0, &[]), "Live for 0:05 · no output running");
        for (state, n) in [(State::Retrying, 3), (State::Connecting, 3)] {
            st.rtmp = Some(rs(state, n));
            assert_eq!(
                states(&set, true, &st, true, None, None, true)[0],
                On::Retry(3)
            );
        }
        st.rtmp = Some(rs(State::Connecting, 0));
        assert_eq!(
            states(&set, true, &st, true, None, None, true)[0],
            On::Starting("Connecting…".into())
        );
        // a start that failed, an OBS socket in use
        st.rtmp = None;
        st.err = [
            Some("no RTMP URL".into()),
            Some("OBS socket: in use".into()),
            None,
            None,
        ];
        let o = states(&set, true, &st, true, None, None, true);
        assert_eq!(o[0], On::Failed("no RTMP URL".into()));
        assert_eq!(o[1], On::Failed("OBS socket: in use".into()));
        assert!(!o[0].runs() && !o[1].runs());
    }

    /// Where OBS doesn't run (not Linux, macOS nor Windows; on macOS without Syphon.framework) and the PipeWire camera
    /// doesn't (not Linux): their cards say why, switched on or off, live or not, and neither counts as ready nor runs;
    /// RTMP goes on as before. OBS is on by default where it runs (a file saved before keeps it off: `obs=0`).
    #[test]
    fn elsewhere() {
        let set = Set {
            url: "rtmp://a.example/live/k".into(),
            rtmp: true,
            obs: true,
            cam: true,
            ..Set::default()
        };
        let off = Set {
            obs: false,
            cam: false,
            ..set.clone()
        };
        let why = OBS_ONLY;
        let syno = "Syphon.framework missing: packaging/macos/syphon.sh builds it";
        for (s, live) in [(&set, false), (&set, true), (&off, false)] {
            let o = states(
                s,
                live,
                &Stat::default(),
                false,
                Some(why),
                Some(syno),
                false,
            );
            assert_eq!(
                o[1..],
                [On::Needs(why), On::Needs(ONLY), On::Needs(syno)],
                "{live}"
            );
            assert!(!o[1].runs() && !o[2].runs() && !o[3].runs());
            assert_eq!(o[0] == On::Ready, !live);
        }
        // macOS: OBS never needs anything (our plugin, a service name always there); Syphon without its framework
        // does, on or off; with it, off by default and Ready once on
        let mac = states(&set, false, &Stat::default(), true, None, Some(syno), false);
        assert_eq!(mac[1..], [On::Ready, On::Needs(ONLY), On::Needs(syno)]);
        let sy = Set {
            sy: true,
            ..set.clone()
        };
        let o = states(&sy, false, &Stat::default(), true, None, None, false);
        let want = if cfg!(target_os = "macos") {
            On::Ready
        } else {
            On::Off
        };
        assert_eq!((&o[1], &o[3]), (&On::Ready, &want));
        assert_eq!(
            states(&set, false, &Stat::default(), true, None, None, false)[3],
            On::Off
        );
        assert_eq!(
            (!OBS_HERE).then_some(OBS_ONLY),
            (!cfg!(any(target_os = "linux", target_os = "macos", windows))).then_some(why)
        );
        assert_eq!(Set::default().obs, OBS_HERE);
        assert_eq!(Set::parse("url=x\n").obs, OBS_HERE);
        assert!(!Set::parse("url=x\nobs=0\n").obs);
        assert_eq!(
            OBS_HERE,
            cfg!(any(target_os = "linux", target_os = "macos", windows))
        );
    }

    /// The background's line in each state: off (none), the OBS source off, not live, starting, nobody
    /// followed, OBS showing the 360° picture alone or nothing, the network loading, applied (transparent, blurred;
    /// the 360° picture shown beside the view changes nothing), the worker failed.
    #[test]
    fn background() {
        let set = Set {
            bg: Bg::Clear,
            obs: true,
            ..Set::default()
        };
        let os = |a, b| {
            Some([a, b].map(|on| Os {
                on,
                ..Default::default()
            }))
        };
        let st = |subj, obs, bg| Stat {
            subj,
            obs,
            bg,
            ..Default::default()
        };
        // up to its first colon or full stop
        let cut = |l: &str| l.split([':', '.']).next().unwrap().to_owned();
        let l = |s: &Set, live, x: &Stat| bg_line(s, live, x, None).map(|(ok, l)| (ok, cut(&l)));
        let no = |w: &str| Some((false, cut(w)));
        let off = Set {
            bg: Bg::Off,
            ..set.clone()
        };
        let on = st(true, os(false, true), None);
        assert_eq!(l(&off, true, &on), None);
        let nobs = Set {
            obs: false,
            ..set.clone()
        };
        assert_eq!(l(&nobs, true, &on), no(BGW[0]));
        assert_eq!(
            l(&set, false, &on),
            no("Applies once live, to the view source, while the view follows someone")
        );
        assert_eq!(l(&set, true, &st(true, None, None)), no(BGW[1]));
        assert_eq!(
            l(&set, true, &st(false, os(false, true), None)),
            no("Nobody followed")
        );
        assert_eq!(l(&set, true, &st(true, os(true, false), None)), no(BGW[2]));
        assert_eq!(l(&set, true, &st(true, os(false, false), None)), no(BGW[3]));
        let b = |masks, err: Option<&str>| {
            Some(Bgs {
                masks,
                err: err.map(Into::into),
                ..Default::default()
            })
        };
        let starting = Some((true, "Starting".to_owned()));
        assert_eq!(l(&set, true, &st(true, os(false, true), None)), starting);
        assert_eq!(
            l(&set, true, &st(true, os(false, true), b(0, None))),
            starting
        );
        let live = Some((true, "Live".to_owned()));
        assert_eq!(l(&set, true, &st(true, os(true, true), b(3, None))), live);
        let x = bg_line(&set, true, &st(true, os(false, true), b(3, None)), None)
            .unwrap()
            .1;
        assert!(x.ends_with("transparent around them"), "{x}");
        let blur = Set {
            bg: Bg::Blur,
            ..set.clone()
        };
        let x = bg_line(&blur, true, &st(true, os(false, true), b(3, None)), None)
            .unwrap()
            .1;
        assert!(x.ends_with("the rest blurred"), "{x}");
        let x = bg_line(
            &set,
            true,
            &st(true, os(false, true), b(3, Some("x"))),
            None,
        );
        assert_eq!(x, Some((false, "Background failed: x".into())));
        // OBS can't run here or failed to start: no line, the card's state says why
        let why = Some(OBS_ONLY);
        assert_eq!(bg_line(&set, false, &on, why), None);
        assert_eq!(bg_line(&set, true, &st(true, None, None), why), None);
        assert_eq!(bg_line(&nobs, true, &on, why), None);
        assert_eq!(bg_line(&nobs, false, &on, why), None);
        let failed = Stat {
            err: [
                None,
                Some("OBS: another X5Desk serves OBS".into()),
                None,
                None,
            ],
            ..st(true, None, None)
        };
        assert_eq!(bg_line(&set, true, &failed, None), None);
        assert!(bg_line(&set, false, &failed, None).is_some_and(|l| !l.0));
        // macOS: Syphon's view counts as the OBS source's does, either on, either watching the view
        #[cfg(target_os = "macos")]
        {
            let sy = Set {
                obs: false,
                sy: true,
                ..set.clone()
            };
            let ss = |a, b| {
                Some([a, b].map(|on| Ss {
                    on,
                    ..Default::default()
                }))
            };
            let with = |obs, sy| Stat {
                sy,
                ..st(true, obs, b(3, None))
            };
            assert_eq!(l(&sy, true, &with(None, ss(false, true))), live);
            assert_eq!(l(&sy, true, &with(None, None)), no(BGW[1]));
            assert_eq!(l(&sy, true, &with(None, ss(true, false))), no(BGW[2]));
            assert_eq!(l(&set, true, &with(os(true, false), ss(false, true))), live);
            assert_eq!(
                l(&set, true, &with(os(false, false), ss(false, false))),
                no(BGW[3])
            );
            let off = Set {
                sy: false,
                ..sy.clone()
            };
            assert_eq!(l(&off, true, &with(None, None)), no(BGW[0]));
            let sfail = Stat {
                err: [
                    None,
                    None,
                    None,
                    Some("another X5Desk publishes the Syphon sources".into()),
                ],
                ..st(true, None, None)
            };
            assert_eq!(bg_line(&sy, true, &sfail, None), None);
        }
        assert_eq!(
            (Bg::parse("blur"), Bg::parse("green")),
            (Some(Bg::Blur), None)
        );
    }

    /// The preview's chip, whose picture it shows: RTMP's while RTMP is on (the OBS background applying or not); else
    /// the view as sent, as OBS's view source gets it once the background applies (the view follows someone, a mask
    /// there); not yet while the network loads, nobody followed, the background off.
    #[test]
    fn chip() {
        let bg = Set {
            bg: Bg::Clear,
            ..Set::default()
        };
        let st = |subj, masks: Option<u64>| Stat {
            subj,
            bg: masks.map(|masks| Bgs {
                masks,
                ..Default::default()
            }),
            ..Default::default()
        };
        let on = st(true, Some(3));
        assert_eq!(lead(&bg, true, &on), "Live · as sent to OBS");
        let blur = Set {
            bg: Bg::Blur,
            ..bg.clone()
        };
        assert_eq!(lead(&blur, true, &on), "Live · as sent to OBS");
        let rtmp = Set {
            rtmp: true,
            ..bg.clone()
        };
        assert_eq!(lead(&rtmp, true, &on), "Live · as sent to RTMP");
        assert_eq!(
            lead(&rtmp, false, &st(false, None)),
            "Preview · as sent to RTMP"
        );
        for x in [st(true, Some(0)), st(true, None), st(false, Some(3))] {
            assert_eq!(lead(&bg, true, &x), "Live · as sent");
        }
        let off = Set {
            bg: Bg::Off,
            ..bg.clone()
        };
        assert_eq!(lead(&off, true, &on), "Live · as sent");
        assert_eq!(lead(&bg, false, &st(false, None)), "Preview · as sent");
    }

    /// The source cards: usable or not, and what each says (where to start it when it can't be used); the audio line
    /// for each source.
    #[test]
    fn sources() {
        let none = Have::default();
        for p in [Pick::Player, Pick::Preview, Pick::Webcam] {
            assert!(!usable(p, &none).0);
        }
        assert_eq!(
            usable(Pick::Player, &none).1,
            "Nothing open: open a video in the Library"
        );
        assert_eq!(
            usable(Pick::Preview, &none).1,
            "No camera: connect the X5 in the Camera place"
        );
        let cam = Have {
            cam: true,
            uvc: true,
            ..Have::default()
        };
        assert_eq!(
            usable(Pick::Preview, &cam),
            (false, "Off: start it in the Camera place".into())
        );
        assert_eq!(
            usable(Pick::Webcam, &cam).1,
            "Off: start it in the Camera place"
        );
        // where Webcam Mode doesn't run: why, and no microphone to point to
        let elsewhere = Have {
            preview: Some(None),
            ..Have::default()
        };
        assert_eq!(
            usable(Pick::Webcam, &elsewhere),
            (false, crate::webcam::ONLY.into())
        );
        assert_eq!(
            audio(Pick::Preview, &elsewhere, true, None, false, None, None),
            "Audio: silent for this source."
        );
        let h = Have {
            file: Some("v627.insv".into()),
            cam: true,
            preview: Some(Some([2656, 1328, 30])),
            webcam: Some(None),
            uvc: true,
        };
        assert_eq!(
            usable(Pick::Player, &h),
            (true, "v627.insv, as the Viewer frames it".into())
        );
        assert_eq!(
            usable(Pick::Preview, &h),
            (true, "2656 × 1328 · 30 fps from the X5".into())
        );
        assert!(usable(Pick::Webcam, &h).0);
        let a = |p, rate, mic, stream| audio(p, &h, true, rate, false, mic, stream);
        assert_eq!(
            a(Pick::Player, Some(48000), None, None),
            "Audio: the video's sound, 48000 Hz."
        );
        assert_eq!(
            a(Pick::Player, None, None, None),
            "Audio: silent, the video has no sound."
        );
        assert!(a(Pick::Preview, None, None, None).contains("comes with Webcam Mode"));
        assert_eq!(
            a(
                Pick::Webcam,
                None,
                Some("No sound from the X5's microphone (gone)"),
                None
            ),
            "Audio: silent. No sound from the X5's microphone (gone)."
        );
        assert_eq!(
            a(Pick::Webcam, Some(48000), None, Some(44100)),
            "Audio: the X5's microphone, 48000 Hz. The stream's is 44100 Hz: silence there until it restarts."
        );
        assert_eq!(
            audio(Pick::Player, &none, false, None, false, None, None),
            "Audio: none until the source runs."
        );
    }

    /// The audio line for a video whose sound the decoder refuses (a layout in a PCE) says so, not "the video's sound"
    /// (its rate is not set: the outputs send none of it). The screen's line from the outputs' state (`audio_line`):
    /// the refusal, the stream's rate where it differs, nothing of either until the source runs.
    #[test]
    fn refused_line() {
        let h = Have {
            file: Some("v606.insv".into()),
            ..Have::default()
        };
        assert_eq!(
            audio(Pick::Player, &h, true, None, true, None, None),
            "Audio: no sound (format not supported)."
        );
        assert_eq!(
            audio(Pick::Player, &h, true, None, false, None, None),
            "Audio: silent, the video has no sound."
        );
        assert_eq!(
            audio(Pick::Player, &h, false, None, true, None, None),
            "Audio: none until the source runs."
        );
        let rs = |rate| Rs {
            st: Default::default(),
            kbps: 0.0,
            f: 0,
            skip: 0,
            rep: 0,
            t0: 0,
            rate,
            err: None,
        };
        let (no, at) = (
            Stat {
                refused: true,
                rtmp: Some(rs(48000)),
                ..Stat::default()
            },
            Stat {
                rate: Some(44100),
                rtmp: Some(rs(48000)),
                ..Stat::default()
            },
        );
        let l = |ok, st| audio_line(Pick::Player, &h, ok, st, None);
        assert_eq!(l(true, &no), "Audio: no sound (format not supported).");
        assert_eq!(
            l(true, &at),
            "Audio: the video's sound, 44100 Hz. The stream's is 48000 Hz: silence there until it restarts."
        );
        for st in [&no, &at] {
            assert_eq!(l(false, st), "Audio: none until the source runs.");
        }
    }

    /// `Tx::pcm`'s timeline at 48 kHz: a packet that overlaps what the stream has is cut by whole stereo frames (an
    /// odd count too: the left stays left), bit for bit; one after a gap follows that many frames of silence; within
    /// the tolerance neither; one heard whole before the stream's next sample is none of it.
    #[test]
    fn lay_on_two() {
        let x: Vec<f32> = (0..1024).flat_map(|k| [k as f32, -(k as f32)]).collect();
        let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        // 3 frames: 62.5 µs; 5: 104.167 µs
        let t = 1_000_000_000;
        let (gap, y) = lay(t + 62_500, t, 48000, 0, &x);
        assert_eq!((gap, bits(y)), (0, bits(&x[6..])), "3 frames cut");
        assert_eq!(y[..2], [3.0, -3.0]);
        let (gap, y) = lay(t + 104_167, t, 48000, 0, &x);
        assert_eq!((gap, y.len()), (0, 2 * 1019), "5 frames cut");
        let (gap, y) = lay(t, t + 104_167, 48000, 0, &x);
        assert_eq!((gap, bits(y)), (5, bits(&x)), "5 frames of silence");
        for (at, ns) in [(t + 62_500, t), (t, t + 62_500)] {
            let (gap, y) = lay(at, ns, 48000, JUMP, &x);
            assert_eq!((gap, bits(y)), (0, bits(&x)), "within JUMP");
        }
        assert_eq!(lay(t + t, t, 48000, 0, &x), (0, &[][..]), "heard whole");
    }

    /// OBS is told two channels for every source the decoder takes (`Outs::audio` sends `Aac::stereo`), a mono one's
    /// and 360° audio's too; one it refuses as its ASC says (none of its audio is sent: here a reserved configuration,
    /// 9, and none, 0, for a layout in a PCE); nothing without audio.
    #[test]
    fn format_on_two() {
        let asc = |ch| aacenc::Enc::new(48000, ch, 64000).unwrap().asc().to_vec();
        let f = |a: Option<&[u8]>| {
            let f = format(0, 1920, 1080, 30, a);
            (f.rate, f.ch)
        };
        assert_eq!(f(Some(&asc(1))), (48000, 2), "mono");
        assert_eq!(f(Some(&asc(2))), (48000, 2), "stereo");
        assert_eq!(f(Some(&[0x11, 0xa0])), (48000, 2), "four channels");
        assert_eq!(f(Some(&[0x11, 0xc8])), (48000, 9), "reserved");
        assert_eq!(f(Some(&[0x11, 0x80])), (48000, 0), "a PCE");
        assert_eq!(f(None), (0, 0));
    }

    /// OBS hears a source on two channels: a mono file's sound on both sides with two channels announced (dual mono),
    /// a stereo one's as it is, 360° audio's omni channel (the first of its four, at the X5's gain) on both sides,
    /// every packet bit-exact with the decoder's planes (from the file's start, in order), also the first after the
    /// source's clock jumps 0.7 s on (a seek: `Tap::take` skips the packets between, and the outputs' decoder restarts
    /// on the one before the next, [`hear`]; a stall of the output thread over 0.5 s skips too), and the screen's audio
    /// line has its rate; a file whose sound the decoder refuses (a layout in a PCE) is announced as its ASC says and
    /// sends none, and the screen's line says the format is not supported. The pattern's sound: the workspace
    /// encoder's.
    #[test]
    fn obs_on_two() {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let d = std::env::var_os("X5_FIXTURES").map_or_else(std::env::temp_dir, PathBuf::from);
        for f in [
            &[300.0][..],
            &[500.0, 700.0],
            &[500.0, 700.0, 900.0, 1100.0],
            &[],
        ] {
            let c = f.len();
            let p = d.join(format!("x5desk-obs-{c}-{}.m4a", std::process::id()));
            let asc = media::synth::m4a(&p, f);
            let (_dir, sock) = obs_addr(&format!("two{c}"));
            let hook = Hook {
                obs: true,
                sock: Some(sock.clone()),
                ..Default::default()
            };
            let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
            let src = Arc::new(Mutex::new(Pat {
                g: g.clone(),
                n: 0,
                tap: Tap::open(&p),
                t0: None,
                back: 0,
                subj: None,
            }));
            let cl = obs::Client::connect(&sock, 0, &[]).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            // the client until `stop`: the view's format, its audio (rate, channels, the samples)
            let th = thread::spawn({
                let stop = stop.clone();
                move || {
                    use std::io::ErrorKind::{Interrupted, TimedOut};
                    let (mut c, mut fmt, mut pcm, mut sel) = (cl, None, (0, 0, vec![]), false);
                    let mut msgs: Vec<Vec<f32>> = vec![];
                    while !stop.load(Relaxed) {
                        let m = match c.recv(Some(Duration::from_millis(5))) {
                            Ok(m) => m,
                            Err(e) if matches!(e.kind(), TimedOut | Interrupted) => continue,
                            Err(e) => panic!("recv: {e}"),
                        };
                        match m {
                            obs::Msg::Hello(_) if !sel => {
                                c.select(2).unwrap();
                                sel = true;
                            }
                            obs::Msg::Format(2, f) => fmt = Some((f.rate, f.ch)),
                            obs::Msg::Frame { src, f, .. } => c.done(src, f.buf).unwrap(),
                            obs::Msg::Audio {
                                src: 2,
                                rate,
                                ch,
                                pcm: x,
                                ..
                            } => {
                                (pcm.0, pcm.1) = (rate, ch);
                                pcm.2.extend_from_slice(x);
                                msgs.push(x.to_vec());
                            }
                            _ => {}
                        }
                    }
                    (fmt, pcm, msgs)
                }
            });
            // 0.3 s into its sound, the source's clock jumps 0.7 s on
            let mut jumped = false;
            run(&mut l, &src, 1.5, |_| {
                if !jumped
                    && let Some((t, _)) = &mut src.lock().unwrap().t0
                    && t.elapsed() > Duration::from_millis(300)
                {
                    *t -= Duration::from_millis(700);
                    jumped = true;
                }
            });
            stop.store(true, Relaxed);
            let (fmt, (rate, ch, got), msgs) = th.join().unwrap();
            let st = l.sh.lock().unwrap().st.clone();
            drop(l);
            let mut want = vec![];
            if c > 0 {
                let (m, mut a, mut b) = (
                    Mp4::open(&p).unwrap(),
                    media::audio::Aac::new(&asc).unwrap(),
                    vec![],
                );
                for s in &m.tracks[0].samples {
                    m.read(s, &mut b).unwrap();
                    want.extend(a.decode(&b).unwrap().chunks_exact(c).flat_map(|f| match c {
                        4 => [media::foa::X5.w * f[0]; 2],
                        _ => [f[0], f[c - 1]],
                    }));
                }
            }
            std::fs::remove_file(&p).unwrap();
            let have = Have {
                file: Some("x".into()),
                ..Have::default()
            };
            let line = audio_line(Pick::Player, &have, true, &st, None);
            let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
            // each message is a packet (1024 frames): one of `want`'s, later than the last; past the first, a skip is a
            // jump's (`Tap::take`: over 0.5 s, 23 packets)
            let (mut k, mut exact, mut skips) = (0, 0, vec![]);
            for (i, x) in msgs.iter().enumerate() {
                assert_eq!(x.len(), 2048, "{c} channel(s): message {i}");
                let at =
                    (k..want.len() / 2048).find(|&j| bits(&want[2048 * j..][..2048]) == bits(x));
                let Some(j) = at else {
                    panic!("{c} channel(s): message {i} matches no packet from {k} on")
                };
                if j > k {
                    assert!(
                        i == 0 || j - k >= 20,
                        "{c} channel(s): message {i} skips {} packet(s)",
                        j - k
                    );
                    skips.push(j - k);
                }
                (k, exact) = (j + 1, exact + 1);
            }
            println!(
                "{c} channel(s): format {fmt:?}, {} samples at {rate} Hz × {ch} in {} messages, {exact} bit-exact, \
                 skips {skips:?}; {line}",
                got.len(),
                msgs.len()
            );
            match c {
                0 => {
                    assert_eq!(fmt, Some((48000, 0)));
                    assert!(got.is_empty() && st.rate.is_none() && st.refused);
                    assert_eq!(line, "Audio: no sound (format not supported).");
                }
                _ => {
                    assert_eq!(
                        (fmt, rate, ch),
                        (Some((48000, 2)), 48000, 2),
                        "{c} channel(s)"
                    );
                    assert!(got.len() <= want.len(), "{c} channel(s)");
                    assert!(
                        exact * 2048 >= 48000,
                        "{c} channel(s): {exact} packets bit-exact"
                    );
                    // the jump's (0.7 s: 33 packets), one at the start, two stalls at most
                    assert!(jumped, "{c} channel(s): no sound to jump in");
                    assert!(
                        skips.iter().any(|&n| n >= 25) && skips.len() <= 4,
                        "{c} channel(s): skips {skips:?}"
                    );
                    assert_eq!(got.chunks_exact(2).all(|x| x[0] == x[1]), c != 2);
                    assert!((st.rate, st.refused) == (Some(48000), false));
                    assert_eq!(line, "Audio: the video's sound, 48000 Hz.");
                }
            }
        }
    }

    /// The outputs' decoder restarts where another source's packets follow, so a source whose stream does not restart
    /// there has none decoded on the overlap of another's last: OBS hears a file (A), a second with the same ASC (B,
    /// whose tap restarts at its start), then A again, whose clock moved less than 0.5 s meanwhile, so its tap goes on
    /// without a restart (as a player paused meanwhile does, or the webcam); A's first packet back is a fresh
    /// decoder's, those after it follow on it, bit for bit. The sound: the workspace encoder's stereo at two pitches.
    #[test]
    fn obs_switch() {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let (pa, pb) = (out("switch-a.m4a"), out("switch-b.m4a"));
        let asc = media::synth::m4a(&pa, &[500.0, 700.0]);
        assert_eq!(media::synth::m4a(&pb, &[300.0, 900.0]), asc);
        let src = |p: &Path| {
            let tap = Tap::open(p);
            let (m, mut b) = (Mp4::open(p).unwrap(), vec![]);
            let pkts: Vec<_> = (m.tracks[0].samples.iter())
                .map(|s| m.read(s, &mut b).map(|_| b.clone()).unwrap())
                .collect();
            std::fs::remove_file(p).unwrap();
            let (g, n, t0, back, subj) = (g.clone(), 0, None, 0, None);
            (
                Arc::new(Mutex::new(Pat {
                    g,
                    n,
                    tap,
                    t0,
                    back,
                    subj,
                })),
                pkts,
            )
        };
        let ((a, ka), (b, kb)) = (src(&pa), src(&pb));
        let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        // a fresh decoder's packets
        let dec = |p: &[Vec<u8>]| {
            let mut d = Aac::new(&asc).unwrap();
            p.iter()
                .map(|x| bits(d.stereo(x).unwrap()))
                .collect::<Vec<_>>()
        };
        let (_dir, sock) = obs_addr("switch");
        let hook = Hook {
            obs: true,
            sock: Some(sock.clone()),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        let mut c = obs::Client::connect(&sock, 0, &[]).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        // the view's audio messages until `stop`
        let th = thread::spawn({
            let stop = stop.clone();
            move || {
                use std::io::ErrorKind::{Interrupted, TimedOut};
                let mut msgs = vec![];
                while !stop.load(Relaxed) {
                    match c.recv(Some(Duration::from_millis(5))) {
                        Ok(obs::Msg::Hello(_)) => c.select(2).unwrap(),
                        Ok(obs::Msg::Frame { src, f, .. }) => c.done(src, f.buf).unwrap(),
                        Ok(obs::Msg::Audio { src: 2, pcm, .. }) => msgs.push(bits(pcm)),
                        Ok(_) => {}
                        Err(e) if matches!(e.kind(), TimedOut | Interrupted) => {}
                        Err(e) => panic!("recv: {e}"),
                    }
                }
                msgs
            }
        });
        run(&mut l, &a, 0.8, |_| {});
        run(&mut l, &b, 0.2, |_| {});
        run(&mut l, &a, 0.4, |_| {});
        stop.store(true, Relaxed);
        let msgs = th.join().unwrap();
        drop(l);
        let (wa, wb) = (dec(&ka), dec(&kb));
        // A's in order (a stall over 0.5 s skips), then B's, then A's again from where it was
        let mut it = msgs.iter().peekable();
        let mut take = |w: &[Vec<u32>]| {
            let (mut k, mut n) = (0, 0);
            while let Some(x) = it.peek()
                && let Some(j) = (k..w.len()).find(|&j| &&w[j] == x)
            {
                (k, n) = (j + 1, n + 1);
                it.next();
            }
            (k, n)
        };
        let ((k, na), (_, nb)) = (take(&wa), take(&wb));
        let back: Vec<_> = it.collect();
        println!(
            "{} messages: A {na} (to packet {k}), B {nb}, A again {}",
            msgs.len(),
            back.len()
        );
        assert!(
            na >= 20 && nb >= 3 && back.len() >= 5,
            "A {na}, B {nb}, A again {}",
            back.len()
        );
        let fresh = dec(&ka[k..]);
        assert_ne!(fresh[0], wa[k], "the overlap changes nothing");
        // A's tap went on (a stall over 0.5 s at the switch would restart it: then rerun alone)
        assert!(
            !wa[k..].iter().any(|w| w == back[0]),
            "A's tap restarted at the switch back"
        );
        assert!(
            back.iter().zip(&fresh).all(|(x, w)| *x == w),
            "A's packets back, from packet {k}, are no fresh decoder's"
        );
    }

    /// The Webcam Mode card where its UVC capture doesn't run ([`crate::webcam::UVC`]: V4L2) is shown disabled, and a
    /// click on it leaves the Player picked; on Linux the click picks it.
    #[test]
    fn webcam_card() {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let rs = crate::capture::tests::render(&g);
        let mut l = Live::new(&g, &cx, &ctx, Some(Hook::default()));
        let mut cap = Capture::new(&g, &cx, &ctx, Default::default(), None);
        let mut t = 0.0;
        // a frame of the Stream place: the card's centre and whether it takes clicks
        let mut frame = |l: &mut Live, cap: &mut Capture, ev| {
            t += 1.0 / 60.0;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                time: Some(t),
                events: ev,
                ..Default::default()
            };
            let mut o = ctx.run_ui(raw, |ui| l.ui(ui, &rs, Srcs { player: None, cap }));
            o.textures_delta.clear();
            let u = o.platform_output.accesskit_update.expect("AccessKit is on");
            let (_, x) = (u.nodes.iter())
                .find(|(_, x)| x.role() == egui::Role::RadioButton && x.label() == Some(NAME[2]))
                .expect("no Webcam Mode card");
            let b = x.bounds().unwrap();
            let m = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
            (m, !x.is_disabled())
        };
        let (m, can) = frame(&mut l, &mut cap, vec![]);
        assert_eq!(can, crate::webcam::UVC);
        let b = |pressed| egui::Event::PointerButton {
            pos: m,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for ev in [egui::Event::PointerMoved(m), b(true), b(false)] {
            frame(&mut l, &mut cap, vec![ev]);
        }
        let want = if crate::webcam::UVC {
            Pick::Webcam
        } else {
            Pick::Player
        };
        assert_eq!(l.pick, want);
    }
}

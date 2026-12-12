//! Live screen (milestone 4): a live source's picture and audio out as RTMP, as sources of our OBS plugin and as the
//! PipeWire camera. The source is pluggable ([`Source`], picked with [`Pick`]): the player (its reframed view or the
//! 360 equirect), the camera's live preview (`feed`), its Webcam Mode (`webcam`).
//!
//! The outputs run on a thread of their own ([`Outs::step`]) on one frame clock at the output rate: at each tick the
//! source takes the picture due ([`Source::tick`]) and draws it into each output's target at that output's size
//! (`Rgba8Unorm`), timestamped with the tick's scheduled CLOCK_MONOTONIC time. The thread owns the outputs; it shares
//! with the UI only the settings and a copy of their state, and the source, which it locks just to draw (targets
//! made ready before, the rest after). So neither waits for the other's work: a window the compositor throttles
//! (hidden, minimised, display off) stalls no output, and an output waiting for the GPU or PipeWire stalls no UI.
//! The one exception is a surface configure the UI retries (`crate::GATE`): it waits for a pass, the next pass for it.
//! - RTMP: target → NV12 (`stitch::Yuv`) → copy into the encoder's input (acquire / release) → the encoder thread
//!   (H.264 CBR, 100 ms rate control buffer) → `live::rtmp`; a tick without a picture (a seek) repeats the last one;
//!   an IDR when a session goes live after lost video. Audio: the source's AAC decoded, laid on the same clock as it
//!   is heard (silence where none comes: paused, seeking, no audio track) and encoded again (`media::aacenc`).
//! - OBS: `live::obs::Server` with sources `360` and `view`, each rendered only while a client watches it, into a
//!   `live::dmabuf::Ring` in the modifiers its clients import; audio decoded to f32.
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
use live::{
    dmabuf::{Fmt, Ring},
    flv,
    obs::{self, Format, Frame, Server},
    pw,
    rtmp::{self, Rtmp, State},
};
use media::{
    aacenc,
    audio::Aac,
    mp4::{Codec, Mp4},
};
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
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
#[cfg(target_os = "linux")]
use std::os::fd::AsFd;

mod follow;

/// What the outputs show.
pub trait Source {
    /// For the UI: what is playing.
    fn name(&self) -> &str;
    /// Takes the picture due at `at`, the tick's scheduled CLOCK_MONOTONIC ns. The output thread calls it before each
    /// frame: the UI may not run.
    fn tick(&mut self, at: u64);
    /// Has a picture to draw.
    fn ready(&self) -> bool;
    /// Draws the picture shown now into `t` (`Rgba8Unorm`, `size`) and submits: the reframed view (`pano` false)
    /// or the 360 equirect.
    fn draw(&mut self, t: &wgpu::TextureView, size: [u32; 2], pano: bool);
    /// The AudioSpecificConfig of its AAC audio.
    fn asc(&mut self) -> Option<&[u8]>;
    /// The AAC packets heard since the last call, each with the CLOCK_MONOTONIC ns it started playing at.
    fn audio(&mut self, f: &mut dyn FnMut(u64, &[u8]));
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

/// CLOCK_MONOTONIC in ns (`cam`'s, the capture worker's camera clock offset goes by it too).
pub use cam::mono;

/// A file's AAC track handed out packet by packet as the audio clock passes them.
pub struct Tap {
    m: Mp4,
    t: usize,
    pub asc: Vec<u8>,
    next: usize,
    last: f64,
    /// CLOCK_MONOTONIC ns − clock, smoothed: the clock moves in steps of the device's buffers. NaN after a jump
    /// until the clock moves past `c0`, where it jumped to.
    off: f64,
    c0: f64,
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
            buf: vec![],
        })
    }

    /// Hands `f` every packet that started playing since the last call, by `clock` (seconds of the track heard, as
    /// `media::audio::Clock`) read at `now` (CLOCK_MONOTONIC ns), with the time it started. A jump (seek, loop, a
    /// stall over 0.5 s) restarts at the clock once it moves again: a seek holds it until its frame shows, for less
    /// time than the smoothing would take to follow.
    pub fn take(&mut self, clock: f64, now: u64, f: &mut dyn FnMut(u64, &[u8])) {
        let Tap {
            m,
            t,
            next,
            last,
            off,
            c0,
            buf,
            ..
        } = self;
        let tr = &m.tracks[*t];
        let ts = tr.timescale as f64;
        let o = now as f64 - clock * 1e9;
        if !(clock >= *last && clock < *last + 0.5) {
            *next = tr.samples.partition_point(|s| (s.dts as f64) < clock * ts);
            (*off, *c0) = (f64::NAN, clock);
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
            *next += 1;
            if m.read(s, buf).is_ok() {
                f((*off + s.dts as f64 / ts * 1e9).max(0.0) as u64, buf);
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
/// OBS sources: id, name, size, 360.
const OBS: [(u32, &str, u32, u32, bool); 2] =
    [(1, "360", 3840, 1920, true), (2, "view", 1920, 1080, false)];
const CAM: &str = "X5 Camera (x5desk)";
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
    /// the outputs switched on: Go live starts these
    rtmp: bool,
    obs: bool,
    cam: bool,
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
            obs: true,
            cam: false,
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
                "bg" => s.bg = Bg::parse(v).unwrap_or(Bg::Off),
                "bgr" => s.bgr = v.parse().map_or(s.bgr, |r: f32| r.clamp(BGR[0], BGR[1])),
                _ => {}
            }
        }
        s.rtmp = rtmp.unwrap_or(!s.url.trim().is_empty());
        s
    }

    fn text(&self) -> String {
        let l = |s: &str| s.replace(['\n', '\r'], "");
        format!(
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
        )
    }

    /// Writes `f` owner-only on Unix; on Windows the file inherits the profile directory's ACL.
    #[cfg(unix)]
    fn save(&self, f: &Path) -> std::io::Result<()> {
        if let Some(d) = f.parent() {
            crate::private(d)?
        }
        let mut o = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(f)?;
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

/// What the test hook asks for (`X5DESK_TEST`): stream to `rtmp`, serve OBS, publish the camera (these switched on and
/// live unless `wait`: then they wait for Go live), the source, the statistics shown.
#[derive(Clone, Debug, Default)]
pub struct Hook {
    pub pick: Pick,
    pub rtmp: Option<String>,
    pub res: Option<usize>,
    pub fps: Option<u32>,
    pub kbps: Option<u32>,
    pub obs: bool,
    pub cam: bool,
    pub wait: bool,
    pub stats: bool,
    /// the OBS socket instead of `live::obs::path` (tests)
    pub sock: Option<PathBuf>,
    /// following on a live source: Pick someone once it shows (`arm`), then the most confident person found followed
    /// (`first`), until lost (`lost`), until another AI job holds the models (`wait`)
    pub follow: Option<String>,
    /// the background behind the followed person on OBS's view source, the blur's radius
    pub bg: Option<(Bg, Option<f32>)>,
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

/// The Format of OBS source `w` × `h` exported with `modifier`, at `fps`, with the audio of `asc`.
fn format(modifier: u64, w: u32, h: u32, fps: u32, asc: Option<&[u8]>) -> Format {
    let (rate, ch) = asc
        .map(media::mp4::asc_info)
        .and_then(Result::ok)
        .unwrap_or((0, 0));
    Format {
        modifier,
        w,
        h,
        fourcc: Fmt::Rgba.drm(),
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
    /// CLOCK_MONOTONIC ns of ms 0 and of audio sample 0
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
    /// CLOCK_MONOTONIC ns of the next audio sample.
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

    /// Lays `x` (`ch` channels at the stream's rate, starting to play at `ns`) on the stream's timeline: a gap before
    /// it becomes silence, an overlap is cut off its start. Following the source's own audio, they have to exceed
    /// `JUMP`; at the start of its audio they are exact (a packet cut off whole, heard before the stream started, is
    /// none of it).
    fn pcm(&mut self, ns: u64, x: &[f32], ch: usize) {
        let (at, r, tol) = (self.next(), self.rate as u64, self.cont as u64 * JUMP);
        if ns > at + tol {
            self.put(((ns - at) * r / 1_000_000_000) as usize, true);
        }
        let cut = match at.saturating_sub(ns) {
            d if d > tol => (d * r / 1_000_000_000) as usize,
            _ => 0,
        };
        self.buf.clear();
        for f in x.chunks_exact(ch).skip(cut) {
            self.buf.extend([f[0], f[(ch > 1) as usize]]);
        }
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
#[derive(Default)]
struct Out {
    ring: Option<(Ring, Vec<wgpu::TextureView>, Vec<u64>)>,
    s: Os,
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
    /// the source's audio rate
    rate: Option<u32>,
    /// the frame clock: frames made, made more than a frame period late, the latest (ns); ticks without a picture
    /// (the thread stalled, the source had none: a seek)
    made: (u64, u64, u64),
    missed: u64,
    rtmp: Option<Rs>,
    obs: Option<[Os; 2]>,
    cam: Option<Cs>,
    /// why RTMP, OBS or the camera failed to start (the camera: or a frame)
    err: [Option<String>; 3],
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
/// that repeated the last frame, when it started (CLOCK_MONOTONIC ns), the audio rate, the encoder's error.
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

/// An OBS source: watched, its ring's modifier, frames sent, skipped (all buffers held), missed by its clients (each
/// holds `obs::HOLD`), the ring's error.
#[derive(Clone, Default)]
struct Os {
    on: bool,
    m: Option<u64>,
    sent: u64,
    skip: u64,
    held: u64,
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
}

/// The Stream place's handle on the outputs. Their thread owns them ([`Outs`]); the screen edits its own copy of the
/// settings and hands it over, and shows their state.
pub struct Live {
    sh: Arc<Mutex<Sh>>,
    quit: Arc<AtomicBool>,
    th: Option<thread::JoinHandle<()>>,
    g: Arc<Gpu>,
    set: Set,
    /// Go live pressed: the outputs switched on run; since when (CLOCK_MONOTONIC ns)
    live: bool,
    since: u64,
    /// where settings go; None under the test hook
    file: Option<PathBuf>,
    /// the OBS socket
    sock: Option<PathBuf>,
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
    hsent: bool,
    hjob: Option<Arc<crate::ai::Track>>,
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
                bg: h.bg.map_or(Bg::Off, |b| b.0),
                bgr: h.bg.and_then(|b| b.1).unwrap_or(1.5).clamp(BGR[0], BGR[1]),
                ..Set::default()
            },
            None => file
                .as_ref()
                .and_then(|f| std::fs::read_to_string(f).ok())
                .map_or_else(Set::default, |t| Set::parse(&t)),
        };
        let sock = hook
            .as_ref()
            .and_then(|h| h.sock.clone())
            .or_else(|| obs::path().ok());
        let pick = hook.as_ref().map_or(Pick::Player, |h| h.pick);
        let stats = hook.as_ref().is_some_and(|h| h.stats);
        let live = hook
            .as_ref()
            .is_some_and(|h| !h.wait && (h.rtmp.is_some() || h.obs || h.cam));
        let hf = hook.as_ref().and_then(|h| h.follow.clone());
        let sh = Arc::new(Mutex::new(Sh {
            set: set.clone(),
            live,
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
                let bg = match bg_line(&self.set, self.live, x) {
                    Some((true, _)) => {
                        (x.bg.as_ref()).is_some_and(|b| b.n[0] > 0 || b.err.is_some())
                    }
                    _ => true,
                };
                f.steps >= 45 && matches!(s, Some(Tracked | Checked | Found)) && bg
            }
        }
    }

    /// Stop: every output, and following.
    fn stop(&mut self) {
        (self.live, self.fol) = (false, None);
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
        let ons = states(&self.set, self.live, &st, self.sock.is_some());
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
    fn head(&mut self, ui: &mut egui::Ui, ons: &[On; 3]) {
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
                    (self.live, self.since) = (true, mono());
                }
            });
        });
        if self.live {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
    }

    /// The outputs' cards: RTMP with its server, key, size, rate and bitrate; the OBS source; the PipeWire camera.
    /// Each with its switch, its state, its errors and (with the statistics) its counts.
    fn outputs(&mut self, ui: &mut egui::Ui, st: &Stat, ons: &[On; 3]) {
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
            let tip = match &self.sock {
                Some(p) => tr!(
                    "Our OBS plugin (x5desk-obs.so) shows it: the 360° picture or the view, through {path}",
                    path = p.display()
                ),
                None => t("No runtime folder for its socket (XDG_RUNTIME_DIR)").into(),
            };
            let sub = tr!("Add \"{name}\" in OBS; frames stay on the GPU", name = CAM);
            if top(ui, "OBS source", &sub, self.set.obs, true, &tip) {
                self.set.obs = !self.set.obs;
            }
            state(ui, &ons[1]);
            // the background behind the followed person, on the view source
            label(ui, "Background behind the person");
            let tips = [
                "The view source as it is",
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
                crate::export::sheet::bar(ui, "obs bgr", "Radius", 64.0, &mut self.set.bgr, lo, hi, true, &s)
                    .on_hover_text(t(
                        "The blur's spread, as a share of the frame's height: the same look at every size",
                    ));
            }
            if let Some((ok, l)) = bg_line(&self.set, self.live, st) {
                note(ui, &l, if ok { SECOND } else { QUIET });
            }
            if let Some(os) = &st.obs {
                for ((_, name, w, h, _), o) in OBS.iter().zip(os) {
                    if let Some(e) = &o.err {
                        note(ui, &format!("{name}: {e}"), DANGER);
                    }
                    if self.stats {
                        let m = o.m.map_or(String::new(), |m| format!(", modifier {m:#x}"));
                        stat(
                            ui,
                            &tr!(
                                "{name} ({w} × {h}): {state}{m} · sent {sent} · skipped {skip} (all buffers held) · \
                                 missed {held} (a client holds {hold} frames)",
                                name,
                                w,
                                h,
                                state = t(if o.on { "watched" } else { "not watched" }),
                                m,
                                sent = o.sent,
                                skip = o.skip,
                                held = o.held,
                                hold = obs::HOLD
                            ),
                        );
                    }
                }
            }
        });
        card(ui, |ui| {
            let sub = tr!("Video calls see \"{name}\" as a webcam", name = CAM);
            let tip = "A PipeWire video source: the view at 1920 × 1080, or the 3840 × 1920 equirect, as the app asks";
            if top(ui, "PipeWire camera", &sub, self.set.cam, true, tip) {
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
                let res = ui.interact(
                    c,
                    ui.make_persistent_id(("source", i)),
                    egui::Sense::click(),
                );
                let on = self.pick == p;
                res.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, t(NAME[i]))
                });
                let hot = res.hovered() || res.has_focus();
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
                if res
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
        let rate = st.rate.filter(|_| ok);
        let mic = match (self.pick, &src.cap.web) {
            (Pick::Webcam, Some(w)) => w.lock().unwrap().note(),
            _ => None,
        };
        let stream = st.rtmp.as_ref().map(|r| r.rate);
        let s = audio(self.pick, &have, ok, rate, mic.as_deref(), stream);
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
            if let Some(i) = pills(ui, lr, "stream lens", &names, cur, true, &[], 12.0) {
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
/// The outputs' names: RTMP, OBS, the camera.
const NAMES: [&str; 3] = ["RTMP", "OBS source", "PipeWire camera"];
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

/// The outputs Go live starts (RTMP, OBS, the camera): those switched on; none while not live.
fn outs(s: &Set, live: bool) -> [bool; 3] {
    [s.rtmp, s.obs, s.cam].map(|o| o && live)
}

/// The outputs' states (RTMP, OBS, the camera) from the settings, Go live and the output thread's last state; `sock`:
/// the OBS socket has a path.
fn states(s: &Set, live: bool, st: &Stat, sock: bool) -> [On; 3] {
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
    let obs = match (&st.err[1], &st.obs) {
        _ if !s.obs => On::Off,
        _ if !sock => On::Needs("No runtime folder for its socket (XDG_RUNTIME_DIR)"),
        _ if !live => On::Ready,
        (Some(e), _) => On::Failed(e.clone()),
        (_, None) => On::Starting(t("Starting…").into()),
        (_, Some(o)) => On::Live(
            t(match (o[0].on, o[1].on) {
                (false, false) => "waiting for OBS to show it",
                (true, false) => "OBS shows the 360° picture",
                (false, true) => "OBS shows the view",
                (true, true) => "OBS shows the 360° picture and the view",
            })
            .into(),
        ),
    };
    let cam = match (&st.err[2], &st.cam) {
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
    [rtmp, obs, cam]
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
/// running (its size and rate once known), Webcam Mode running (the capture it replays, if one).
#[derive(Clone, Debug, Default)]
struct Have {
    file: Option<String>,
    cam: bool,
    preview: Option<Option<[u32; 3]>>,
    webcam: Option<Option<String>>,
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

/// The OBS card's line under its background (`s.bg`): whether it applies now and what the view source then shows, else
/// why not (the OBS source off, not live, nobody followed, OBS showing the 360° picture alone or nothing yet, the
/// worker's failure); nothing while it is off.
fn bg_line(s: &Set, live: bool, st: &Stat) -> Option<(bool, String)> {
    let what = match s.bg {
        Bg::Off => return None,
        Bg::Clear => "Live: the view source shows the person, transparent around them",
        Bg::Blur => "Live: the view source shows the person, the rest blurred",
    };
    let no = |w: &str| Some((false, t(w).into()));
    match (st.obs.as_ref().map(|o| [o[0].on, o[1].on]), &st.bg) {
        _ if !s.obs => no("Switch the OBS source on: the background goes with its view source."),
        _ if !live => no("Applies once live, to the view source, while the view follows someone."),
        (None, _) => no("Waiting for the OBS source to start."),
        _ if !st.subj => no(
            "Nobody followed: the view source goes as it is. Follow a person on the preview first.",
        ),
        (Some([true, false]), _) => {
            no("OBS shows the 360° picture: the background is for the view source only.")
        }
        (Some([_, false]), _) => no("Waiting for OBS to show the view source."),
        (_, Some(Bgs { err: Some(e), .. })) => Some((false, tr!("Background failed: {e}", e))),
        (_, Some(b)) if b.masks > 0 => Some((true, t(what).into())),
        _ => Some((true, t("Starting: the person network loads…").into())),
    }
}

/// The audio line: what the source brings (`rate`: its audio's, Hz), or silent and why (`mic`: why the microphone
/// is silent); a stream at another rate (`stream`, Hz) says so.
fn audio(
    p: Pick,
    h: &Have,
    ok: bool,
    rate: Option<u32>,
    mic: Option<&str>,
    stream: Option<u32>,
) -> String {
    let mut s = match (p, rate) {
        _ if !ok => t("Audio: none until the source runs.").into(),
        (Pick::Preview, _) => {
            t("Audio: silent for this source. The X5's microphone comes with Webcam Mode.").into()
        }
        (Pick::Player, Some(r)) => tr!("Audio: the video's sound, {r} Hz.", r),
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
    /// the settings applied; live (Go live pressed), and the outputs started for it: RTMP, OBS, the camera
    set: Set,
    live: bool,
    on: [bool; 3],
    sock: Option<PathBuf>,
    src: Option<Weak<Mutex<dyn Source + Send>>>,
    /// the source `step` upgraded, dropped after GATE: dropping a source's last Arc joins its media thread, whose
    /// decoders take GATE around their copies (macOS)
    held: Option<Arc<Mutex<dyn Source + Send>>>,
    asc: Option<Vec<u8>>,
    /// the frame clock: the next tick (CLOCK_MONOTONIC ns), 0 = stopped
    next: u64,
    tx: Option<Tx>,
    obs: Option<(Server, [Out; 2])>,
    dec: Option<Aac>,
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
    /// the audio heard since the last pass: per packet its start (ns) and end in `ab`; their bytes
    ai: Vec<(u64, usize)>,
    ab: Vec<u8>,
    st: Stat,
    /// test hook: the state on stderr every 5 s (the window may not draw); UI frames so far
    hook: bool,
    told: Instant,
    frames: u64,
    /// held while an output runs: App Nap (macOS) would stretch the frame clock while the window is hidden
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
            on: [false; 3],
            sock,
            src: None,
            held: None,
            asc: None,
            next: 0,
            tx: None,
            obs: None,
            dec: None,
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
        if w[2] != self.on[2] {
            self.cam(w[2]);
        }
        if w[0] != self.on[0] && !(w[0] && self.pending && !self.ready) {
            self.pending = false;
            self.rtmp(w[0]);
        }
    }

    fn obs(&mut self, on: bool) {
        self.on[1] = on;
        self.st.err[1] = None;
        if !on {
            self.obs = None;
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
            Err(e) => self.st.err[1] = Some(tr!("OBS socket: {e}", e)),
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

    /// Tells OBS clients each exported source's format again (its audio or rate changed).
    fn formats(&mut self) {
        let Some((s, outs)) = &mut self.obs else {
            return;
        };
        for ((id, _, w, h, _), o) in OBS.iter().zip(outs.iter()) {
            if let Some(r) = &o.ring {
                let m = r.0.imgs[0].modifier;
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
    /// PipeWire buffer dequeued). What follows the draws runs after: conversion, encoding, sending.
    fn step(&mut self) -> Duration {
        self.sync();
        let g = &*self.g;
        let mut watched = false;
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
        // the background: while OBS shows the view (live) and the view follows someone (as of the last pass)
        let shown = (self.obs.as_ref()).is_some_and(|(_, o)| o[1].s.on);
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
        if out != self.awake.is_some() {
            self.awake = out.then(crate::awake::hold);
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
        let aud = self.tx.is_some() || watched;
        let src = self.src.as_ref().and_then(Weak::upgrade);
        self.held = src.clone();
        let Outs {
            tx,
            obs,
            cam,
            conv,
            vis,
            pv,
            grab,
            ready: was,
            asc,
            ai,
            ab,
            st,
            set,
            bgo,
            ..
        } = self;
        // the targets (view, size, 360): RTMP, OBS 360 and view, the camera, the preview, the test hook's grabs
        let mut tg: [Option<(wgpu::TextureView, [u32; 2], bool)>; 7] = Default::default();
        let (mut rt, mut ob, mut cf) = (None, [None; 2], None);
        if due.is_some() {
            if let Some(t) = tx.as_mut() {
                match t.f - t.done.load(Relaxed) < video::encode::SLOTS as u64 {
                    true => (tg[0], rt) = (Some((t.pv.clone(), [t.w, t.h], t.pano)), Some(t)),
                    false => t.skip += 1,
                }
            }
            // DMA-BUFs and PipeWire buffers only while the source has a picture (it had one at the last pass): without
            // one they go back unused, and their acquire submits would only keep the queue busy
            if let Some((s, outs)) = obs.as_mut().filter(|_| *was) {
                for (k, ((id, _, w, h, pano), o)) in OBS.iter().zip(outs.iter_mut()).enumerate() {
                    let Some((r, v, _)) = &mut o.ring else {
                        continue;
                    };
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
            if let Some(Cam {
                cam: c,
                mode,
                pic,
                views,
                sent,
                ..
            }) = cam.as_mut().filter(|_| *was)
            {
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
            // that frame, not by the source; a frame OBS skipped leaves the last one
            if *vis && (set.rtmp || ob[1].is_none() || !bgo.as_ref().is_some_and(Bgo::on)) {
                tg[4] = pv.clone();
            }
        }
        let gt = (grab.is_some() && *was)
            .then(|| OBS.map(|(.., w, h, _)| tex(g, w, h, wgpu::TextureFormat::Rgba8Unorm)));
        for (k, t) in gt.iter().flatten().enumerate() {
            let v = t.create_view(&Default::default());
            tg[5 + k] = Some((v, [t.width(), t.height()], OBS[k].4));
        }
        // the followed subject's box on the view drawn (asked only for the background)
        let (mut ready, mut ac, mut sb) = (false, false, None);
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
            let a = self.asc.as_deref();
            self.st.rate = a.and_then(|a| media::mp4::asc_info(a).ok()).map(|a| a.0);
            self.dec = None;
            self.formats();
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

    /// The audio heard since the last pass (`ai`, `ab`), decoded once: to the RTMP stream on its timeline (silence
    /// where none came, at `now`), f32 to OBS.
    fn audio(&mut self, now: u64) {
        let Outs {
            tx,
            obs,
            dec,
            asc,
            ai,
            ab,
            ..
        } = self;
        let mut ob = obs
            .as_mut()
            .filter(|(s, _)| OBS.iter().any(|o| s.watched(o.0)));
        if dec.is_none() {
            *dec = asc.as_deref().and_then(|a| Aac::new(a).ok());
        }
        let mut rt = tx.as_mut();
        if let Some(d) = dec.as_mut() {
            let mut at = 0;
            for &(ns, end) in ai.iter() {
                let (pkt, rate, ch) = (&ab[at..end], d.rate, d.ch as u32);
                at = end;
                let Ok(x) = d.decode(pkt) else { continue };
                if let Some(t) = rt.as_deref_mut().filter(|t| t.rate == rate) {
                    t.pcm(ns, x, ch as usize);
                }
                if let Some((s, _)) = ob.as_deref_mut() {
                    for (id, ..) in OBS {
                        if s.watched(id) {
                            s.audio(id, ns, rate, ch, x);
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

#[cfg(test)]
mod tests {
    use super::*;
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
        let mode = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
        mode(&d.0, 0o755).unwrap();
        mode(&f, 0o644).unwrap();
        s.save(&f).unwrap();
        let got = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((got(&d.0), got(&f)), (0o700, 0o600));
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
        fn new(c: &mut std::process::Command, f: &Path) -> Kid {
            use std::os::unix::process::CommandExt;
            let pp = std::process::id();
            // only async-signal-safe calls between fork and exec
            unsafe {
                c.pre_exec(move || {
                    // Linux only: elsewhere a killed test process can leave its listener running
                    #[cfg(target_os = "linux")]
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    // the parent died before the prctl
                    if libc::getppid() as u32 != pp {
                        libc::_exit(1);
                    }
                    Ok(())
                })
            };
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

    /// Every packet once, in order, each when the clock passes its start and timed by it; a seek or a jump
    /// restarts at the clock.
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
                t.take(c, now, &mut |ns, p| got.push((ns, c, p.len())));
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
                got.push((ns, 1.0, p.len()))
            });
        }
        assert!(got.is_empty());
        let resume = base as f64 + 3.14e9;
        let mut c = 1.016;
        while c < 1.1 {
            t.take(c, (resume + (c - 1.0) * 1e9) as u64, &mut |ns, p| {
                got.push((ns, c, p.len()))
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
                got.push((ns, c, 0))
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

    /// Frame n is the flat colour `col(n)`; audio is a file's AAC on a wall clock from `back` ns before the first
    /// call (`t0`, and its CLOCK_MONOTONIC ns): what it heard before comes at once with that call. `subj`: the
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

        fn audio(&mut self, f: &mut dyn FnMut(u64, &[u8])) {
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
        let o = std::process::Command::new(cmd).args(args).output().ok()?;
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

    /// `ffmpeg -listen` (test tool) on `port` into `file` once it listens, and its URL; None when it ends before it
    /// listens (the port is taken). Forked before `go` runs, ffmpeg started after it: a fork of this process took up
    /// to 0.6 s in the suite (its threads and GPU mappings; 1 ms in a process of its own, 2026-12-01), so a listener
    /// taking over a port `go` frees listens within 50 ms of it.
    fn listen(port: u16, file: &Path, go: impl FnOnce()) -> Option<(Kid, String)> {
        let url = format!("rtmp://127.0.0.1:{port}/live/test");
        let mut ff = Kid::new(
            std::process::Command::new("sh")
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
    /// as drawn) while OBS keeps the background.
    #[cfg(target_os = "linux")]
    #[test]
    fn obs_bg() {
        let Some(d) = samples() else { return };
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let run_dir =
            std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = Rm(run_dir.join(format!("x5desk-live-obsbg-{}", std::process::id())));
        let sock = dir.0.join("obs.sock");
        let hook = Hook {
            obs: true,
            sock: Some(sock.clone()),
            bg: Some((Bg::Clear, None)),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        let p = pat(&g, &d);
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
    /// selects no source.
    #[cfg(target_os = "linux")]
    #[test]
    fn obs() {
        let Some(d) = samples() else { return };
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let run_dir =
            std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = Rm(run_dir.join(format!("x5desk-live-obs-{}", std::process::id())));
        let sock = dir.0.join("obs.sock");
        let hook = Hook {
            obs: true,
            sock: Some(sock.clone()),
            ..Default::default()
        };
        let mut l = Live::new(&g, &cx, &egui::Context::default(), Some(hook));
        assert_eq!(l.sh.lock().unwrap().st.err[1], None);
        let p = pat(&g, &d);
        let mut c = obs::Client::connect(&sock, 0, &[]).unwrap();
        let (mut list, mut fmt, mut frames, mut pcm) = (vec![], None, vec![], (0usize, 0u32, 0u32));
        let mut sel = false;
        run(&mut l, &p, 2.5, |_| {
            while let Ok(m) = c.recv(Some(Duration::ZERO)) {
                match m {
                    obs::Msg::Hello(v) => list = v,
                    obs::Msg::Format(2, f) => fmt = Some(f),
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
                            let o = (f.off[0] + f.stride[0] * (f.h / 2) + 4 * (f.w / 2)) as usize;
                            let px = [b[0], b[1], b[2], b[o], b[o + 1], b[o + 2]];
                            libc::munmap(m, n);
                            px
                        };
                        frames.push((f.ts, px));
                        c.done(2, f.buf).unwrap();
                    }
                    obs::Msg::Audio {
                        src: 2,
                        rate,
                        ch,
                        pcm: x,
                        ..
                    } => pcm = (pcm.0 + x.len(), rate, ch),
                    _ => {}
                }
            }
            if !list.is_empty() && !sel {
                c.select(2).unwrap();
                sel = true;
            }
        });
        let names: Vec<&str> = list.iter().map(|x| x.1.as_str()).collect();
        assert_eq!(names, ["360", "view"]);
        let f = fmt.unwrap();
        assert_eq!(
            (f.w, f.h, f.fourcc, f.modifier, f.rate, f.ch),
            (1920, 1080, Fmt::Rgba.drm(), obs::MOD_LINEAR, 48000, 2)
        );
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
        // on the clock's grid; a longer gap only where the clock missed ticks or every buffer was held
        let per = 1_000_000_000 / 30;
        let extra: u64 = gaps.iter().map(|g| g / per - 1).sum();
        assert!(gaps.iter().all(|&g| g >= per && g % per == 0), "{gaps:?}");
        let s = l.sh.lock().unwrap().st.clone();
        let v = &s.obs.as_ref().unwrap()[1];
        assert!(extra <= s.missed + v.skip + v.held);
        assert_eq!((pcm.1, pcm.2), (48000, 2));
        assert!(pcm.0 > 48000 * 2 * 3 / 2, "{} samples", pcm.0);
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
        std::fs::remove_dir(&dir.0).unwrap();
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
        assert_eq!(outs(&s, true), [true, false, true]);
        assert_eq!(outs(&s, false), [false; 3]);
        assert_eq!(outs(&Set::default(), true), [false, true, false]);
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
        let o = states(&set, false, &st, true);
        assert_eq!(o, [On::Ready, On::Ready, On::Off]);
        assert_eq!(line(None, 2, &[]), "Not live · 2 outputs ready");
        assert_eq!(line(None, 1, &[]), "Not live · 1 output ready");
        assert_eq!(line(None, 0, &[]), "Not live · no output ready");
        // no URL: not ready; no socket path: OBS neither
        let bare = Set {
            url: " ".into(),
            ..set.clone()
        };
        let o = states(&bare, false, &st, false);
        assert!(matches!(o[0], On::Needs(_)) && matches!(o[1], On::Needs(_)));
        // live: RTMP waits for the source's first picture, OBS starts, the camera is off
        let o = states(&set, true, &st, true);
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
            t0: mono() - 754_000_000_000,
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
        let o = states(&set, true, &st, true);
        assert_eq!(
            o[0],
            On::Live("12:34 · 5980 kbit/s · 2 frames dropped".into())
        );
        assert_eq!(o[1], On::Live("OBS shows the 360° picture".into()));
        let run: Vec<&str> = (NAMES.iter().zip(&o))
            .filter(|(_, o)| o.runs())
            .map(|(n, _)| *n)
            .collect();
        assert_eq!(
            line(Some(3723), 0, &run),
            "Live for 1:02:03 · RTMP, OBS source"
        );
        assert_eq!(line(Some(5), 0, &[]), "Live for 0:05 · no output running");
        for (state, n) in [(State::Retrying, 3), (State::Connecting, 3)] {
            st.rtmp = Some(rs(state, n));
            assert_eq!(states(&set, true, &st, true)[0], On::Retry(3));
        }
        st.rtmp = Some(rs(State::Connecting, 0));
        assert_eq!(
            states(&set, true, &st, true)[0],
            On::Starting("Connecting…".into())
        );
        // a start that failed, an OBS socket in use
        st.rtmp = None;
        st.err = [
            Some("no RTMP URL".into()),
            Some("OBS socket: in use".into()),
            None,
        ];
        let o = states(&set, true, &st, true);
        assert_eq!(o[0], On::Failed("no RTMP URL".into()));
        assert_eq!(o[1], On::Failed("OBS socket: in use".into()));
        assert!(!o[0].runs() && !o[1].runs());
    }

    /// The OBS card's background line in each state: off (none), the OBS source off, not live, starting, nobody
    /// followed, OBS showing the 360° picture alone or nothing, the network loading, applied (transparent, blurred;
    /// the 360° picture shown beside the view changes nothing), the worker failed.
    #[test]
    fn background() {
        let set = Set {
            bg: Bg::Clear,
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
        let l = |s: &Set, live, x: &Stat| {
            bg_line(s, live, x).map(|(ok, l)| (ok, l.split([':', '.']).next().unwrap().to_owned()))
        };
        let no = |w: &str| Some((false, w.to_owned()));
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
        assert_eq!(l(&nobs, true, &on), no("Switch the OBS source on"));
        assert_eq!(
            l(&set, false, &on),
            no("Applies once live, to the view source, while the view follows someone")
        );
        assert_eq!(
            l(&set, true, &st(true, None, None)),
            no("Waiting for the OBS source to start")
        );
        assert_eq!(
            l(&set, true, &st(false, os(false, true), None)),
            no("Nobody followed")
        );
        assert_eq!(
            l(&set, true, &st(true, os(true, false), None)),
            no("OBS shows the 360° picture")
        );
        assert_eq!(
            l(&set, true, &st(true, os(false, false), None)),
            no("Waiting for OBS to show the view source")
        );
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
        let x = bg_line(&set, true, &st(true, os(false, true), b(3, None)))
            .unwrap()
            .1;
        assert!(x.ends_with("transparent around them"), "{x}");
        let blur = Set {
            bg: Bg::Blur,
            ..set.clone()
        };
        let x = bg_line(&blur, true, &st(true, os(false, true), b(3, None)))
            .unwrap()
            .1;
        assert!(x.ends_with("the rest blurred"), "{x}");
        let x = bg_line(&set, true, &st(true, os(false, true), b(3, Some("x"))));
        assert_eq!(x, Some((false, "Background failed: x".into())));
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
            ..Have::default()
        };
        assert_eq!(
            usable(Pick::Preview, &cam),
            (false, "Off: start it in the Camera place".into())
        );
        let h = Have {
            file: Some("v627.insv".into()),
            cam: true,
            preview: Some(Some([2656, 1328, 30])),
            webcam: Some(None),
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
        let a = |p, rate, mic, stream| audio(p, &h, true, rate, mic, stream);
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
            audio(Pick::Player, &none, false, None, None, None),
            "Audio: none until the source runs."
        );
    }
}

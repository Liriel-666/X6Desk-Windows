//! Settings screen and the app's preferences, `key=value` lines in `<config>/x5desk/settings`: the default export
//! preset, the audio output, the thumbnail cache's limit, this installation's client id (the camera remembers it once
//! its user allows the connection, over Bluetooth and Wi-Fi), and the Export sheet's settings and the editor's wind
//! filter and denoise as the user last left them (`export.<key>`, `editor.<key>`: [`vals`]; the export folder picked
//! last, `export_dest`), the text's locale (`lang`, a tag of `l10n::LOCALES`; none: the system's), the GPU to use
//! (`gpu`, an adapter's name; none: Automatic), read before the window's device opens ([`pick`]: at the next start;
//! Automatic when its device doesn't open; `--gpu` overrides it; `x5desk mcp` takes `--gpu` alone). The download folder
//! and auto-connect stay in the camera screen's own file (`camera`); this page edits them through it, and what agents
//! may do through crate mcp's tiers file (`mcp::config`, as `x5desk mcp enable` writes it). Dates as the locale writes
//! them, sizes in decimal units.

use crate::{
    album,
    camera::Cam,
    editor::doc,
    export::{self, PRESETS, Set, sheet},
    gpu,
    l10n::{self, t},
    theme::*,
    viewer,
};
use cpal::traits::{DeviceTrait, HostTrait};
use eframe::egui::{
    self, Align, FontId, Label, Layout, Margin, Rect, RichText, Role, Sense, Ui, WidgetInfo, pos2,
    vec2,
};
use mcp::config::{self, Tier, Tiers};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Condvar, Mutex, OnceLock,
        atomic::{AtomicU32, Ordering::Relaxed},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use video::{Codec, Gpu};

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// export preset key (`export::PRESETS`)
    pub preset: Option<String>,
    /// cpal output device id; None: the system default
    pub audio: Option<String>,
    /// thumbnail cache limit, bytes
    pub cache: u64,
    pub id: String,
    /// the Export sheet's settings as the user last left them (`export::Exp::kept`); None: never set
    pub exp: Option<Set>,
    /// the editor's wind filter and denoise strengths the user set last (`editor::Editor::last`)
    pub ed: (Option<f32>, Option<f32>),
    /// the export folder the user picked last (`export::Exp::picked`)
    pub dest: Option<PathBuf>,
    /// the locale picked in Settings (`l10n::LOCALES`); None: the system's
    pub lang: Option<usize>,
    /// the GPU to use from the next start (`wgpu::AdapterInfo::name`); None: Automatic
    pub gpu: Option<String>,
    /// Windows Media Foundation export encoder preference: auto, intel, amd, software.
    pub encoder: String,
    file: Option<PathBuf>,
    /// a test hook's (`prefs=`): no thumbnail cache, as without a file
    hook: bool,
}

/// A setting as a prefs value: `put` writes it, `get` reads it back (None: unreadable).
trait Val: Sized {
    fn put(&self) -> String;
    fn get(s: &str) -> Option<Self>;
}

/// A [`Val`] in place ([`vals`]): `take` keeps the value there when `s` is unreadable.
trait Field {
    fn text(&self) -> String;
    fn take(&mut self, s: &str);
}

impl<T: Val> Field for T {
    fn text(&self) -> String {
        self.put()
    }

    fn take(&mut self, s: &str) {
        if let Some(v) = T::get(s) {
            *self = v
        }
    }
}

macro_rules! val {
    ($($t:ty),*) => {$(
        impl Val for $t {
            fn put(&self) -> String {
                self.to_string()
            }

            fn get(s: &str) -> Option<$t> {
                s.parse().ok()
            }
        }
    )*};
}
val!(bool, u8, u32);

impl Val for f32 {
    /// the shortest text that reads back to the same bits
    fn put(&self) -> String {
        self.to_string()
    }

    /// finite only: a NaN never equals itself, and the settings would differ from the saved ones (and be saved) every
    /// frame
    fn get(s: &str) -> Option<f32> {
        s.parse().ok().filter(|v: &f32| v.is_finite())
    }
}

impl<T: Val> Val for Option<T> {
    fn put(&self) -> String {
        self.as_ref().map_or("none".into(), T::put)
    }

    fn get(s: &str) -> Option<Option<T>> {
        match s {
            "none" => Some(None),
            s => T::get(s).map(Some),
        }
    }
}

/// A frame rate, `num/den`.
impl Val for (u32, u32) {
    fn put(&self) -> String {
        format!("{}/{}", self.0, self.1)
    }

    fn get(s: &str) -> Option<(u32, u32)> {
        let (a, b) = s.split_once('/')?;
        Some((a.parse().ok()?, b.parse().ok()?)).filter(|r| r.0 > 0 && r.1 > 0)
    }
}

impl Val for Codec {
    fn put(&self) -> String {
        format!("{self:?}")
    }

    fn get(s: &str) -> Option<Codec> {
        [Codec::H264, Codec::H265]
            .into_iter()
            .find(|c| c.put() == s)
    }
}

impl Val for fx::Look {
    fn put(&self) -> String {
        format!("{self:?}")
    }

    fn get(s: &str) -> Option<fx::Look> {
        fx::Look::ALL.into_iter().find(|l| l.put() == s)
    }
}

impl Val for export::Bg {
    fn put(&self) -> String {
        format!("{self:?}")
    }

    fn get(s: &str) -> Option<export::Bg> {
        use export::Bg::*;
        [Off, Color, Image, Blur].into_iter().find(|b| b.put() == s)
    }
}

/// An sRGB colour, `rrggbb`.
impl Val for [u8; 3] {
    fn put(&self) -> String {
        format!("{:02x}{:02x}{:02x}", self[0], self[1], self[2])
    }

    fn get(s: &str) -> Option<[u8; 3]> {
        export::rgb(s)
    }
}

/// A file (the background's still), interned (`export::still`); one that isn't UTF-8 reads back changed.
impl Val for &'static Path {
    fn put(&self) -> String {
        self.to_string_lossy().into()
    }

    fn get(s: &str) -> Option<&'static Path> {
        (!s.is_empty()).then(|| export::still(Path::new(s)))
    }
}

/// The Export sheet's settings by prefs key (`export.<key>`), the adjustments by the project file's (`doc::ADJ`).
/// Apart: the preset, by its key (`Prefs::save`); the stabilisation and its smoothing, which each clip brings
/// (`export::Exp::source`).
fn vals(x: &mut Set) -> impl Iterator<Item = (&'static str, &mut dyn Field)> {
    let v: [(&str, &mut dyn Field); 22] = [
        ("pano", &mut x.pano),
        ("w", &mut x.w),
        ("h", &mut x.h),
        ("codec", &mut x.codec),
        ("deep", &mut x.deep),
        ("mbps", &mut x.mbps),
        ("qp", &mut x.qp),
        ("fps", &mut x.fps),
        ("raft", &mut x.raft),
        ("colour", &mut x.colour),
        ("look", &mut x.look),
        ("amt", &mut x.amt),
        ("faces", &mut x.faces),
        ("plates", &mut x.plates),
        ("wind", &mut x.wind),
        ("denoise", &mut x.denoise),
        ("jq", &mut x.jq),
        ("nr", &mut x.nr),
        ("bg", &mut x.bg),
        ("bgc", &mut x.bgc),
        ("bgr", &mut x.bgr),
        ("bgi", &mut x.bgi),
    ];
    let a = doc::ADJ.map(|a| a.0).into_iter();
    v.into_iter()
        .chain(a.zip(doc::adj(&mut x.adj).map(|p| p as &mut dyn Field)))
}

/// The editor's by prefs key (`editor.<key>`).
fn eds(e: &mut (Option<f32>, Option<f32>)) -> [(&'static str, &mut dyn Field); 2] {
    [("wind", &mut e.0), ("denoise", &mut e.1)]
}

/// The value of the last `<pre><k>=` line of `t`.
fn line<'a>(t: &'a str, pre: &str, k: &str) -> Option<&'a str> {
    (t.lines().rev()).find_map(|l| l.strip_prefix(pre)?.strip_prefix(k)?.strip_prefix('='))
}

/// The output the player, the live outputs and the editor's preview play on ([`output`]): [`Prefs::audio`], set by
/// the Settings screen.
static AUDIO: Out = Out::new(media::audio::device);

/// An output device looked up off the UI thread (an id lists ALSA's devices): the newest pick looked up so far (its
/// id, the device with that id when there was one), the picks made, the newest one looked up; the lookup
/// (`media::audio::device`).
struct Out {
    m: Mutex<(Option<String>, Option<cpal::Device>, u32, u32)>,
    c: Condvar,
    look: fn(Option<&str>) -> Option<cpal::Device>,
}

/// A pick's lookup result, handed over when it drops: also when the lookup panics, which left every later `get` (each
/// file opened) waiting.
struct Done(&'static Out, u32, Option<String>, Option<cpal::Device>);

impl Drop for Done {
    fn drop(&mut self) {
        let mut m = self.0.m.lock().unwrap_or_else(|e| e.into_inner());
        // an earlier pick whose lookup ends later changes nothing
        if self.1 > m.3 {
            (m.0, m.1, m.3) = (self.2.take(), self.3.take(), self.1);
        }
        self.0.c.notify_all();
    }
}

/// Whether `d` is the device with this id (as [`Prefs::audio`] keeps it).
fn is(d: &cpal::Device, id: &str) -> bool {
    d.id().is_ok_and(|x| x.to_string() == id)
}

impl Out {
    const fn new(look: fn(Option<&str>) -> Option<cpal::Device>) -> Out {
        Out {
            m: Mutex::new((None, None, 0, 0)),
            c: Condvar::new(),
            look,
        }
    }

    /// Looks up the device with this id (as [`Prefs::audio`] keeps it) on a thread of its own. Unknown or None: the
    /// system default, as it is at each `get`.
    fn pick(&'static self, id: Option<String>) {
        let n = {
            let mut m = self.m.lock().unwrap();
            m.2 += 1;
            m.2
        };
        thread::spawn(move || {
            let mut d = Done(self, n, id, None);
            if let Some(i) = d.2.as_deref() {
                d.3 = (self.look)(Some(i)).filter(|x| is(x, i));
            }
        });
    }

    /// The newest pick's device, else the system default; waits while its lookup runs. macOS: a picked device that was
    /// not there at the pick or is gone since (the device kept names it by CoreAudio's id, which lasts while it is
    /// connected) is looked up again here, and kept when found: one back under a new id plays there again.
    fn get(&self) -> Option<cpal::Device> {
        let def = || cpal::default_host().default_output_device();
        let m = self.c.wait_while(self.m.lock().unwrap(), |m| m.3 < m.2);
        let m = m.unwrap();
        let d = m.1.clone();
        #[cfg(target_os = "macos")]
        if let Some(i) = (m.0.clone()).filter(|i| !d.as_ref().is_some_and(|d| is(d, i))) {
            let (n, look) = (m.2, self.look);
            drop(m);
            // a lookup that panics gives the default, as at the pick
            let d = std::panic::catch_unwind(|| look(Some(&i)));
            let d = d.ok().flatten().filter(|x| is(x, &i));
            let mut m = self.m.lock().unwrap();
            // unless a newer pick came meanwhile
            if m.2 == n {
                m.1 = d.clone();
            }
            drop(m);
            return d.or_else(def);
        }
        drop(m);
        d.or_else(def)
    }
}

/// The output device the user picked, else the system default. Waits for a lookup under way (just after a pick):
/// never call it on the UI thread.
pub fn output() -> Option<cpal::Device> {
    AUDIO.get()
}

/// The last playback volume, independent of the per-clip and editor mixer levels.
pub fn playback_volume() -> f32 {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("volume=").and_then(|v| v.parse::<f32>().ok()))
        })
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0))
        .unwrap_or(1.0)
}

/// The preview quality's three stages as they are stored: full, HQ (half width and height) and SD (a quarter).
pub const PREVIEW_STAGES: [(f32, &str); 3] = [(1.0, "Full"), (0.5, "HQ"), (0.25, "SD")];

/// What the picture's width and height are divided by at preview stage `scale`.
pub fn preview_div(scale: f32) -> u32 {
    match scale {
        s if s >= 0.75 => 1,
        s if s >= 0.375 => 2,
        _ => 4,
    }
}

/// The stage now set, as `f32` bits; 0 until first read. The editor asks every frame.
static PREVIEW: AtomicU32 = AtomicU32::new(0);

/// Read the preview quality: one of [`PREVIEW_STAGES`]' values.
pub fn preview_scale() -> f32 {
    match PREVIEW.load(Relaxed) {
        0 => {
            let scale = stored_preview_scale();
            PREVIEW.store(scale.to_bits(), Relaxed);
            scale
        }
        bits => f32::from_bits(bits),
    }
}

fn stored_preview_scale() -> f32 {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("preview_scale=").and_then(|v| v.parse::<f32>().ok())))
        .filter(|v| v.is_finite())
        .map(|v| 1.0 / preview_div(v) as f32)
        .unwrap_or(1.0)
}

/// Save a finite scalar preference without disturbing the other preferences.
fn save_scalar(key: &str, value: f32, min: f32, max: f32) {
    if !value.is_finite() {
        return;
    }
    let Some(f) = file() else {
        return;
    };
    let value = format!("{key}={}", value.clamp(min, max));
    let prefix = format!("{key}=");
    let current = std::fs::read_to_string(&f).unwrap_or_default();
    if current.lines().any(|line| line == value) {
        return;
    }
    let mut lines: Vec<String> = current
        .lines()
        .filter(|line| !line.starts_with(&prefix))
        .map(str::to_owned)
        .collect();
    lines.push(value);
    if let Some(parent) = f.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(f, lines.join("\n") + "\n");
}

/// Save the player's volume independently of the per-clip and editor mixer levels.
pub fn save_playback_volume(volume: f32) {
    save_scalar("volume", volume, 0.0, 1.0);
}

/// Save the player's preview render scale.
pub fn save_preview_scale(scale: f32) {
    PREVIEW.store((1.0 / preview_div(scale) as f32).to_bits(), Relaxed);
    save_scalar("preview_scale", scale, 0.25, 1.0);
}

/// The user's settings file, `<config>/x5desk/settings`.
pub fn file() -> Option<PathBuf> {
    crate::xdg("XDG_CONFIG_HOME", ".config").map(|d| d.join("x5desk").join("settings"))
}

/// `--gpu`'s value at this start (`main`): it overrides [`Prefs::gpu`] until the next.
pub static FLAG: OnceLock<String> = OnceLock::new();

/// The window's adapter for `video::PICK`, read before its device opens, and whether it is `video::PREFER`red:
/// `--gpu`'s value (`flag`), that one alone, else the GPU picked in Settings (the `gpu` line of the settings file `f`)
/// as its index among the adapters `names` lists (`x5desk --gpu list`'s order), Automatic after it when its device
/// doesn't open; None: Automatic, also when the adapter picked is not here. Either said on stderr.
pub fn pick(
    flag: Option<String>,
    f: Option<&Path>,
    names: impl FnOnce() -> Vec<String>,
) -> Option<(String, bool)> {
    if flag.is_some() {
        return flag.map(|w| (w, false));
    }
    let n = picked(f)?;
    let i = names().iter().position(|x| *x == n);
    match i {
        Some(i) => eprintln!(
            "x5desk: the GPU picked in Settings, {n}, is adapter {i}: Automatic if its device doesn't open"
        ),
        None => eprintln!(
            "x5desk: the GPU picked in Settings, {n}, is not here: the fastest that comes up instead"
        ),
    }
    i.map(|i| (i.to_string(), true))
}

/// The GPU picked in Settings: the `gpu` line of the settings file `f`; None: Automatic.
pub fn picked(f: Option<&Path>) -> Option<String> {
    let s = std::fs::read_to_string(f?).ok()?;
    line(&s, "", "gpu")
        .filter(|n| !n.is_empty())
        .map(Into::into)
}

/// The choices of the alert at a start after a lost GPU ([`Settings::alert`]): keep using the GPU running now for now,
/// always use it, try the lost one again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Keep,
    Always,
    Again,
}

impl Choice {
    /// The test hook's `lost=keep|always|again`.
    pub fn parse(v: &str) -> Option<Choice> {
        let c = [Choice::Keep, Choice::Always, Choice::Again];
        ["keep", "always", "again"]
            .iter()
            .position(|x| *x == v)
            .map(|i| c[i])
    }
}

/// The GPU lost last time as this start found it: the marker's adapter ([`gpu::Lost`]), what the start did about it,
/// the marker file; the alert's choice (None: not made), why it failed, the test hook's choice to make.
#[derive(Debug)]
pub struct Gone {
    pub l: gpu::Lost,
    pub ask: gpu::Ask,
    pub f: PathBuf,
    pub chose: Option<Choice>,
    pub err: Option<String>,
    pub auto: Option<Choice>,
}

impl Gone {
    pub fn new(l: gpu::Lost, ask: gpu::Ask, f: PathBuf) -> Gone {
        Gone {
            l,
            ask,
            f,
            chose: None,
            err: None,
            auto: None,
        }
    }
}

/// The alert's choice `c` with x5desk on the adapter named `run`: Always makes it the GPU to use (`p` saved); Always
/// and Again clear the marker `f` (decided; Keep leaves it, to ask at the next start again). Err: the marker stays.
pub fn chosen(c: Choice, p: &mut Prefs, f: &Path, run: &str) -> Result<(), String> {
    match c {
        Choice::Keep => return Ok(()),
        Choice::Always => {
            p.gpu = Some(run.into());
            p.save()
        }
        Choice::Again => {}
    }
    match std::fs::remove_file(f) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", f.display())),
        _ => Ok(()),
    }
}

/// A Unix time as the locale writes a day and time (`Tue, Dec 1, 2026, 2:03 PM`), in this computer's zone now.
fn when(at: u64) -> String {
    let off = cam::camera::clock().2 as i64;
    crate::library::dated(crate::library::stamp(at as i64 + off))
}

/// A random (version 4) UUID.
fn uuid() -> String {
    let mut b = [0u8; 16];
    if let Err(e) = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)) {
        eprintln!("x5desk: /dev/urandom: {e}");
    }
    (b[6], b[8]) = (b[6] & 0x0f | 0x40, b[8] & 0x3f | 0x80);
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

impl Prefs {
    /// `None`: nothing persists (a test hook without `prefs=`); a missing id is made and saved. Each remembered
    /// setting that reads is taken, the default for one missing or unreadable.
    pub fn load(file: Option<PathBuf>) -> Prefs {
        let mut p = Prefs {
            preset: None,
            audio: None,
            cache: album::CAP,
            id: String::new(),
            exp: None,
            ed: (None, None),
            dest: None,
            lang: None,
            gpu: None,
            encoder: "auto".into(),
            file,
            hook: false,
        };
        let t = p
            .file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .unwrap_or_default();
        for l in t.lines() {
            match l.split_once('=') {
                Some(("preset", v)) => p.preset = Some(v.into()),
                Some(("audio", v)) => p.audio = Some(v.into()),
                Some(("cache", v)) => p.cache = v.parse().unwrap_or(p.cache),
                Some(("id", v)) => p.id = v.into(),
                Some(("export_dest", v)) => p.dest = Some(v.into()),
                Some(("lang", v)) => p.lang = l10n::find(v),
                Some(("gpu", v)) => p.gpu = Some(v.into()).filter(|v: &String| !v.is_empty()),
                Some(("encoder", v)) if ["auto", "intel", "amd", "software"].contains(&v) => p.encoder = v.into(),
                _ => {}
            }
        }
        if t.lines().any(|l| l.starts_with("export.")) {
            let mut x = Set::default();
            for (k, v) in vals(&mut x) {
                if let Some(s) = line(&t, "export.", k) {
                    v.take(s)
                }
            }
            match line(&t, "export.", "preset") {
                Some("none") => x.preset = None,
                Some(k) => x.preset = PRESETS.iter().position(|e| e.0 == k).or(x.preset),
                None => {}
            }
            // a preset whose format the lines changed: custom settings
            x.settle();
            p.exp = Some(x);
        }
        for (k, v) in eds(&mut p.ed) {
            if let Some(s) = line(&t, "editor.", k) {
                v.take(s)
            }
        }
        if p.id.is_empty() {
            p.id = uuid();
            p.save();
        }
        p
    }

    /// A test hook's (`prefs=<file>`): `file` persists as the user's would, but there is no thumbnail cache.
    pub fn hook(file: Option<PathBuf>) -> Prefs {
        Prefs {
            hook: true,
            ..Prefs::load(file)
        }
    }

    pub fn save(&self) {
        let Some(f) = &self.file else { return };
        let mut s = String::new();
        // These player preferences are updated independently while the app is running.
        // Preserve their latest values when the main Settings page rewrites the file.
        let current = std::fs::read_to_string(f).unwrap_or_default();
        for key in ["volume", "preview_scale"] {
            let prefix = format!("{key}=");
            if let Some(value) = current.lines().rev().find_map(|line| line.strip_prefix(&prefix)) {
                s += &format!("{key}={value}\n");
            }
        }
        for (k, v) in [
            ("preset", self.preset.clone()),
            ("audio", self.audio.clone()),
            ("cache", Some(self.cache.to_string())),
            ("id", Some(self.id.clone())),
            // a path that isn't UTF-8 isn't kept
            (
                "export_dest",
                self.dest.as_ref().and_then(|d| d.to_str()).map(Into::into),
            ),
            ("lang", self.lang.map(|i| l10n::LOCALES[i].0.into())),
            ("gpu", self.gpu.clone()),
            ("encoder", Some(self.encoder.clone())),
        ] {
            if let Some(v) = v {
                s += &format!("{k}={v}\n");
            }
        }
        if let Some(mut x) = self.exp {
            s += &format!(
                "export.preset={}\n",
                x.preset.map_or("none", |i| PRESETS[i].0)
            );
            for (k, v) in vals(&mut x) {
                s += &format!("export.{k}={}\n", v.text());
            }
        }
        let mut e = self.ed;
        for (k, v) in eds(&mut e) {
            s += &format!("editor.{k}={}\n", v.text());
        }
        let t = f.with_extension("new");
        let r = f
            .parent()
            .map_or(Ok(()), crate::private)
            .and_then(|_| std::fs::write(&t, s))
            .and_then(|_| std::fs::rename(&t, f));
        if let Err(e) = r {
            eprintln!("{}: {e}", f.display());
        }
    }

    /// The thumbnail cache at its limit; none when nothing persists or under a test hook (the user's cache is neither
    /// read, written nor trimmed).
    pub fn thumbs(&self) -> album::Cache {
        let mut c = match self.file {
            Some(_) if !self.hook => album::Cache::new(),
            _ => album::Cache::at(None),
        };
        c.cap = self.cache;
        c
    }

    /// The Export sheet's settings at start: as the user left them, else the defaults in the default preset's format.
    pub fn set(&self) -> Set {
        self.exp.unwrap_or_else(|| {
            let mut x = Set::default();
            if let Some(i) = self.preset() {
                x.apply(i)
            }
            x
        })
    }

    /// The text's locale: the one picked, else the system's; under a test hook the one picked, else the source.
    pub fn locale(&self) -> usize {
        match self.hook {
            true => self.lang.unwrap_or(0),
            false => l10n::pick(self.lang, &l10n::system()),
        }
    }

    /// The default preset's index.
    pub fn preset(&self) -> Option<usize> {
        let k = self.preset.as_deref()?;
        export::PRESETS.iter().position(|p| p.0 == k)
    }
}

/// Cache limits offered, MB.
const CAPS: [u64; 5] = [250, 500, 1000, 2000, 5000];

fn mb(b: u64) -> String {
    match b {
        0..1_000_000_000 => tr!("{n} MB", n = format_args!("{:.1}", b as f64 / 1e6)),
        _ => tr!("{n} GB", n = format_args!("{:.2}", b as f64 / 1e9)),
    }
}

/// The page's sections as the test hook's `settings=` names them (it starts scrolled to that one): `gpu` is Graphics'
/// GPU to use, `add` AI agents' part from the agent folder on.
pub const SECS: [&str; 8] = [
    "general", "audio", "cache", "camera", "graphics", "gpu", "agents", "add",
];

/// The tiers as AI agents lists them: what each lets an agent do.
const TIERS: [(Tier, &str, &str); 5] = [
    (
        Tier::Read,
        "Read",
        "State, listings, thumbnails, file details, jobs, the capture state",
    ),
    (
        Tier::Local,
        "Local",
        "Writes into the agent folder: downloads, stills and exports",
    ),
    (
        Tier::Camera,
        "Camera",
        "The camera link and capture: mode, settings, photos, recordings, highlight marks",
    ),
    (Tier::Delete, "Delete", "Deleting files on the camera"),
    (
        Tier::Untested,
        "Untested",
        "Modes, settings and shutters x5desk has not run on an X5, and favorites",
    ),
];

/// The design's dropdown chevron.
const CHEVRON: &str = "M6 9l6 6 6-6";
/// The design's warning sign.
const WARN: &str = "M12 3.5l9.5 16.5h-19z M12 10v4.5 M12 17.2v.3";

/// What agents may do: the tiers file of `mcp::config` (`<config>/x5desk/mcp`), read with its [`config::Watch`]
/// (again when the file changes: `x5desk mcp enable` in a terminal) and written with `enable_at`, as `x5desk mcp
/// enable` and `disable` write it; without a file (a test hook's run without `agents=`) only on the page.
struct Mcp {
    file: Option<PathBuf>,
    watch: Option<config::Watch>,
    on: Tiers,
    /// why the last write failed
    err: Option<String>,
}

impl Mcp {
    fn new(file: Option<PathBuf>) -> Mcp {
        let watch = (file.clone()).map(|f| config::Watch::new(config::Source::File(f), None));
        let on = watch.as_ref().map_or(Tiers::NONE, |w| w.tiers());
        Mcp {
            file,
            watch,
            on,
            err: None,
        }
    }

    /// The file read again if it changed.
    fn poll(&mut self) {
        if let Some(t) = self.watch.as_mut().and_then(|w| w.poll()) {
            self.on = t
        }
    }

    /// `t` switched: the set written whole (the file's other lines kept), as `enable` writes it.
    fn flip(&mut self, t: Tier) {
        let n = (Tier::ALL.into_iter())
            .filter(|x| self.on.has(*x) != (*x == t))
            .fold(Tiers::NONE, Tiers::with);
        let Some(f) = &self.file else {
            self.on = n;
            return;
        };
        match config::enable_at(f, n) {
            Ok(n) => (self.on, self.err) = (n, None),
            Err(e) => self.err = Some(format!("{}: {e}", f.display())),
        }
    }
}

pub struct Settings {
    pub p: Prefs,
    /// the shared device past its name and type: name and value per row (source text where it is words)
    gpu: Vec<(&'static str, String)>,
    /// the adapter running, and why the ones tried before it failed (`video::Gpu::first`, the test hook's `passed=`)
    run: wgpu::AdapterInfo,
    passed: Option<String>,
    /// the GPU picked did not open at this start: x5desk runs on Automatic's
    fell: bool,
    /// every adapter (`video::list`), listed on the device's instance when the page first shows
    cards: Option<Vec<(wgpu::AdapterInfo, [String; 2], bool)>>,
    inst: wgpu::Instance,
    /// the GPU picked when x5desk started
    gpu0: Option<String>,
    /// its decode checks' counts, which change ([`checks`])
    #[cfg(target_os = "linux")]
    checks: std::sync::Arc<video::gpu::Checks>,
    cache: album::Cache,
    /// the thumbnail cache's files and bytes, measured when the page opens
    usage: Option<Usage>,
    /// the cache thread (a directory of up to ~5000 files): trims to a limit (None: only measures), sends the usage
    io: Option<(Sender<Option<u64>>, Receiver<Usage>)>,
    /// output devices (id, name), listed on a thread when the page first opens: ALSA takes a while
    outs: Vec<(String, String)>,
    listing: Option<Receiver<Vec<(String, String)>>>,
    listed: bool,
    /// the frame it was last drawn in
    shown: Option<u64>,
    mcp: Mcp,
    /// the agent folder; the Claude Code command for this x5desk, or why there is none; when Copy copied it
    agent: Option<PathBuf>,
    add: Result<String, String>,
    copied: Option<Instant>,
    /// test hook: the section scrolled to ([`SECS`])
    go: Option<usize>,
    /// the GPU lost last time (Graphics says it; the alert asks)
    pub lost: Option<Gone>,
}

type Usage = (usize, u64);

/// The driver's name and version as wgpu has them, the backend when it has none (Metal: the system's own).
pub fn driver(i: &wgpu::AdapterInfo) -> String {
    let v: Vec<&str> = [&i.driver, &i.driver_info]
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    match v.is_empty() {
        true => format!("{:?}", i.backend),
        false => v.join(" "),
    }
}

/// An adapter's kind, as Settings names it.
fn kind(d: wgpu::DeviceType) -> &'static str {
    use wgpu::DeviceType as D;
    match d {
        D::DiscreteGpu => "Discrete",
        D::IntegratedGpu => "Integrated",
        D::VirtualGpu => "Virtual",
        D::Cpu => "CPU",
        D::Other => "Other",
    }
}

/// The Graphics page's decode checks row: the pictures a redo recovered and those that could not be decoded since the
/// start, the memory the redos read (the host's fails more often); none where decodes aren't checked (RADV reports no
/// decode status).
#[cfg(target_os = "linux")]
fn checks(c: &video::gpu::Checks) -> Option<String> {
    use std::sync::atomic::Ordering::Relaxed;
    let (r, f) = (c.redone.load(Relaxed), c.failed.load(Relaxed));
    let m = c
        .read()
        .map_or(String::new(), |m| tr!(" (redone from {m} memory)", m));
    c.on.then(|| {
        trn!(
            r,
            "{r} picture recovered{m}, {f} could not be decoded",
            "{r} pictures recovered{m}, {f} could not be decoded",
            r,
            m,
            f
        )
    })
}

/// Codec operations of a video queue, as text.
#[cfg(target_os = "linux")]
fn ops(f: ash::vk::VideoCodecOperationFlagsKHR) -> String {
    use ash::vk::VideoCodecOperationFlagsKHR as V;
    let v: Vec<&str> = [
        (V::DECODE_H264, "H.264"),
        (V::DECODE_H265, "H.265"),
        (V::ENCODE_H264, "H.264"),
        (V::ENCODE_H265, "H.265"),
    ]
    .iter()
    .filter(|x| f.contains(x.0))
    .map(|x| x.1)
    .collect();
    if v.is_empty() {
        "none".into()
    } else {
        v.join(", ")
    }
}

/// A section: the surface with a line, its name in caps over `add`'s fields; its rect.
fn card(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) -> Rect {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke((1.0, DIVIDER))
        .corner_radius(10)
        .inner_margin(Margin {
            left: 16,
            right: 16,
            top: 14,
            bottom: 16,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // not the columns' justified layout: its text would be justified too
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 14.0;
                caps(ui, name);
                add(ui)
            })
        })
        .response
        .rect
}

/// A field of a section: its label, control and note, 6 apart.
fn field(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        add(ui)
    });
}

/// A control's label.
fn lab(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(t(s)).color(SECOND));
}

/// Small, wrapped, quiet: a field's note.
fn note(ui: &mut Ui, s: &str) {
    viewer::text(ui, s, 12.0, QUIET);
}

/// A line across the section, between its parts.
fn rule(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.center().y, (1.0, DIVIDER));
}

/// `k` (in `kc`) and its value `v` in JetBrains Mono at the right on one line, or under it when both don't fit; the
/// value selectable.
fn kv(ui: &mut Ui, k: &str, kc: egui::Color32, v: &str) {
    let f = FontId::monospace(12.0);
    let p = ui.painter();
    let (kw, vw) = (
        p.layout_no_wrap(t(k).into(), FontId::proportional(13.0), kc)
            .size()
            .x,
        p.layout_no_wrap(v.into(), f.clone(), TEXT).size().x,
    );
    let v = Label::new(RichText::new(v).font(f).color(TEXT)).wrap();
    if kw + 12.0 + vw <= ui.available_width() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t(k)).color(kc));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(v));
        });
    } else {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(t(k)).color(kc));
            ui.add(v);
        });
    }
}

/// Rows of a key (quiet) and its value wrapped beside it (JetBrains Mono when its flag is set), 12 points; the keys
/// are text as shown.
fn dl(ui: &mut Ui, rows: &[(&str, String, bool)]) {
    let kf = FontId::proportional(12.0);
    let kw = (rows.iter())
        .map(|r| {
            ui.painter()
                .layout_no_wrap(r.0.into(), kf.clone(), QUIET)
                .size()
                .x
        })
        .fold(0.0, f32::max)
        + 16.0;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 8.0);
        for (k, v, m) in rows {
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(kw, 16.0), Sense::hover());
                (ui.painter()).text(r.left_top(), egui::Align2::LEFT_TOP, *k, kf.clone(), QUIET);
                let f = if *m {
                    FontId::monospace(12.0)
                } else {
                    kf.clone()
                };
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width());
                    ui.add(Label::new(RichText::new(v).font(f).color(TEXT)).wrap())
                });
            });
        }
    });
}

/// A box of `s` in JetBrains Mono (a folder, a command), wrapped, and a small button `b` beside it; true when clicked.
fn boxed(ui: &mut Ui, s: &str, b: &str) -> bool {
    ui.horizontal(|ui| {
        let bw = (ui.painter())
            .layout_no_wrap(t(b).into(), medium(12.0), TEXT)
            .size()
            .x
            + 22.0;
        let w = ui.available_width() - bw - ui.spacing().item_spacing.x;
        egui::Frame::new()
            .fill(PANEL)
            .stroke((1.0, LINE))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(w - 22.0);
                let s = RichText::new(s).font(FontId::monospace(12.0)).color(TEXT);
                ui.add(Label::new(s).wrap());
            });
        sheet::small(ui, b, true).clicked()
    })
    .inner
}

/// A dropdown of the design, `w` × `h`: `cur` at the left, the chevron at the right; its menu lists `items` (`at` the
/// picked one) and `more` (a quiet line) under them. The item picked.
fn menu(
    ui: &mut Ui,
    w: f32,
    h: f32,
    cur: &str,
    items: &[String],
    at: Option<usize>,
    more: Option<&str>,
) -> Option<usize> {
    let (r, res) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, cur));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    p.rect(
        r,
        8.0,
        if hot { LINE } else { RAISED },
        (1.0, LINE),
        egui::StrokeKind::Inside,
    );
    let mut j = egui::text::LayoutJob::simple_singleline(cur.into(), medium(12.0), TEXT);
    j.wrap = egui::text::TextWrapping::truncate_at_width(w - 44.0);
    let g = p.layout_job(j);
    p.galley(
        pos2(r.left() + 10.0, r.center().y - g.size().y / 2.0),
        g,
        TEXT,
    );
    let c = Rect::from_center_size(pos2(r.right() - 17.0, r.center().y), vec2(14.0, 14.0));
    icon(p, c, CHEVRON, 2.0, SECOND);
    let mut hit = None;
    egui::Popup::menu(&res).width(w).show(|ui| {
        for (i, s) in items.iter().enumerate() {
            if ui.selectable_label(at == Some(i), s).clicked() {
                hit = Some(i)
            }
        }
        if let Some(m) = more {
            ui.label(RichText::new(t(m)).color(QUIET));
        }
    });
    if hot {
        res.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    hit
}

/// A choice of GPU to use as a card: `name` and `tag` on a line (the tag under the name when both don't fit), `sub`
/// under them; amber while `on`. True when clicked.
fn choice(ui: &mut Ui, on: bool, name: &str, tag: &str, sub: &str) -> bool {
    let w = ui.available_width();
    let iw = w - 28.0;
    let p = ui.painter();
    let tg = p.layout(tag.into(), FontId::proportional(12.0), SECOND, iw);
    let ng = p.layout_no_wrap(name.into(), semibold(13.0), TEXT);
    let one = ng.size().x + 10.0 + tg.size().x <= iw;
    let ng = p.layout(name.into(), semibold(13.0), TEXT, iw);
    let sg = p.layout(sub.into(), FontId::proportional(12.0), SECOND, iw);
    let top = match one {
        true => ng.size().y.max(tg.size().y),
        false => ng.size().y + 2.0 + tg.size().y,
    };
    let (r, res) = ui.allocate_exact_size(vec2(w, 20.0 + top + 3.0 + sg.size().y), Sense::click());
    res.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
    let hot = res.hovered() || res.has_focus();
    let (fill, line) = match (on, hot) {
        (true, _) => (AMBER.gamma_multiply(0.1), AMBER),
        (false, true) => (LINE, QUIET),
        _ => (RAISED, LINE),
    };
    let p = ui.painter();
    p.rect(r, 10.0, fill, (2.0, line), egui::StrokeKind::Inside);
    let o = r.min + vec2(14.0, 10.0);
    let at = match one {
        true => pos2(r.right() - 14.0 - tg.size().x, o.y),
        false => o + vec2(0.0, ng.size().y + 2.0),
    };
    p.galley(at, tg, SECOND);
    p.galley(o, ng, TEXT);
    p.galley(o + vec2(0.0, top + 3.0), sg, SECOND);
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// A notice of the Graphics card: the warning icon, `title` (source text), `body` and `more` (quieter) under it.
fn warn(ui: &mut Ui, title: &str, body: &str, more: &str) {
    egui::Frame::new()
        .fill(RAISED)
        .stroke((1.0, LINE))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                let r = Rect::from_min_size(r.min + vec2(0.0, 1.0), vec2(16.0, 16.0));
                icon(ui.painter(), r, WARN, 1.75, TEXT);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(t(title)).font(semibold(13.0)));
                    ui.add(Label::new(RichText::new(body).color(TEXT)).wrap());
                    ui.add(Label::new(RichText::new(more).size(12.0).color(SECOND)).wrap());
                });
            });
        });
}

impl Settings {
    /// `at`: the MCP host's config dir (its tiers file `<dir>/mcp`) and the agent folder, as Activity reads them;
    /// `go` and `passed`: the test hook's `settings=` (an index of [`SECS`]) and `passed=` (an adapter's name: shown
    /// passed over, its device not opened).
    pub fn new(
        g: &Gpu,
        p: Prefs,
        at: Option<(PathBuf, Option<PathBuf>)>,
        go: Option<usize>,
        passed: Option<String>,
    ) -> Settings {
        let i = g.adapter.get_info();
        let gpu = vec![("Driver", driver(&i))];
        #[cfg(target_os = "linux")]
        let gpu = [
            gpu,
            vec![
                ("Video decode", ops(g.dec.ops)),
                (
                    "Video encode",
                    g.enc.as_ref().map_or("none".into(), |q| ops(q.ops)),
                ),
                (
                    "DMA-BUF export",
                    match g.mem_fd.is_some() {
                        true => "yes (OBS, PipeWire camera)".into(),
                        false => "no".into(),
                    },
                ),
            ],
        ]
        .concat();
        #[cfg(target_os = "macos")]
        let gpu = [
            gpu,
            vec![
                ("Video decode", "VideoToolbox: H.264, H.265".into()),
                ("Video encode", "VideoToolbox: H.264, H.265".into()),
                (
                    "DMA-BUF export",
                    "no (OBS, PipeWire camera: Linux only)".into(),
                ),
            ],
        ]
        .concat();
        let passed = (passed.map(|n| format!("{n}: its device did not open (X5DESK_TEST=passed)")))
            .or(g.passed_over.clone());
        let cache = p.thumbs();
        AUDIO.pick(p.audio.clone());
        let (cfg, agent) = at.map_or((None, None), |(d, a)| (Some(d.join("mcp")), a));
        Settings {
            gpu0: p.gpu.clone(),
            p,
            gpu,
            run: i,
            passed,
            fell: video::PREFER.load(std::sync::atomic::Ordering::Relaxed)
                && g.passed_over.is_some(),
            cards: None,
            inst: g.instance.clone(),
            #[cfg(target_os = "linux")]
            checks: g.checks.clone(),
            cache,
            usage: None,
            io: None,
            outs: vec![],
            listing: None,
            listed: false,
            shown: None,
            mcp: Mcp::new(cfg),
            agent,
            add: mcp::cli::exe_path().map(|e| mcp::cli::claude_code(&e)),
            copied: None,
            go,
            lost: None,
        }
    }

    /// Has the cache thread trim the cache to `cap` (None: only measure it) and measure it.
    fn disk(&mut self, ctx: &egui::Context, cap: Option<u64>) {
        let (tx, _) = self.io.get_or_insert_with(|| {
            let ((tx, rx), (utx, urx)) = (mpsc::channel(), mpsc::channel());
            let (c, ctx) = (self.cache.clone(), ctx.clone());
            thread::spawn(move || {
                for cap in rx {
                    if let Some(x) = cap {
                        c.trim(x)
                    }
                    if utx.send(c.usage()).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
            (tx, urx)
        });
        let _ = tx.send(cap);
    }

    /// `frame`: the UI frame number (a page shown again after a gap is measured again).
    pub fn ui(&mut self, ui: &mut Ui, frame: u64, cam: &mut Cam, exp: &mut export::Exp) {
        if let Some((_, rx)) = &self.io {
            self.usage = rx.try_iter().last().or(self.usage);
        }
        if self.shown.map(|s| s + 1) != Some(frame) {
            self.disk(ui.ctx(), None);
        }
        self.shown = Some(frame);
        if !self.listed {
            self.listed = true;
            let (tx, rx) = mpsc::channel();
            let c = ui.ctx().clone();
            thread::spawn(move || {
                let v = cpal::default_host()
                    .output_devices()
                    .map(|d| {
                        d.filter_map(|d| {
                            let n = d.description().ok()?.name().to_string();
                            Some((d.id().ok()?.to_string(), n))
                        })
                        .collect()
                    })
                    .unwrap_or_default();
                let _ = tx.send(v);
                c.request_repaint();
            });
            self.listing = Some(rx);
        }
        if let Some(v) = self.listing.as_ref().and_then(|r| r.try_recv().ok()) {
            (self.outs, self.listing) = (v, None);
        }
        if self.cards.is_none() {
            self.cards = Some(video::list(&self.inst));
        }
        self.mcp.poll();
        egui::Panel::top("settings head")
            .frame(egui::Frame::new().inner_margin(Margin::symmetric(20, 14)))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(t("Settings")).font(semibold(20.0)).color(TEXT));
                let d = |d: Option<&Path>| d.map_or(t("none").to_string(), sheet::tilde);
                let s = tr!(
                    "Saved as you change them, in {config} · thumbnails and what the library search saw: {cache}",
                    config = d(self.p.file.as_deref().and_then(Path::parent)),
                    cache = d(self.cache.dir().and_then(Path::parent))
                );
                ui.add(Label::new(RichText::new(s).size(12.0).color(QUIET)).wrap());
            });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin {
                            left: 20,
                            right: 20,
                            top: 18,
                            bottom: 24,
                        })
                        .show(ui, |ui| {
                            // the design's columns, 340 wide at least: Graphics and AI agents beside the rest, or
                            // under it
                            let w = ui.available_width();
                            let n = match w {
                                w if w >= 3.0 * 340.0 + 32.0 => 3,
                                w if w >= 2.0 * 340.0 + 16.0 => 2,
                                _ => 1,
                            };
                            ui.spacing_mut().item_spacing = vec2(16.0, 16.0);
                            let mut at = [Rect::NOTHING; SECS.len()];
                            ui.columns(n, |c| {
                                at[0] = self.general(&mut c[0], cam, exp);
                                at[1] = self.audio(&mut c[0]);
                                at[2] = self.thumbs(&mut c[0]);
                                at[3] = self.link(&mut c[0]);
                                [at[4], at[5]] = self.graphics(&mut c[n.min(2) - 1]);
                                [at[6], at[7]] = self.agents(&mut c[n - 1]);
                            });
                            if let Some(i) = self.go {
                                let a = egui::style::ScrollAnimation::none();
                                ui.scroll_to_rect_animation(at[i], Some(Align::TOP), a);
                            }
                        })
                })
        });
    }

    fn general(&mut self, ui: &mut Ui, cam: &mut Cam, exp: &mut export::Exp) -> Rect {
        card(ui, "General", |ui| {
            field(ui, |ui| {
                lab(ui, "Language");
                let mut v = vec!["System"];
                v.extend(l10n::LOCALES.map(|l| l.1));
                let tip = "The system's language where x5desk has it, else English (US)";
                let cur = Some(self.p.lang.map_or(0, |i| i + 1));
                let pick = viewer::seg(ui, "set lang", &v, cur, v.len(), 12.0, &[tip]);
                if let Some(i) = pick.filter(|&i| Some(i) != cur) {
                    self.p.lang = i.checked_sub(1);
                    self.p.save();
                    l10n::set(self.p.locale());
                }
                note(
                    ui,
                    &tr!(
                        "Dates and times as the language writes them ({example}); sizes are in decimal units \
                         (1 MB = 1 000 000 bytes).",
                        example = crate::library::dated(20260116152900)
                    ),
                );
            });
            field(ui, |ui| {
                lab(ui, "Download folder");
                if boxed(ui, &sheet::tilde(cam.dest()), "Change…") {
                    cam.pick_dest();
                }
                note(
                    ui,
                    "Camera downloads and card imports go here; the Library lists the recordings in it.",
                );
            });
            field(ui, |ui| {
                lab(ui, "Default export preset");
                let cur = self.p.preset();
                let v: Vec<String> = PRESETS.iter().map(|x| t(x.1).to_string()).collect();
                let at = cur.unwrap_or(0);
                let w = ui.available_width();
                if let Some(i) = menu(ui, w, 32.0, &v[at], &v, Some(at), None) {
                    self.p.preset = Some(PRESETS[i].0.into());
                    exp.preset(i);
                    self.p.exp = exp.kept;
                    self.p.save();
                }
                note(
                    ui,
                    "The Export sheet takes its format now and marks it the default; its other settings stay as \
                     you left them.",
                );
            });
        })
    }

    fn audio(&mut self, ui: &mut Ui) -> Rect {
        card(ui, "Audio", |ui| {
            field(ui, |ui| {
                lab(ui, "Output");
                let mut v = vec![t("System default").to_string()];
                v.extend(self.outs.iter().map(|o| o.1.clone()));
                let at = match &self.p.audio {
                    None => Some(0),
                    Some(i) => self.outs.iter().position(|o| o.0 == *i).map(|k| k + 1),
                };
                // a device not listed (yet) by its id
                let cur = at.map_or_else(
                    || self.p.audio.clone().unwrap_or_default(),
                    |k| v[k].clone(),
                );
                let more = self.listing.is_some().then_some("Listing devices…");
                let w = ui.available_width();
                if let Some(k) = menu(ui, w, 32.0, &cur, &v, at, more) {
                    let a = k.checked_sub(1).map(|k| self.outs[k].0.clone());
                    AUDIO.pick(a.clone());
                    self.p.audio = a;
                    self.p.save();
                }
                note(
                    ui,
                    "The player and the live outputs play here from the next file opened, the editor's preview from \
                     its next start.",
                );
            });
        })
    }

    fn thumbs(&mut self, ui: &mut Ui) -> Rect {
        card(ui, "Thumbnail cache", |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    lab(ui, "In use");
                    ui.label(match (self.cache.dir(), self.usage) {
                        (None, _) => t("no cache folder").to_string(),
                        (_, Some((n, b))) => tr!("{n} thumbnails, {size}", n, size = mb(b)),
                        _ => t("measuring…").to_string(),
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let r = sheet::small(ui, "Clear", self.cache.dir().is_some());
                    if r.on_hover_text(t("Thumbnails come from the camera again"))
                        .clicked()
                    {
                        self.disk(ui.ctx(), Some(0));
                    }
                });
            });
            ui.horizontal(|ui| {
                lab(ui, "Limit");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut c: Vec<u64> = CAPS.map(|m| m * 1_000_000).into();
                    // the limit of an older version, or one set by hand
                    if !c.contains(&self.p.cache) {
                        c.push(self.p.cache)
                    }
                    let v: Vec<String> = c.iter().map(|&b| mb(b)).collect();
                    let at = c.iter().position(|&b| b == self.p.cache);
                    if let Some(k) = menu(ui, 120.0, 30.0, &mb(self.p.cache), &v, at, None)
                        && c[k] != self.p.cache
                    {
                        (self.p.cache, self.cache.cap) = (c[k], c[k]);
                        self.p.save();
                        // the least recently used go first
                        self.disk(ui.ctx(), Some(c[k]));
                    }
                });
            });
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                let d = self.cache.dir().map_or(t("none").into(), sheet::tilde);
                kv(ui, "Folder", QUIET, &d);
                note(ui, "Over the limit, the least recently used go first.");
            });
        })
    }

    fn link(&mut self, ui: &mut Ui) -> Rect {
        card(ui, "Camera link", |ui| {
            field(ui, |ui| {
                kv(ui, "Client id", SECOND, &self.p.id);
                note(
                    ui,
                    "The camera remembers this computer by it once you allow the connection on the camera.",
                );
            });
        })
    }

    /// Graphics: the GPU passed over, the device, the decode checks; GPU to use. Its rect and GPU to use's.
    fn graphics(&mut self, ui: &mut Ui) -> [Rect; 2] {
        let mut pick = Rect::NOTHING;
        let r = card(ui, "Graphics", |ui| {
            if let Some(w) = &self.passed {
                let s = match self.fell {
                    true => {
                        "This is the GPU picked under GPU to use. x5desk runs on Automatic's choice instead, the \
                         fastest GPU that came up, and tries the one picked first again at the next start."
                    }
                    false => {
                        "x5desk runs on the next GPU instead, and tries the faster one first again at the next \
                         start."
                    }
                };
                warn(ui, "Passed over", w, t(s));
            }
            if let Some(g) = &self.lost {
                let run = &self.run.name;
                let s = match (g.ask, g.chose) {
                    (_, Some(Choice::Always)) => {
                        tr!(
                            "x5desk runs on the {run} from now on: it is the GPU to use below.",
                            run
                        )
                    }
                    (gpu::Ask::Only, _) => {
                        t("It is the only GPU here: x5desk runs on it again.").into()
                    }
                    (gpu::Ask::Other { here: false }, _) => tr!(
                        "It is not here now: x5desk runs on the {run} and asks again at the next start.",
                        run
                    ),
                    (gpu::Ask::Other { .. }, _) => {
                        tr!(
                            "x5desk runs on the {run} for now and asks again at the next start.",
                            run
                        )
                    }
                    (gpu::Ask::No, _) => t("x5desk asks before it runs on it again.").into(),
                };
                warn(
                    ui,
                    "Lost last time",
                    &format!("{} · {}", g.l.name, when(g.l.at)),
                    &s,
                );
            }
            let i = &self.run;
            let ty = format!(
                "{} · {:?} · {:04x}:{:04x}",
                t(kind(i.device_type)),
                i.backend,
                i.vendor,
                i.device
            );
            let mut rows = vec![
                (t("Adapter"), i.name.clone(), false),
                (t("Type"), ty, false),
            ];
            rows.extend((self.gpu.iter()).map(|(k, v)| (t(k), t(v).to_string(), false)));
            #[cfg(target_os = "linux")]
            {
                let c = checks(&self.checks);
                let c = c.unwrap_or_else(|| t("Not reported by this driver").into());
                rows.push((t("Decode checks"), c, false));
            }
            dl(ui, &rows);
            #[cfg(target_os = "linux")]
            note(
                ui,
                "Where the driver reports how each decode ended (NVIDIA), a picture it left unfinished is decoded \
                 again before it is shown or exported; one still unfinished after three tries is used as it came \
                 out. Decode checks counts them since x5desk started.",
            );
            rule(ui);
            pick = ui
                .vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.label(RichText::new(t("GPU to use")).font(semibold(13.0)));
                    self.gpus(ui);
                    #[cfg(target_os = "windows")]
                    {
                        rule(ui);
                        ui.label(RichText::new(t("Export encoder")).font(semibold(13.0)));
                        let choices = [
                            ("auto", "Automatic"),
                            ("intel", "Intel Quick Sync"),
                            ("amd", "AMD Radeon"),
                            ("software", "Software (CPU)"),
                        ];
                        let items: Vec<String> = choices.iter().map(|(_, name)| t(name).to_string()).collect();
                        let at = choices.iter().position(|(key, _)| *key == self.p.encoder).unwrap_or(0);
                        let width = ui.available_width();
                        if let Some(i) = menu(ui, width, 32.0, &items[at], &items, Some(at), None) {
                            self.p.encoder = choices[i].0.into();
                            video::windows::encode::set_preference(&self.p.encoder);
                            self.p.save();
                        }
                        note(ui, "Selects the encoder used for video export. Software encodes on the CPU (H.265 with x265, 8 and 10 bit; slow at high resolutions); changing this does not change the GPU used for rendering.");
                    }
                })
                .response
                .rect;
        });
        [r, pick]
    }

    /// GPU to use: Automatic, each adapter (and the one picked when it is not here), the notes.
    fn gpus(&mut self, ui: &mut Ui) {
        let run = &self.run;
        let auto = video::PICK.get().is_none() || self.fell;
        let mut v = vec![(
            None,
            t("Automatic").to_string(),
            if auto {
                tr!("now: {name}", name = run.name)
            } else {
                String::new()
            },
            t("The fastest GPU, or the next when its device doesn't open").to_string(),
        )];
        for (x, [d, e], _) in self.cards.iter().flatten() {
            let no = (self.passed.iter()).any(|p| {
                p.split("; ")
                    .any(|p| p.starts_with(&format!("{}: ", x.name)))
            });
            let tag = match (x == run, no) {
                (true, _) => t("running now"),
                (_, true) if self.fell && self.gpu0.as_ref() == Some(&x.name) => {
                    t("did not open at this start: on Automatic")
                }
                (_, true) => t("did not open at this start"),
                _ if self.lost.as_ref().is_some_and(|g| g.l.is(x)) => t("lost last time"),
                _ => "",
            };
            let sub = [t(kind(x.device_type)).to_string(), driver(x)]
                .into_iter()
                .chain([tr!("decodes {d}", d), tr!("encodes {e}", e)])
                .collect::<Vec<_>>()
                .join(" · ");
            v.push((Some(x.name.clone()), x.name.clone(), tag.into(), sub));
        }
        if let Some(n) = (self.p.gpu.clone()).filter(|n| !v.iter().any(|x| x.0.as_ref() == Some(n)))
        {
            let s = t("x5desk starts on Automatic while it is missing").to_string();
            v.push((Some(n.clone()), n, t("not here").into(), s));
        }
        for (k, name, tag, sub) in v {
            if choice(ui, k == self.p.gpu, &name, &tag, &sub) && k != self.p.gpu {
                self.p.gpu = k;
                self.p.save();
            }
        }
        let s = match FLAG.get() {
            Some(w) => tr!(
                "This start took --gpu {w}: x5desk runs on the {name}. The choice here applies at the next start \
                 without --gpu.",
                w,
                name = run.name
            ),
            None if self.p.gpu == self.gpu0 => {
                t("A change applies at the next start: the GPU's device opens when x5desk starts.")
                    .into()
            }
            None => tr!(
                "Applies at the next start, when the GPU's device opens. Until then x5desk stays on the {name}.",
                name = run.name
            ),
        };
        ui.add(Label::new(RichText::new(s).size(12.0).color(TEXT)).wrap());
        note(
            ui,
            "--gpu on the command line overrides this: x5desk --gpu radeon, or a GPU's number from x5desk --gpu \
             list. x5desk mcp takes --gpu too.",
        );
    }

    /// The alert at a start after a lost GPU ([`gpu::Ask::Other`]): what happened (the GPU, when) and the choices
    /// ([`chosen`]; Escape or a click beside it keeps this one for now). True: start again (Try the lost one again).
    pub fn alert(&mut self, ctx: &egui::Context) -> bool {
        let Some(g) = self.lost.as_mut().filter(|g| g.chose.is_none()) else {
            return false;
        };
        let gpu::Ask::Other { here } = g.ask else {
            return false;
        };
        let (mut c, run, l) = (g.auto.take(), &self.run.name, &g.l);
        let w = (ctx.content_rect().width() - 48.0).clamp(280.0, 480.0);
        let frame = egui::Frame::new()
            .fill(SURFACE)
            .stroke((1.0, LINE))
            .corner_radius(14)
            .inner_margin(Margin::same(22))
            .shadow(egui::Shadow {
                offset: [0, 24],
                blur: 64,
                spread: 0,
                color: egui::Color32::from_black_alpha(128),
            });
        let m = egui::Modal::new(egui::Id::unique("gpu lost"))
            .backdrop_color(egui::Color32::from_rgba_unmultiplied(8, 9, 10, 199))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (r, _) = ui.allocate_exact_size(vec2(20.0, 22.0), Sense::hover());
                    let r = Rect::from_min_size(r.min + vec2(0.0, 1.0), vec2(20.0, 20.0));
                    icon(ui.painter(), r, WARN, 1.75, AMBER);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let h = tr!("The {name} was lost", name = l.name);
                        ui.add(Label::new(RichText::new(h).font(semibold(16.0)).color(TEXT)).wrap());
                        let s = tr!("{when} · driver {driver}", when = when(l.at), driver = l.driver);
                        ui.add(Label::new(RichText::new(s).size(12.0).color(QUIET)).wrap());
                    });
                });
                ui.add_space(4.0);
                let s = match here {
                    true => tr!(
                        "It stopped answering while x5desk ran on it (a driver reset, a timeout, or the GPU went \
                         away), and x5desk had to close. x5desk runs on the {run} now.",
                        run
                    ),
                    false => tr!(
                        "It stopped answering while x5desk ran on it, and it is not here now (unplugged, or its \
                         driver did not load). x5desk runs on the {run} now.",
                        run
                    ),
                };
                ui.add(Label::new(RichText::new(s).size(13.0).color(TEXT)).wrap());
                ui.add_space(8.0);
                let again = match here {
                    true => tr!("Restarts x5desk on the {name}.", name = l.name),
                    false => t("It is not here now.").into(),
                };
                for (k, b, sub, on) in [
                    (Choice::Keep, "Keep using this one for now", t("Asks again at the next start.").into(), true),
                    (Choice::Always, "Always use this one", t("Picks it under GPU to use in Settings.").into(), true),
                    (Choice::Again, "Try the lost one again", again, here),
                ] {
                    ui.horizontal(|ui| {
                        if btn(ui, None, b, k == Choice::Keep, false, Some(214.0), on).clicked() {
                            c = Some(k)
                        }
                        let sub: String = sub;
                        ui.add(Label::new(RichText::new(sub).size(12.0).color(SECOND)).wrap());
                    });
                }
                if let Some(e) = &g.err {
                    ui.add(Label::new(RichText::new(e).size(12.0).color(DANGER)).wrap());
                }
            });
        if m.should_close() && c.is_none() {
            c = Some(Choice::Keep)
        }
        let Some(c) = c else { return false };
        match chosen(c, &mut self.p, &g.f, run) {
            Ok(()) => {
                g.chose = Some(c);
                c == Choice::Again
            }
            Err(e) => {
                eprintln!("x5desk: the lost GPU's marker: {e}");
                g.err = Some(e);
                false
            }
        }
    }

    /// AI agents: what x5desk mcp is, the tiers, the folders, the command that adds it. Its rect and that of the part
    /// from the agent folder on.
    fn agents(&mut self, ui: &mut Ui) -> [Rect; 2] {
        let mut add = Rect::NOTHING;
        let r = card(ui, "AI agents", |ui| {
            viewer::text(
                ui,
                "x5desk mcp is an MCP server. Through it an agent such as Claude Code lists and downloads the album, \
                 renders stills and runs exports, as far as the tiers here allow. It runs apart from this window; its \
                 jobs show in Activity.",
                13.0,
                SECOND,
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for (k, name, sub) in TIERS {
                    rule(ui);
                    // its name over what it lets agents do, its switch at the right
                    let hit = ui.horizontal(|ui| {
                        let w = ui.available_width() - 36.0 - 12.0;
                        ui.vertical(|ui| {
                            ui.set_width(w);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new(t(name)).font(medium(13.0)).color(TEXT));
                            ui.add(
                                Label::new(RichText::new(t(sub)).size(12.0).color(QUIET)).wrap(),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let tip = t("x5desk mcp enable and disable set the same");
                            let r = viewer::switch(ui, self.mcp.on.has(k), true, name);
                            r.on_hover_text(tip).clicked()
                        })
                        .inner
                    });
                    if hit.inner {
                        self.mcp.flip(k)
                    }
                }
                if let Some(e) = &self.mcp.err {
                    ui.add(Label::new(RichText::new(e).size(12.0).color(DANGER)).wrap());
                }
            });
            note(
                ui,
                "A server running now picks a change up within 2 s; an agent's own command line can only narrow \
                 these (--tiers).",
            );
            let top = ui.cursor().top();
            rule(ui);
            let a = self.agent.as_deref().map_or(t("none").into(), sheet::tilde);
            let read = t(
                "The agent folder, the download folder and mounted cards; more with --allow-dir on the server's \
                 command line",
            );
            dl(
                ui,
                &[
                    (t("Agent folder"), a, true),
                    (t("Agents read"), read.into(), false),
                ],
            );
            rule(ui);
            field(ui, |ui| {
                ui.label(RichText::new(t("Add x5desk to an agent")).font(semibold(13.0)));
                match &self.add {
                    Ok(c) => {
                        let done = self
                            .copied
                            .is_some_and(|c| c.elapsed() < Duration::from_secs(2));
                        if boxed(ui, c, if done { "Copied" } else { "Copy" }) {
                            ui.ctx().copy_text(c.clone());
                            self.copied = Some(Instant::now());
                            ui.ctx().request_repaint_after(Duration::from_secs(2));
                        }
                        note(
                            ui,
                            "The Claude Code command for this x5desk; x5desk mcp --print-config prints it and Claude \
                             Desktop's entry.",
                        );
                    }
                    Err(e) => {
                        ui.add(Label::new(RichText::new(e).size(12.0).color(SECOND)).wrap());
                    }
                }
            });
            add = Rect::from_x_y_ranges(ui.min_rect().x_range(), top..=ui.min_rect().bottom());
        });
        [r, add]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saved and read back; a new file gets an id of its own, kept across loads; unknown lines are skipped. The
    /// language: none (System) until picked, a tag of `l10n::LOCALES` after, an unknown one System again; under a
    /// test hook the source unless one is picked.
    #[test]
    fn persist() {
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = d.join("settings");
        let mut p = Prefs::load(Some(f.clone()));
        assert_eq!(
            (p.preset(), p.audio.as_ref(), p.cache, p.lang),
            (None, None, album::CAP, None)
        );
        let id = p.id.clone();
        assert!(id.len() == 36 && id.as_bytes()[14] == b'4', "{id}");
        assert_ne!(id, Prefs::load(None).id);
        (p.preset, p.audio, p.cache, p.lang) = (
            Some("flat1080".into()),
            Some("alsa:pipewire".into()),
            500_000_000,
            l10n::find("en-GB"),
        );
        p.save();
        std::fs::write(&f, std::fs::read_to_string(&f).unwrap() + "colour=blue\n").unwrap();
        let q = Prefs::load(Some(f.clone()));
        assert_eq!(q, p);
        assert_eq!(q.preset(), Some(4));
        assert!(
            std::fs::read_to_string(&f)
                .unwrap()
                .contains("\nlang=en-GB\n")
        );
        std::fs::write(&f, std::fs::read_to_string(&f).unwrap() + "lang=xx-YY\n").unwrap();
        assert_eq!(Prefs::load(Some(f.clone())).lang, None);
        // a test hook's: the one picked, else the source, never the system's
        let h = Prefs::hook(None);
        assert_eq!((h.locale(), Prefs { lang: p.lang, ..h }.locale()), (0, 1));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A fresh directory for a prefs file: `<X5_FIXTURES or the temp dir>/x5desk-<n>-<pid>`.
    fn tmp(n: &str) -> PathBuf {
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// What the Export sheet and the editor's sound settings remember goes through the prefs lines and back bit for
    /// bit (Debug prints each float's shortest text that reads back to it: −0 and 0.1 + 0.2 included): every setting
    /// off its default, a custom set and one still a preset's. The stabilisation is no line: each clip brings its own.
    #[test]
    fn remembered() {
        let d = tmp("remembered");
        let f = d.join("settings");
        let mut p = Prefs::load(Some(f.clone()));
        let mut x = Set::default();
        x.apply(4);
        let mut x = Set {
            preset: None,
            w: 2560,
            h: 1440,
            mbps: 17.3,
            qp: Some(31),
            fps: Some((30000, 1001)),
            raft: false,
            colour: false,
            look: Some(fx::Look::TealOrange),
            amt: 0.1 + 0.2,
            faces: true,
            plates: true,
            denoise: Some(1.0 / 3.0),
            wind: Some(0.35),
            jq: 77,
            nr: 1e-7,
            bg: export::Bg::Image,
            bgc: [1, 2, 250],
            bgr: 2.75,
            bgi: Some(export::still(Path::new("/media/disk/stills/beach 1.jpg"))),
            ..x
        };
        let mut n = 1.0f32;
        for v in doc::adj(&mut x.adj) {
            n *= -0.7;
            *v = n;
        }
        x.adj.exposure = -0.0;
        let mut y = Set::default();
        y.apply(2);
        (y.look, y.nr, y.bg) = (Some(fx::Look::Mono), 0.0, export::Bg::Blur);
        for (k, ed, dest) in [
            (x, (Some(0.1), None), Some("/media/disk/x5 exports".into())),
            (y, (None, Some(1.0)), None),
        ] {
            (p.exp, p.ed, p.dest) = (Some(k), ed, dest);
            p.save();
            let q = Prefs::load(Some(f.clone()));
            assert_eq!(format!("{q:?}"), format!("{p:?}"));
            assert_eq!(q, p);
        }
        let s = std::fs::read_to_string(&f).unwrap();
        println!("{s}");
        assert!(
            s.contains("export.preset=pano8k\n") && !s.contains("stab") && !s.contains("smooth")
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A missing or unreadable remembered setting takes its default alone, the others are read; a preset whose format
    /// the lines changed is custom settings, one whose format they keep stays that preset.
    #[test]
    fn remembered_partial() {
        let d = tmp("partial");
        let f = d.join("settings");
        let t = "id=0\nexport.preset=pano4k\nexport.w=wide\nexport.codec=H266\nexport.mbps=NaN\nexport.look=Sepia\n\
                 export.fps=30/0\nexport.wind=0.4\nexport.denoise=\nexport.jq=300\nexport.raft=false\n\
                 export.exposure=0.5\nexport.qp=none\neditor.wind=loud\neditor.denoise=0.6\n";
        std::fs::write(&f, t).unwrap();
        let p = Prefs::load(Some(f.clone()));
        let mut x = Set {
            preset: None,
            wind: Some(0.4),
            raft: false,
            ..Set::default()
        };
        x.adj.exposure = 0.5;
        assert_eq!((p.exp, p.ed), (Some(x), (None, Some(0.6))));
        let t = (t.replace("w=wide", "w=3840\nexport.h=1920\nexport.deep=false"))
            .replace("mbps=NaN", "mbps=60");
        std::fs::write(&f, t).unwrap();
        let k = Prefs::load(Some(f.clone())).exp.unwrap();
        assert_eq!(
            (k.preset, k.w, k.mbps, k.wind),
            (Some(1), 3840, 60.0, Some(0.4))
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A file from before (the default preset, the output, the cache's limit, the id) reads as it did: nothing
    /// remembered, the Export sheet at start the defaults in the default preset's format; saving it writes no
    /// Export sheet lines.
    #[test]
    fn old_file() {
        let d = tmp("old");
        let f = d.join("settings");
        let id = "0d6c2f1e-58a4-4b7c-9f3e-2a1b5c6d7e8f";
        let t = format!("preset=flat4k\naudio=alsa:pipewire\ncache=500000000\nid={id}\n");
        std::fs::write(&f, &t).unwrap();
        let p = Prefs::load(Some(f.clone()));
        assert_eq!(
            (p.preset(), p.audio.as_deref(), p.cache, p.id.as_str()),
            (Some(5), Some("alsa:pipewire"), 500_000_000, id)
        );
        assert_eq!((p.exp, p.ed), (None, (None, None)));
        let mut x = Set::default();
        x.apply(5);
        assert_eq!(p.set(), x);
        p.save();
        let s = std::fs::read_to_string(&f).unwrap();
        assert!(s.starts_with(&t) && !s.contains("export."), "{s}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The GPU to use: none (Automatic) until picked, then the adapter's name in a `gpu` line, read back; at the next
    /// start ([`pick`]) its index among the adapters listed, preferred (Automatic when its device doesn't open),
    /// `--gpu` over it (the adapters not even listed; not preferred: that one alone), Automatic when none is picked,
    /// the file is missing or the adapter picked is not here.
    #[test]
    fn gpu_pick() {
        let d = tmp("gpu");
        let f = d.join("settings");
        let mut p = Prefs::load(Some(f.clone()));
        assert_eq!(p.gpu, None);
        let names = || -> Vec<String> {
            [
                "NVIDIA GeForce RTX 4090",
                "AMD Radeon 8060S Graphics (RADV GFX1151)",
            ]
            .map(String::from)
            .into()
        };
        assert_eq!(pick(None, Some(&f), names), None, "Automatic");
        assert!(!std::fs::read_to_string(&f).unwrap().contains("gpu="));
        p.gpu = Some(names()[1].clone());
        p.save();
        let s = std::fs::read_to_string(&f).unwrap();
        assert!(
            s.contains("\ngpu=AMD Radeon 8060S Graphics (RADV GFX1151)\n"),
            "{s}"
        );
        assert_eq!(Prefs::load(Some(f.clone())), p);
        // the pick preferred: Automatic after it when its device doesn't open; --gpu's alone
        assert_eq!(pick(None, Some(&f), names), Some(("1".into(), true)));
        let none = || -> Vec<String> { panic!("listed the adapters under --gpu") };
        assert_eq!(
            pick(Some("4090".into()), Some(&f), none),
            Some(("4090".into(), false))
        );
        // a name in part is no pick: the adapter picked, exactly
        assert_eq!(
            pick(None, Some(&f), || vec!["AMD Radeon 8060S Graphics".into()]),
            None
        );
        assert_eq!(pick(None, Some(&d.join("missing")), names), None);
        assert_eq!(pick(None, None, names), None);
        p.gpu = None;
        p.save();
        assert!(!std::fs::read_to_string(&f).unwrap().contains("gpu="));
        std::fs::write(&f, std::fs::read_to_string(&f).unwrap() + "gpu=\n").unwrap();
        assert_eq!(Prefs::load(Some(f.clone())).gpu, None);
        assert_eq!(pick(None, Some(&f), names), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The lost GPU alert's choices: Keep changes nothing, the marker stays; Always makes the GPU running now the GPU
    /// to use (saved, read back as the next start's pick) and clears the marker; Again clears it alone (x5desk then
    /// starts again: `main::again`). A marker gone already is no error; one that can't go is, and stays.
    #[test]
    fn lost_choices() {
        let d = tmp("lost");
        let (f, m) = (d.join("settings"), d.join("gpu-lost"));
        let run = "AMD Radeon 8060S Graphics (RADV GFX1151)";
        let mut p = Prefs::load(Some(f.clone()));
        let s0 = std::fs::read_to_string(&f).unwrap();
        for (c, gpu, left) in [
            (Choice::Keep, None, true),
            (Choice::Again, None, false),
            (Choice::Always, Some(run), false),
        ] {
            std::fs::write(&m, "name=NVIDIA GeForce RTX 4090\n").unwrap();
            assert_eq!(chosen(c, &mut p, &m, run), Ok(()), "{c:?}");
            assert_eq!((p.gpu.as_deref(), m.exists()), (gpu, left), "{c:?}");
        }
        assert_eq!(picked(Some(&f)).as_deref(), Some(run));
        assert_eq!(Prefs::load(Some(f.clone())).gpu.as_deref(), Some(run));
        let s = std::fs::read_to_string(&f).unwrap();
        assert!(
            s.contains(&format!("\ngpu={run}\n")) && !s0.contains("gpu="),
            "{s}"
        );
        assert_eq!(chosen(Choice::Again, &mut p, &m, run), Ok(()), "no marker");
        std::fs::create_dir_all(m.join("x")).unwrap();
        let e = chosen(Choice::Again, &mut p, &m, run).unwrap_err();
        assert!(e.starts_with(&m.display().to_string()) && m.exists(), "{e}");
        assert_eq!(Choice::parse("always"), Some(Choice::Always));
        assert_eq!(Choice::parse("sometimes"), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// AI agents' tiers: read from the tiers file with mcp's reader (none when it is missing or its line doesn't
    /// parse), a switch writing the set whole through mcp's `enable_at` (its other lines kept, a bad line replaced),
    /// a change from elsewhere (`x5desk mcp enable`) picked up; without a file only on the page.
    #[test]
    fn tiers() {
        let d = tmp("tiers");
        let f = d.join("x5desk").join("mcp");
        let mut m = Mcp::new(Some(f.clone()));
        assert_eq!(m.on, Tiers::NONE);
        m.flip(Tier::Read);
        m.flip(Tier::Local);
        assert_eq!(m.on.to_string(), "read,local");
        assert_eq!(config::load(&f), m.on);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "tiers = read,local\n");
        m.flip(Tier::Read);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "tiers = local\n");
        // a file that doesn't parse: nothing on; a switch writes the line anew, the others stay
        std::fs::write(&f, "id = keep\ntiers = read,all\n").unwrap();
        let mut m = Mcp::new(Some(f.clone()));
        assert_eq!(m.on, Tiers::NONE);
        m.flip(Tier::Camera);
        let s = std::fs::read_to_string(&f).unwrap();
        assert_eq!(
            (config::parse(&s), config::get(&s, "id")),
            (m.on, Some("keep"))
        );
        assert_eq!(m.on.to_string(), "camera");
        // `x5desk mcp enable`'s write
        config::enable_at(&f, Tiers::parse("read,delete").unwrap()).unwrap();
        m.poll();
        assert_eq!(m.on.to_string(), "read,delete");
        config::enable_at(&f, Tiers::NONE).unwrap();
        m.poll();
        assert_eq!(m.on, Tiers::NONE);
        let mut n = Mcp::new(None);
        n.flip(Tier::Untested);
        assert_eq!((n.on.to_string(), n.err), ("untested".into(), None));
        // an unwritable place: the error, the set as it was
        let mut b = Mcp::new(Some(d.join("settings-file").join("mcp")));
        std::fs::write(d.join("settings-file"), "").unwrap();
        b.flip(Tier::Read);
        assert_eq!(b.on, Tiers::NONE);
        assert!(
            b.err.as_ref().is_some_and(|e| e.contains("settings-file")),
            "{:?}",
            b.err
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The Export sheet at start: the defaults; in the default preset's format when one is picked; the remembered
    /// settings when there are any, whatever the default preset (picking one gives them its format:
    /// `export::tests::kept`).
    #[test]
    fn default_preset() {
        let mut p = Prefs::load(None);
        assert_eq!(p.set(), Set::default());
        p.preset = Some("vert1080".into());
        let mut x = Set::default();
        x.apply(6);
        assert_eq!(p.set(), x);
        let k = Set {
            look: Some(fx::Look::Film),
            ..Set::default()
        };
        p.exp = Some(k);
        assert_eq!(p.set(), k);
    }

    /// The output device, looked up off the UI thread: every listed id as the page stores it finds that device
    /// (cpal's `device_by_id` took ALSA's `sysdefault:CARD=x` and `usbstream:CARD=x` for other ids and played on the
    /// default), an unknown one gives the default, and of two picks in a row the later wins whichever lookup ends
    /// first.
    #[test]
    fn out() {
        // not AUDIO: other tests play on it
        static O: Out = Out::new(media::audio::device);
        let h = cpal::default_host();
        let id = |d: Option<cpal::Device>| Some(d?.id().ok()?.to_string());
        let outs: Vec<String> = (h.output_devices().into_iter().flatten())
            .filter_map(|d| id(Some(d)))
            .collect();
        let t0 = std::time::Instant::now();
        let bad: Vec<&String> = (outs.iter())
            .filter(|i| {
                O.pick(Some(i.to_string()));
                id(O.get()).as_ref() != Some(i)
            })
            .collect();
        println!(
            "{} output devices, {:.1} ms a lookup; found as another: {bad:?}",
            outs.len(),
            t0.elapsed().as_secs_f64() * 1e3 / outs.len().max(1) as f64
        );
        assert!(bad.is_empty());
        if let [.., a, b] = &outs[..] {
            O.pick(Some(a.clone()));
            O.pick(Some(b.clone()));
            assert_eq!(id(O.get()).as_ref(), Some(b));
        }
        O.pick(Some("alsa:no such device".into()));
        assert_eq!(id(O.get()), id(h.default_output_device()));
    }

    /// A lookup that panics still counts as done: `get` gives the system default instead of waiting for good (every
    /// file opened after it would hang), and the next pick is looked up as usual.
    #[test]
    fn out_panic() {
        static O: Out = Out::new(|i| match i {
            Some("panic") => panic!("a lookup that panics (this test)"),
            i => media::audio::device(i),
        });
        let id = |d: Option<cpal::Device>| Some(d?.id().ok()?.to_string());
        let def = id(cpal::default_host().default_output_device());
        let get = || {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || tx.send(id(O.get())));
            rx.recv_timeout(std::time::Duration::from_secs(10))
        };
        O.pick(Some("panic".into()));
        assert_eq!(get(), Ok(def.clone()), "waits for the lookup that panicked");
        O.pick(None);
        assert_eq!(get(), Ok(def));
    }

    /// macOS: a picked device that was not there at its pick, or whose kept device now names another one or none
    /// (CoreAudio's ids last while a device is connected), is looked up again at the next `get` and kept: one back
    /// under a new id plays there again.
    #[cfg(target_os = "macos")]
    #[test]
    fn out_again() {
        static O: Out = Out::new(media::audio::device);
        let id = |d: &cpal::Device| d.id().unwrap().to_string();
        let outs: Vec<cpal::Device> =
            (cpal::default_host().output_devices().into_iter().flatten()).collect();
        let Some(a) = outs.first() else {
            eprintln!("no output device: skipped");
            return;
        };
        let kept = || O.m.lock().unwrap().1.as_ref().map(id);
        *O.m.lock().unwrap() = (Some(id(a)), None, 1, 1);
        let t0 = std::time::Instant::now();
        let got = O.get().as_ref().map(id);
        let (ms, n) = (t0.elapsed().as_secs_f64() * 1e3, outs.len());
        println!("{n} output devices; {ms:.2} ms to look one up again");
        assert_eq!(got, Some(id(a)), "not there at the pick");
        assert_eq!(kept(), Some(id(a)));
        if let Some(b) = outs.get(1) {
            O.m.lock().unwrap().1 = Some(b.clone());
            let got = O.get().as_ref().map(id);
            assert_eq!(got, Some(id(a)), "kept as another device");
            assert_eq!(kept(), Some(id(a)));
        }
    }

    /// The page reads and trims the thumbnail cache on a thread of its own: its first frame (pass 1 here, which the
    /// page took for a continuation and never measured) has no number yet, the usage follows, Clear's request (limit
    /// 0) empties the cache; a test hook's prefs have no cache.
    #[test]
    fn cache_thread() {
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-thumbs-{}", std::process::id()));
        let t = d.join("thumbs");
        std::fs::create_dir_all(&t).unwrap();
        for i in 0..3 {
            std::fs::write(t.join(format!("{i:016x}")), [0u8; 100]).unwrap();
        }
        let g = std::sync::Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        // one pass per frame: a second one (the grids' first layout) would take the thread's answer in the same frame
        ctx.options_mut(|o| o.max_passes = 1.try_into().unwrap());
        let p = Prefs::load(None);
        assert!(p.thumbs().dir().is_none());
        let mut cam = Cam::new(
            &ctx,
            None,
            &[],
            false,
            None,
            false,
            &p,
            None,
            (crate::bt::sim(false), vec![]),
            false,
        );
        let mut exp = export::Exp::new(&g, &cx, &ctx, Some(d.join("out")), false);
        let mut s = Settings::new(&g, p, None, None, None);
        s.cache = album::Cache::at(Some(t.clone()));
        let mut n = 0;
        let mut frame = |s: &mut Settings| {
            n += 1;
            let mut o = ctx.run_ui(Default::default(), |ui| s.ui(ui, n, &mut cam, &mut exp));
            // no renderer takes them
            o.textures_delta.clear();
            s.usage
        };
        type F<'a> = dyn FnMut(&mut Settings) -> Option<Usage> + 'a;
        let until = |s: &mut Settings, f: &mut F, u| {
            let t0 = std::time::Instant::now();
            while f(s) != Some(u) {
                assert!(t0.elapsed().as_secs() < 10, "{:?}", s.usage);
                thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        assert_eq!(frame(&mut s), None, "the UI thread read the cache");
        until(&mut s, &mut frame, (3, 300));
        s.disk(&egui::Context::default(), Some(0));
        until(&mut s, &mut frame, (0, 0));
        assert_eq!(std::fs::read_dir(&t).unwrap().count(), 0);
        drop((s, frame));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Graphics' decode checks row: none where decodes aren't checked (RADV); where they are (NVIDIA), pictures
    /// `Decoder::fake` marks unfinished are redone, and the device's count over two decoders, one gone already, rises
    /// by the pictures they recovered, which the row says.
    #[cfg(target_os = "linux")]
    #[test]
    fn decode_checks() {
        use std::sync::atomic::Ordering::Relaxed;
        use video::{Codec, Decoder, check};
        let g = Gpu::new().unwrap();
        let s = Settings::new(&g, Prefs::load(None), None, None, None);
        let row = || checks(&s.checks);
        if !g.checks.on {
            println!("{}: decodes not checked, no row", g.adapter.get_info().name);
            return assert_eq!(row(), None);
        }
        let (side, mut sum) = (256, 0);
        assert_eq!(
            row().as_deref(),
            Some("0 pictures recovered, 0 could not be decoded")
        );
        for _ in 0..2 {
            let mut d =
                Decoder::new(&g, Codec::H264, &check::sets(side, true), side, side).unwrap();
            assert!([1, 2, 4].iter().all(|&f| d.fake(f, false)));
            for k in 0..3 {
                for au in [check::flat(side, k, 128), check::skip(side, 1)] {
                    let f = d.decode(&g, &[&au]).unwrap();
                    d.release(&g, f);
                }
            }
            let t0 = std::time::Instant::now();
            while d.ready() < d.frame {
                assert!(
                    t0.elapsed().as_secs() < 10,
                    "{} of {} ready",
                    d.ready(),
                    d.frame
                );
                thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(
                d.redone() >= 3 && d.failed() == 0,
                "{} redone, {} failed",
                d.redone(),
                d.failed()
            );
            sum += d.redone();
        }
        let r = row().unwrap();
        println!("{sum} redone: {r}");
        assert_eq!(g.checks.redone.load(Relaxed), sum);
        assert!(
            r.starts_with(&format!("{sum} pictures recovered (redone from ")),
            "{r}"
        );
        assert!(r.ends_with(", 0 could not be decoded"), "{r}");
    }
}

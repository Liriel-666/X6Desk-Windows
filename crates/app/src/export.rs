//! Exports (PLAN.md milestone 5, groups 7, 8, 15): the Export sheet ([`sheet`]) over the screen an "Export…" came
//! from makes a job, run one after another on the export thread and listed in Activity ([`activity`]). Jobs come from
//! the player or the library, an editor timeline, an Effects pass. A video job is a one-clip editor timeline (crate
//! edit) that crate export renders:
//! 360 or the player's view, H.265 8 / 10-bit or H.264 at a bitrate or a constant QP, the source's or another frame
//! rate, RAFT or template seam, colour matching, stabilisation, a look and adjustments (crate fx). A frame grab is the
//! same job into a JPEG (GPano for 360). Privacy blur: a pass first finds the faces and licence plates on the clip
//! stitched level, as the export stitches it if that is level (crate track: YuNet on `face_tiles`, the plate detector
//! on crops around YOLOX's vehicles; each linked over frames by a `Hide` of its own, turned into the export's frame),
//! then the job's effect hook blurs their regions:
//! `track::Blur` in a 360 frame, [`Blur`] in a flat view (an editor timeline: a pass per clip over its
//! source span, each output frame blurred with its clip's regions in its view). The pass ([`privacy_pass`]) is the
//! agents' too: their lanes run it from `Job::pre`, the models held per searched frame ([`Hold`]), the screen's for
//! the whole pass. Photos (the camera's equirect JPEGs)
//! render here too: the view through the preview, the effects, the blur, a JPEG. A tracking or auto framing follow
//! view (`Spec::follow`) turns a flat output onto the subject, the run's directions turned into the frame the export
//! stitches in; an Effects job ([`Lab`]) brings its effect's hook maker, run on the export thread for the output's
//! frame size and format.

use crate::{
    clip, gyro,
    l10n::t,
    photo,
    player::{Eye, Look},
};
use eframe::egui;
use glam::{Mat3, Quat, Vec2, Vec3};
// `free`: neither the file nor its `.part` (a job's, in this process or another) is there, not even a dangling link
use media::{
    mp4::{self, Mp4},
    part::free,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::Instant,
};
use stitch::{Ctx, Mode, Preview, View};
use video::{Codec, Gpu, Rate};

// the agents' render engine (`x5desk mcp`): the sheet's tables and jobs on lanes of its own
mod activity;
pub mod agent;
pub(crate) use activity::reveal;
pub(crate) mod sheet;

const CANCELLED: &str = "cancelled";
/// Face detection: YuNet score (privacy takes the faces it is less sure of too), every few frames (`Hide` bridges
/// them), on an equirect this wide (the face tiles' resolution, crate track).
const MIN: f32 = 0.5;
const STEP: usize = 3;
const FACES_W: u32 = 3072;
/// Plate detection: the plate detector's score (what carries a track on; `Hide::plates` hides the tracks it is sure
/// of), on an equirect this wide (the lenses' own resolution: a plate is a few pixels wide), faces then on it too.
const PMIN: f32 = 0.1;
pub(crate) const PLATES_W: u32 = 7680;

/// What a job is made from: the player's or the library's file and how it shows it.
#[derive(Clone, Debug)]
pub struct Spec {
    /// main files in lens order (one with both lenses on the X5), or the photo
    pub files: Vec<PathBuf>,
    pub photo: bool,
    /// clip length, the frame shown (s)
    pub dur: f64,
    pub t: f64,
    pub view: View,
    /// the Viewer's lens preset (or the whole sphere) `view` is in
    pub eye: Eye,
    pub stab: gyro::Mode,
    pub smooth: f64,
    /// a flat output follows this tracked subject or auto framing instead of `view`'s direction
    pub follow: Option<Arc<crate::ai::Track>>,
    /// the player previews the face or plate blur: the export starts with it on
    pub faces: bool,
    pub plates: bool,
}

impl Spec {
    /// A library entry not open in the player: the recording's main files, the default view, horizon lock.
    pub fn of(p: &Path) -> Result<Spec, String> {
        let (files, photo, dur) = if photo::is(p) {
            (vec![p.to_path_buf()], true, 0.0)
        } else {
            let w = crate::library::pair(p);
            if w.main.is_empty() {
                return Err(tr!(
                    "{file}: no full-resolution file to export",
                    file = p.display()
                ));
            }
            let d = probe(&w.main[0])?.1;
            (w.main, false, d)
        };
        Ok(Spec {
            files,
            photo,
            dur,
            t: 0.0,
            view: Eye::default().view(),
            eye: Eye::default(),
            stab: Some(stab::Lock::Horizon),
            smooth: gyro::SMOOTH,
            follow: None,
            faces: false,
            plates: false,
        })
    }

    fn name(&self) -> String {
        let n = |p: &PathBuf| {
            p.file_name()
                .map_or(String::new(), |n| n.to_string_lossy().into())
        };
        self.files.iter().map(n).collect::<Vec<_>>().join(" + ")
    }
}

/// `x` with `<preset key>[:<look>][:faces][:plates][:noraft][:qp=<n>][:mbps=<n>][:wind=<s>][:denoise=<s>]
/// [:bg=off|color|image|blur][:bgc=<rrggbb>][:bgr=<%>][:bgi=<file>]` (a look by its name's first word, any case: vivid,
/// warm, cool, film, black, teal; wind filter and denoise strengths 0 to 1, 0 off; the background behind a followed
/// subject, its colour, blur radius in % of the frame's height and still, a path without a colon).
pub(crate) fn parse(mut x: Set, tok: &str) -> Result<Set, String> {
    let mut w = tok.split(':');
    let k = w.next().unwrap_or("");
    x.apply((PRESETS.iter().position(|p| p.0 == k)).ok_or_else(|| format!("no preset {k}"))?);
    for o in w {
        match o {
            "faces" => x.faces = true,
            "plates" => x.plates = true,
            "noraft" => x.raft = false,
            _ if o.starts_with("qp=") => {
                x.qp = Some(o[3..].parse().map_err(|_| format!("bad {o}"))?)
            }
            _ if o.starts_with("mbps=") => {
                x.mbps = o[5..].parse().map_err(|_| format!("bad {o}"))?
            }
            _ if o.starts_with("bg=") => {
                x.bg = match &o[3..] {
                    "off" => Bg::Off,
                    "color" => Bg::Color,
                    "image" => Bg::Image,
                    "blur" => Bg::Blur,
                    _ => return Err(format!("bad {o}")),
                }
            }
            _ if o.starts_with("bgc=") => x.bgc = rgb(&o[4..]).ok_or_else(|| format!("bad {o}"))?,
            _ if o.starts_with("bgr=") => {
                x.bgr = (o[4..].parse().ok())
                    .filter(|r| (BGR[0]..=BGR[1]).contains(r))
                    .ok_or_else(|| format!("bad {o}"))?
            }
            _ if o.starts_with("bgi=") => x.bgi = Some(still(Path::new(&o[4..]))),
            _ if o.starts_with("denoise=") || o.starts_with("wind=") => {
                let (k, v) = o.split_once('=').unwrap();
                let s: f32 = v.parse().map_err(|_| format!("bad {o}"))?;
                if !(0.0..=1.0).contains(&s) {
                    return Err(format!("bad {o}"));
                }
                *if k == "wind" {
                    &mut x.wind
                } else {
                    &mut x.denoise
                } = (s > 0.0).then_some(s)
            }
            _ => {
                x.look = Some(
                    (fx::Look::ALL.into_iter())
                        .find(|l| l.name().split(' ').next().unwrap().eq_ignore_ascii_case(o))
                        .ok_or_else(|| format!("no look {o}"))?,
                )
            }
        }
    }
    Ok(x)
}

/// `rrggbb` (hex) as sRGB.
pub(crate) fn rgb(s: &str) -> Option<[u8; 3]> {
    let v = (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok())??;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// The blur radius's range, % of the frame's height (σ: 0.25 % softens, 5 % leaves shapes only).
pub const BGR: [f32; 2] = [0.25, 5.0];

/// The source's frame rate (first video track: timescale over the first frame's duration) and length (s).
pub(crate) fn probe(p: &Path) -> Result<(edit::Rate, f64), String> {
    let m = Mp4::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let t = (m.tracks.iter())
        .find(|t| matches!(t.codec, mp4::Codec::Hevc { .. } | mp4::Codec::Avc { .. }))
        .ok_or_else(|| tr!("{file}: no video track", file = p.display()))?;
    match (t.samples.first(), t.samples.last()) {
        (Some(a), Some(b)) if a.dur > 0 => Ok((
            edit::Rate {
                num: t.timescale,
                den: a.dur,
            },
            (b.pts + b.dur as i64 + t.shift(m.timescale)) as f64 / t.timescale as f64,
        )),
        _ => Err(tr!("{file}: empty video track", file = p.display())),
    }
}

/// Presets: key (test hook, file names), name, 360, size, codec, 10-bit, Mbit/s.
#[rustfmt::skip]
pub const PRESETS: [(&str, &str, bool, [u32; 2], Codec, bool, f32); 7] = [
    ("pano57",    "360 5.7K HEVC 10-bit",       true,  [5760, 2880], Codec::H265, true,  120.0),
    ("pano4k",    "360 4K HEVC",                true,  [3840, 1920], Codec::H265, false, 60.0),
    ("pano8k",    "360 8K HEVC 10-bit",         true,  [7680, 3840], Codec::H265, true,  200.0),
    ("pano4k264", "360 4K H.264",               true,  [3840, 1920], Codec::H264, false, 60.0),
    ("flat1080",  "Flat 1080p H.264",           false, [1920, 1080], Codec::H264, false, 20.0),
    ("flat4k",    "Flat 4K HEVC",               false, [3840, 2160], Codec::H265, false, 50.0),
    ("vert1080",  "Vertical 1080 × 1920 H.264", false, [1080, 1920], Codec::H264, false, 20.0),
];
/// 360 widths (photos also at the camera's 11904) and flat sizes.
const PANO: [u32; 4] = [3840, 5760, 7680, 11904];
const FLAT: [[u32; 2]; 6] = [
    [1280, 720],
    [1920, 1080],
    [2560, 1440],
    [3840, 2160],
    [1080, 1920],
    [1080, 1080],
];
/// Output frame rates; None: the source's.
const FPS: [(Option<(u32, u32)>, &str); 6] = [
    (None, "Source"),
    (Some((24, 1)), "24"),
    (Some((25, 1)), "25"),
    (Some((30000, 1001)), "29.97"),
    (Some((30, 1)), "30"),
    (Some((60, 1)), "60"),
];
/// H.264 and H.265 encode up to these sizes (RADV).
const H264_MAX: u32 = 4096;
const H265_MAX: u32 = 8192;
/// The exports' AAC, bit/s.
const ABR: u32 = 192_000;
/// Grabs' noise reduction (`Set::nr`): on night footage +0.9…1.7 dB against a temporal mean, edges 92–98 % kept;
/// daylight measures below `fx::Nlm`'s knee and stays bit-identical (TODO.md "Frame grab denoise")
pub(crate) const NR: f32 = 0.5;

/// Export settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Set {
    /// the preset these came from, while unchanged
    pub preset: Option<usize>,
    /// 360 equirect `w` × `w / 2`, else a flat view `w` × `h`
    pub pano: bool,
    pub w: u32,
    pub h: u32,
    pub codec: Codec,
    pub deep: bool,
    /// CBR Mbit/s, or a constant QP
    pub mbps: f32,
    pub qp: Option<u8>,
    pub fps: Option<(u32, u32)>,
    pub raft: bool,
    pub colour: bool,
    pub stab: gyro::Mode,
    pub smooth: f64,
    pub look: Option<fx::Look>,
    pub amt: f32,
    pub adj: fx::Params,
    pub faces: bool,
    pub plates: bool,
    /// RNNoise strength on a video's audio (`export::Edit::denoise`, the editor's); None: off (with `wind` off too, the
    /// source's AAC copied, 360° audio mixed to stereo: `export::copied`). An editor timeline brings its own.
    pub denoise: Option<f32>,
    /// Wind filter strength on a video's audio, before RNNoise (`export::Edit::wind`, the editor's); None: off. An
    /// editor timeline brings its own.
    pub wind: Option<f32>,
    /// JPEG quality of grabs and photos
    pub jq: u8,
    /// noise reduction of grabs (`fx::Nlm` strength, 0: off): scaled to the frame's noise, daylight stays untouched
    pub nr: f32,
    /// what replaces the background behind the followed subject in a flat export ([`back`]: where it is offered)
    pub bg: Bg,
    /// its colour (sRGB), blur radius (the Gaussian's σ, % of the frame's height: the same look at every size), still
    /// (interned by [`still`], so that the settings stay `Copy`)
    pub bgc: [u8; 3],
    pub bgr: f32,
    pub bgi: Option<&'static Path>,
}

/// What replaces the background behind the followed subject (`effects::Matte`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bg {
    Off,
    Color,
    Image,
    Blur,
}

/// The default background colour: chroma-key green, keyed out again in any editor.
pub const BGC: [u8; 3] = [0, 177, 64];

/// `p` for [`Set::bgi`]: each path leaked once (a handful a session at most), so that the settings stay `Copy`.
pub(crate) fn still(p: &Path) -> &'static Path {
    static ALL: Mutex<Vec<&'static Path>> = Mutex::new(vec![]);
    let mut v = ALL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(q) = v.iter().find(|q| **q == p) {
        return q;
    }
    let q: &'static Path = Box::leak(p.to_path_buf().into_boxed_path());
    v.push(q);
    q
}

/// The background a job of `s` with `x` replaces: a flat video of a clip whose view follows a tracked subject; else
/// why not (None: it doesn't follow one, nothing to say).
pub(crate) fn offer(x: &Set, s: &Spec) -> Option<Result<(), &'static str>> {
    let f = s.follow.as_ref().filter(|_| !s.photo)?;
    Some(match () {
        _ if f.auto => {
            Err("Auto framing follows no one person: track a subject in the Viewer to keep them")
        }
        _ if x.pano => Err("Flat exports only: a 360 export keeps the whole sphere"),
        _ => Ok(()),
    })
}

/// The background a job of `s` with `x` puts behind the subject, if it does ([`offer`]).
pub(crate) fn back(x: &Set, s: &Spec) -> Option<Bg> {
    (x.bg != Bg::Off && offer(x, s) == Some(Ok(()))).then_some(x.bg)
}

impl Set {
    pub fn apply(&mut self, i: usize) {
        let (_, _, pano, [w, h], codec, deep, mbps) = PRESETS[i];
        (
            self.pano, self.w, self.h, self.codec, self.deep, self.mbps, self.qp,
        ) = (pano, w, h, codec, deep, mbps, None);
        self.preset = Some(i);
    }

    /// No preset once the output settings are not its own, as the screen leaves them when one is changed by hand
    /// (`parse`'s `qp=` keeps it: the preset names the file).
    pub fn settle(&mut self) {
        let mut y = *self;
        if let Some(i) = self.preset {
            y.apply(i)
        }
        self.preset = self.preset.filter(|_| y == *self);
    }

    fn size(&self) -> [u32; 2] {
        [self.w, if self.pano { self.w / 2 } else { self.h }]
    }

    /// The output frame rate: these settings', else the source's `src`.
    fn rate(&self, src: edit::Rate) -> edit::Rate {
        self.fps.map_or(src, |(num, den)| edit::Rate { num, den })
    }

    /// Why these cannot export `s` (a grab: one frame), if they cannot.
    fn check(&self, s: &Spec, grab: bool, range: [f64; 2]) -> Option<String> {
        let [w, h] = self.size();
        let video = !grab && !s.photo;
        if video && self.codec == Codec::H264 && w.max(h) > H264_MAX {
            return Some(tr!(
                "H.264 encodes up to {max} px: H.265 for {w} × {h}",
                max = H264_MAX,
                w,
                h
            ));
        }
        if video && w.max(h) > H265_MAX {
            return Some(tr!("Video encodes up to {max} px wide", max = H265_MAX));
        }
        if video && range[1] - range[0] < 0.01 {
            return Some(t("The range is empty.").into());
        }
        if !grab && back(self, s) == Some(Bg::Image) {
            return match self.bgi {
                None => Some(t("Choose a still for the background.").into()),
                Some(p) if !p.is_file() => Some(tr!(
                    "{file}: the background still is not there",
                    file = p.display()
                )),
                _ => None,
            };
        }
        None
    }
}

impl Default for Set {
    fn default() -> Set {
        let mut s = Set {
            preset: None,
            pano: true,
            w: 0,
            h: 0,
            codec: Codec::H265,
            deep: false,
            mbps: 0.0,
            qp: None,
            fps: None,
            raft: true,
            colour: true,
            stab: Some(stab::Lock::Horizon),
            smooth: gyro::SMOOTH,
            look: None,
            amt: 1.0,
            adj: fx::Params::default(),
            faces: false,
            plates: false,
            denoise: None,
            wind: None,
            jq: 92,
            nr: NR,
            bg: Bg::Off,
            bgc: BGC,
            bgr: 1.5,
            bgi: None,
        };
        s.apply(0);
        s
    }
}

/// `<stem>_<pre><tag>`, an output's name before its number and extension: a grab (`grab`: the frame's time, s) by its
/// time and kind (`360_<w>`, `flat_<w>x<h>`), else by the preset's key while unchanged, else by its kind.
pub(crate) fn stem_tag(stem: &str, x: &Set, grab: Option<f64>, pre: &str) -> String {
    let [w, h] = x.size();
    let kind = match x.pano {
        true => format!("360_{w}"),
        false => format!("flat_{w}x{h}"),
    };
    let tag = match (grab, x.preset) {
        (Some(t), _) => format!("{t:.2}s_{kind}"),
        (None, Some(i)) => PRESETS[i].0.to_string(),
        _ => kind,
    };
    format!("{stem}_{pre}{tag}")
}

/// What a job of `s` (a grab: the frame shown; an effect's by its `key`) with `x` is named before its number and
/// extension: `<source stem>_<pre><tag>` ([`stem_tag`]).
fn named(s: &Spec, x: &Set, grab: bool, lab: Option<&str>) -> String {
    let stem = s.files[0]
        .file_stem()
        .map_or("x5".into(), |n| n.to_string_lossy());
    let pre = match (lab, &s.follow) {
        (Some(k), _) => format!("{k}_"),
        (_, Some(f)) if !x.pano && f.auto => "autoframe_".into(),
        (_, Some(_)) if !x.pano => "follow_".into(),
        _ => String::new(),
    };
    // a photo by its kind alone: no time, no video preset
    match s.photo {
        true => stem_tag(&stem, &Set { preset: None, ..*x }, None, &pre),
        false => stem_tag(&stem, x, grab.then_some(s.t), &pre),
    }
}

/// ` · faces and plates blurred`, what of them a job blurs.
pub(crate) fn blurred(faces: bool, plates: bool) -> &'static str {
    t(match (faces, plates) {
        (true, true) => " · faces and plates blurred",
        (true, false) => " · faces blurred",
        (false, true) => " · license plates blurred",
        _ => "",
    })
}

/// ` · background blurred`, what a job puts behind the subject.
pub(crate) fn backed(b: Option<Bg>) -> &'static str {
    t(match b {
        Some(Bg::Color) => " · background in a color",
        Some(Bg::Image) => " · a still as background",
        Some(Bg::Blur) => " · background blurred",
        _ => "",
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum St {
    Queued,
    /// the worker has taken the job but has not reported frame progress yet
    Preparing,
    /// a pass before the frames (privacy, the forward view's analysis): frames done of all, what it finds
    Pass(usize, usize, &'static str),
    Run(export::Progress),
    /// the final progress, wall time (s)
    Done(export::Progress, f64),
    Failed(String),
    Cancelled,
}

/// A queued job: what it makes (the hook's log names it by `name`, Activity by `sub`), its state (the export thread
/// writes it), its cancel flag, a note (faces and plates found); what makes it again (Retry; none for an effect, whose
/// hook a run takes), its speed's key, whether its end was seen ([`Exp::tick`]).
pub struct Item {
    pub name: String,
    sub: String,
    pub path: PathBuf,
    st: Mutex<St>,
    note: Mutex<String>,
    stop: AtomicBool,
    again: Option<Again>,
    key: Option<Key>,
    seen: AtomicBool,
}

/// A job as queued, to queue it again: the source, settings, range, a grab, an editor timeline, the Save as name.
#[derive(Clone)]
struct Again {
    spec: Spec,
    set: Set,
    range: [f64; 2],
    grab: bool,
    ed: Option<Box<Tl>>,
    name: Option<String>,
}

/// What a video export's speed depends on: 360, size, codec, 10-bit, RAFT seam, face and plate blur, a timeline, a
/// background behind the subject.
type Key = (bool, [u32; 2], Codec, bool, bool, [bool; 2], bool, bool);

fn key(x: &Set, tl: bool, bg: bool) -> Key {
    let deep = x.deep && x.codec == Codec::H265;
    (
        x.pano,
        x.size(),
        x.codec,
        deep,
        x.raft,
        [x.faces, x.plates],
        tl,
        bg,
    )
}

impl Item {
    pub fn st(&self) -> St {
        self.st.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, s: St) {
        *self.st.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }

    fn note(&self) -> String {
        self.note.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn over(&self) -> bool {
        let s = self.st.lock().unwrap_or_else(|e| e.into_inner());
        matches!(*s, St::Done(..) | St::Failed(_) | St::Cancelled)
    }

    /// Test: a job in state `st` that makes nothing.
    #[cfg(test)]
    pub(crate) fn bare(st: St) -> Item {
        Item {
            name: String::new(),
            sub: String::new(),
            path: PathBuf::new(),
            st: Mutex::new(st),
            note: Mutex::default(),
            stop: AtomicBool::new(false),
            again: None,
            key: None,
            seen: AtomicBool::new(false),
        }
    }
}

struct Task {
    it: Arc<Item>,
    spec: Spec,
    set: Set,
    /// in and out (s); a grab takes the frame at `spec.t`
    range: [f64; 2],
    grab: bool,
    /// an editor timeline instead of the source's range
    ed: Option<Box<Tl>>,
    /// an effect (the Effects tab's) on the frames
    lab: Option<Lab>,
    /// where a video job writes and how strictly (`run_into`; an agent's reserved `.part`, M4); None: a `.part` of its
    /// own, as the screen's jobs
    dest: Mutex<Option<::export::Dest>>,
}

/// Makes an effect hook for frames of this size and format (`export::Fx`), on the export thread.
pub type Maker =
    Box<dyn FnOnce(&Gpu, u32, u32, wgpu::TextureFormat) -> Result<export::Hook, String> + Send>;

/// An effect of the Effects tab for a job: its hook's maker (taken by the job); `flat`: what it makes is no sphere
/// (`export::Job::flat`); `key` names the output file.
pub struct Lab {
    pub key: &'static str,
    pub name: String,
    pub hook: Mutex<Option<Maker>>,
    pub flat: bool,
}

/// An editor timeline to export (`export::Cut::Edit`) with the editor's timeline-wide effects, wind filter, denoise
/// and stabilisation.
#[derive(Clone)]
pub struct Tl {
    /// the project's name (output file names)
    pub name: String,
    pub tl: edit::Timeline,
    /// per `tl.files` entry: its files (a recording's main files, never none for a clip's: `Editor::job` refuses
    /// those; the music file)
    pub files: Vec<Vec<PathBuf>>,
    pub looks: std::collections::HashMap<String, fx::Cube>,
    pub over: Vec<(fx::Image, fx::Place, f32)>,
    pub denoise: Option<f32>,
    pub wind: Option<f32>,
    pub stab: gyro::Mode,
    pub smooth: f64,
}

pub struct Exp {
    ctx: egui::Context,
    pub src: Option<Spec>,
    pub set: Set,
    /// the settings as the user last left them in the sheet or picked the default preset ([`Exp::preset`]), which
    /// persist (`settings::Prefs::exp`); None: never set (the defaults). `set` differs from them in what the source
    /// brings ([`Exp::source`]).
    pub kept: Option<Set>,
    /// the default preset (Settings), marked in the sheet
    pub dflt: usize,
    range: [f64; 2],
    pub dest: PathBuf,
    /// the folder the user picked last ("Change…"), which persists (`settings::Prefs::dest`); None: never picked
    pub picked: Option<PathBuf>,
    /// the Export sheet, while open
    sheet: Option<sheet::Sheet>,
    items: Vec<Arc<Item>>,
    /// frames per second of wall time of the last export finished per [`Key`]: the sheet's time estimate
    speed: Vec<(Key, f64)>,
    tx: mpsc::Sender<Task>,
    th: Option<thread::JoinHandle<()>>,
    /// Whether the worker waits before starting the next queued export.
    paused: Arc<(Mutex<bool>, Condvar)>,
    dlg: Option<mpsc::Receiver<Option<PathBuf>>>,
    /// the background still's file dialog, while open (the sheet takes its answer)
    idlg: Option<mpsc::Receiver<Option<PathBuf>>>,
    /// why the sheet's Export did not queue
    pub err: Option<String>,
    /// test hook: print each job's end (how many printed)
    log: Option<usize>,
    /// the video export running now (its name), as its thread says: [`Exp::running`]
    run: Arc<Mutex<Option<String>>>,
}

impl Exp {
    /// `dest`: the output directory (default `~/Videos`, macOS `~/Movies`); `log`: print each job's end (test hook).
    pub fn new(
        g: &Arc<Gpu>,
        cx: &Ctx,
        ctx: &egui::Context,
        dest: Option<PathBuf>,
        log: bool,
    ) -> Exp {
        let (tx, rx) = mpsc::channel();
        let paused = Arc::new((Mutex::new(false), Condvar::new()));
        let (g, cx, c, gate) = (g.clone(), cx.clone(), ctx.clone(), paused.clone());
        let run = Arc::new(Mutex::new(None));
        let r2 = run.clone();
        let th = crate::gpu::spawn("export", move || worker(g, cx, c, rx, gate, r2)).expect("export thread");
        Exp {
            ctx: ctx.clone(),
            src: None,
            set: Set::default(),
            kept: None,
            dflt: 0,
            range: [0.0; 2],
            dest: dest.or_else(crate::videos).unwrap_or_else(|| ".".into()),
            picked: None,
            sheet: None,
            items: vec![],
            speed: vec![],
            tx,
            th: Some(th),
            paused,
            dlg: None,
            idlg: None,
            err: None,
            log: log.then_some(0),
            run,
        }
    }

    /// The name of the video export of the user's running now (a still or frame grab encodes no video: none), read off
    /// the UI thread (the window's agents' host holds agents' exports meanwhile, `mcp::window`).
    pub fn running(&self) -> Arc<Mutex<Option<String>>> {
        self.run.clone()
    }

    /// Makes `s` the source: the whole clip, its stabilisation (its view is in that frame), its face and plate blur
    /// (the player previewing it) besides the user's.
    pub fn source(&mut self, s: Spec) {
        self.range = [0.0, s.dur];
        if !s.photo {
            (self.set.stab, self.set.smooth) = (s.stab, s.smooth);
        }
        let k = self.kept.unwrap_or_default();
        (self.set.faces, self.set.plates) = (s.faces || k.faces, s.plates || k.plates);
        self.src = Some(s);
        self.err = None;
    }

    /// The default preset `i` picked in Settings: these settings and those the user left take its format, the last
    /// thing the user set.
    pub fn preset(&mut self, i: usize) {
        self.set.apply(i);
        if let Some(k) = &mut self.kept {
            k.apply(i)
        }
        self.dflt = i;
    }

    /// Every job done, failed or cancelled.
    pub fn idle(&self) -> bool {
        self.items.iter().all(|i| i.over())
    }

    /// `n` jobs over (done, failed or cancelled), or every job (None): the test hook's run is ready.
    pub fn over(&self, n: Option<usize>) -> bool {
        n.map_or(self.idle(), |n| {
            self.items.iter().filter(|i| i.over()).count() >= n
        })
    }

    /// Whether the export queue is paused (the current render, if any, finishes).
    pub fn paused(&self) -> bool {
        *self.paused.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Pauses or resumes the queue between jobs.
    pub fn toggle_paused(&self) {
        let (lock, wake) = &*self.paused;
        let mut paused = lock.lock().unwrap_or_else(|e| e.into_inner());
        *paused = !*paused;
        if !*paused {
            wake.notify_all();
        }
    }

    /// The jobs running or waiting.
    pub fn busy(&self) -> usize {
        self.items.iter().filter(|i| !i.over()).count()
    }

    /// A free output path: `<dest>/<n>.<ext>`, numbered when taken (on disk, by a partial file, or by a queued job).
    fn path(&self, n: &str, ext: &str) -> PathBuf {
        (1..)
            .map(|i| match i {
                1 => self.dest.join(format!("{n}.{ext}")),
                _ => self.dest.join(format!("{n}-{i}.{ext}")),
            })
            .find(|p| free(p) && self.items.iter().all(|i| &i.path != p))
            .unwrap()
    }

    /// Queues the source with the settings `x`: an export, or (`grab`) the frame shown as a JPEG.
    pub fn queue(&mut self, x: Set, grab: bool) -> Result<(), String> {
        let s = self
            .src
            .clone()
            .ok_or(t("Open a file in the library first."))?;
        self.push(s, x, self.range, grab, None, None)
    }

    /// Queues effect `l` on source span `range` (s) of `s` with the settings `x`.
    pub fn lab(&mut self, s: Spec, x: Set, range: [f64; 2], l: Lab) -> Result<(), String> {
        self.push(s, x, range, false, Some(l), None)
    }

    /// `name`: the Save as name (None: [`named`]'s).
    fn push(
        &mut self,
        s: Spec,
        x: Set,
        range: [f64; 2],
        grab: bool,
        lab: Option<Lab>,
        name: Option<String>,
    ) -> Result<(), String> {
        if lab.is_some() && (s.photo || s.files.len() > 1) {
            return Err(t("The effects work on X5 videos with both lenses in one file").into());
        }
        if let Some(e) = x.check(&s, grab, range) {
            return Err(e);
        }
        std::fs::create_dir_all(&self.dest).map_err(|e| format!("{}: {e}", self.dest.display()))?;
        let n = (name.clone()).unwrap_or_else(|| named(&s, &x, grab, lab.as_ref().map(|l| l.key)));
        let path = self.path(&n, if grab || s.photo { "jpg" } else { "mp4" });
        let what = match (grab, s.photo, x.preset) {
            (true, false, _) => tr!(
                "frame at {t} s, {kind}",
                t = format_args!("{:.2}", s.t),
                kind = t(if x.pano { "360" } else { "view" })
            ),
            (_, false, Some(i)) => t(PRESETS[i].1).into(),
            _ => tr!(
                "{kind} {w} × {h}",
                kind = t(if x.pano { "360" } else { "flat" }),
                w = x.size()[0],
                h = x.size()[1]
            ),
        };
        let what = match (&lab, &s.follow) {
            (Some(l), _) => format!("{} · {what}", t(&l.name)),
            (_, Some(f)) if !x.pano && f.auto => tr!("{what}, framed automatically", what),
            (_, Some(_)) if !x.pano => tr!("{what}, following the tracked subject", what),
            _ => what,
        };
        let again = lab.is_none().then(|| Again {
            spec: s.clone(),
            set: x,
            range,
            grab,
            ed: None,
            name,
        });
        let bg = back(&x, &s).filter(|_| !grab);
        let it = Arc::new(Item {
            name: format!("{}: {what}", s.name()),
            sub: format!("{what}{}{}", blurred(x.faces, x.plates), backed(bg)),
            path,
            st: Mutex::new(St::Queued),
            note: Mutex::new(String::new()),
            stop: AtomicBool::new(false),
            again,
            key: (!grab && !s.photo && lab.is_none()).then(|| key(&x, false, bg.is_some())),
            seen: AtomicBool::new(false),
        });
        self.tx
            .send(Task {
                it: it.clone(),
                spec: s,
                set: x,
                range,
                grab,
                ed: None,
                lab,
                dest: Mutex::new(None),
            })
            .map_err(|_| t("the export thread is gone").to_string())?;
        self.items.push(it);
        Ok(())
    }

    /// Queues the editor timeline `e` with the settings `x` (output, codec, seam, colour matching; the timeline brings
    /// its own looks, adjustments and stabilisation): `<dest>/<project>_<tag>.mp4`, or `<dest>/<name>.mp4`.
    pub fn timeline(&mut self, e: Tl, x: Set, name: Option<String>) -> Result<(), String> {
        let (dur, f) = (
            e.tl.dur(),
            e.tl.files.first().ok_or(t("The timeline is empty."))?,
        );
        if e.tl.is_empty() {
            return Err(t("The timeline is empty.").into());
        }
        let s = Spec {
            files: vec![PathBuf::from(&f.path)],
            photo: false,
            dur,
            t: 0.0,
            view: Look::Perspective.view(),
            eye: Eye::default(),
            stab: e.stab,
            smooth: e.smooth,
            follow: None,
            faces: false,
            plates: false,
        };
        if let Some(m) = x.check(&s, false, [0.0, dur]) {
            return Err(m);
        }
        std::fs::create_dir_all(&self.dest).map_err(|e| format!("{}: {e}", self.dest.display()))?;
        let [w, h] = x.size();
        let path = self.path(
            &(name.clone()).unwrap_or_else(|| stem_tag(&e.name, &x, None, "")),
            "mp4",
        );
        let what = match x.preset {
            Some(i) => t(PRESETS[i].1).to_string(),
            None => tr!(
                "{kind} {w} × {h}",
                kind = t(if x.pano { "360" } else { "flat" }),
                w,
                h
            ),
        };
        let n = e.tl.clips.len();
        let it = Arc::new(Item {
            name: tr!(
                "{name} (timeline, {n} clips, {dur} s): {what}",
                name = e.name,
                n,
                dur = format_args!("{dur:.2}"),
                what
            ),
            sub: trn!(
                n,
                "Edit · {n} clip · {what}{blur}",
                "Edit · {n} clips · {what}{blur}",
                n,
                what,
                blur = blurred(x.faces, x.plates)
            ),
            path,
            st: Mutex::new(St::Queued),
            note: Mutex::new(String::new()),
            stop: AtomicBool::new(false),
            again: Some(Again {
                spec: s.clone(),
                set: x,
                range: [0.0, dur],
                grab: false,
                ed: Some(Box::new(e.clone())),
                name,
            }),
            key: Some(key(&x, true, false)),
            seen: AtomicBool::new(false),
        });
        self.tx
            .send(Task {
                it: it.clone(),
                spec: s,
                set: x,
                range: [0.0, dur],
                grab: false,
                ed: Some(Box::new(e)),
                lab: None,
                dest: Mutex::new(None),
            })
            .map_err(|_| t("the export thread is gone").to_string())?;
        self.items.push(it);
        Ok(())
    }

    /// A grab of the frame shown: 360 (`pano`) or the view, at the settings' size when they are of that kind (else
    /// 7680 or 1920 × 1080); its job.
    pub fn grab(&mut self, pano: bool) -> Result<Arc<Item>, String> {
        let mut x = self.set;
        if x.pano != pano {
            (x.pano, x.w, x.h) = (pano, if pano { 7680 } else { 1920 }, 1080);
        }
        x.preset = None;
        self.queue(x, true)?;
        Ok(self.items[self.items.len() - 1].clone())
    }

    /// Test hook: queues an export with `parse(tok)` over the settings; a last option `:name=<text>` is its Save as
    /// name.
    pub fn auto(&mut self, tok: &str) -> Result<(), String> {
        let (tok, name) = match tok.split_once(":name=") {
            Some((t, n)) => (t, Some(n.to_string())),
            None => (tok, None),
        };
        let x = parse(self.set, tok)?;
        let s = (self.src.clone()).ok_or(t("Open a file in the library first."))?;
        self.push(s, x, self.range, false, None, name)
    }

    /// Queues the job of item `i` (failed or cancelled) again, into the folder it went to, under the name it had if
    /// that is free; the item goes.
    fn retry(&mut self, i: usize) -> Result<(), String> {
        let a = (self.items[i].again.clone())
            .ok_or(t("An effect's job runs once: export the effect again"))?;
        let dir =
            (self.items[i].path.parent()).map_or_else(|| self.dest.clone(), Path::to_path_buf);
        let printed = self.log.is_some_and(|n| n > i);
        let it = self.take(i);
        let d = std::mem::replace(&mut self.dest, dir);
        let r = match a.ed {
            Some(e) => self.timeline(*e, a.set, a.name),
            None => self.push(a.spec, a.set, a.range, a.grab, None, a.name),
        };
        self.dest = d;
        if r.is_err() {
            self.items.insert(i, it);
            if let Some(n) = self.log.as_mut().filter(|_| printed) {
                *n += 1
            }
        }
        r
    }

    /// Takes item `i` off the list, the log's count of those printed with it.
    fn take(&mut self, i: usize) -> Arc<Item> {
        if let Some(n) = &mut self.log
            && *n > i
        {
            *n -= 1
        }
        self.items.remove(i)
    }

    /// Every frame: the speeds of the exports just finished, the hook's log, a finished folder dialog.
    pub fn tick(&mut self) {
        if let Some(r) = &self.dlg
            && let Ok(p) = r.try_recv()
        {
            self.dlg = None;
            if let Some(p) = p {
                self.dest = p.clone();
                self.picked = Some(p);
            }
        }
        for i in self
            .items
            .iter()
            .filter(|i| i.over() && !i.seen.swap(true, Relaxed))
        {
            if let (Some(k), St::Done(p, s)) = (i.key, i.st())
                && p.done > 0
                && s > 0.0
            {
                self.speed.retain(|x| x.0 != k);
                self.speed.push((k, p.done as f64 / s));
            }
        }
        let Some(n) = &mut self.log else { return };
        while let Some(i) = self.items.get(*n).filter(|i| i.over()) {
            match i.st() {
                St::Done(p, s) => println!(
                    "x5desk export: {}: done, {} frames in {s:.1} s ({:.2} frames/s steady) → {}{}",
                    i.name,
                    p.done,
                    p.fps,
                    i.path.display(),
                    match i.note() {
                        n if n.is_empty() => n,
                        n => format!(" ({n})"),
                    }
                ),
                s => println!("x5desk export: {}: {s:?}", i.name),
            }
            *n += 1;
        }
    }
}

impl Drop for Exp {
    /// Cancels everything and waits for the running job to stop (it removes its partial file).
    fn drop(&mut self) {
        {
            let (lock, wake) = &*self.paused;
            *lock.lock().unwrap_or_else(|e| e.into_inner()) = false;
            wake.notify_all();
        }
        for i in &self.items {
            i.stop.store(true, Relaxed);
        }
        self.tx = mpsc::channel().0;
        if let Some(t) = self.th.take() {
            let _ = t.join();
        }
    }
}

/// `export::Fx::sub` for a hook run outside crate export's job (the Effects tab's preview): submits what `e` holds
/// under GATE and leaves it empty.
pub(crate) fn sub(g: &Gpu, e: &mut wgpu::CommandEncoder) {
    let d = std::mem::replace(e, g.device.create_command_encoder(&Default::default()));
    let _g = crate::GATE.read();
    g.queue.submit([d.finish()]);
}

/// Runs `f` with this thread's wgpu errors and panics captured (they fail the job instead of reaching the device's
/// handler, which panics), as crate export does on its threads.
pub(crate) use ::export::scoped;

/// Set while a job runs.
static BUSY: AtomicBool = AtomicBool::new(false);

/// Holds back background GPU work (thumbnails, library analysis) while an export runs: both decode, and together
/// they can cost the GPU its device.
pub(crate) fn wait_idle() {
    while BUSY.load(Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// What the export thread keeps between jobs: the RAFT model, the effects' pipelines (the face and plate detectors are
/// the app's `ai::MODELS`).
#[derive(Default)]
struct Keep {
    raft: Option<stitch::Raft>,
    fx: Option<fx::Ctx>,
}

fn worker(
    g: Arc<Gpu>,
    cx: Ctx,
    ctx: egui::Context,
    rx: mpsc::Receiver<Task>,
    paused: Arc<(Mutex<bool>, Condvar)>,
    run: Arc<Mutex<Option<String>>>,
) {
    let mut k = Keep::default();
    for t in rx {
        let (lock, wake) = &*paused;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        drop(wake.wait_while(state, |paused| *paused).unwrap_or_else(|e| e.into_inner()));
        if t.it.stop.load(Relaxed) {
            t.it.set(St::Cancelled);
            continue;
        }
        t.it.set(St::Preparing);
        ctx.request_repaint();
        let _a = crate::awake::hold();
        let t0 = Instant::now();
        eprintln!("x5desk: export started: {:?}", t.spec);
        crate::memlog::log(&g, "before the export");
        BUSY.store(true, Relaxed);
        // a video encodes (a timeline's too); a still or a frame grab does not
        let video = t.ed.is_some() || !(t.spec.photo || t.grab);
        *run.lock().unwrap_or_else(PoisonError::into_inner) = video.then(|| t.it.name.clone());
        let r = scoped(&g.device, || match (&t.ed, t.spec.photo) {
            (Some(e), _) => k.timeline(&g, &cx, &t, e, &ctx),
            (_, true) => k.photo(&g, &cx, &t),
            _ => k.video(&g, &cx, &t, &ctx),
        });
        BUSY.store(false, Relaxed);
        crate::memlog::log(&g, "after the export");
        eprintln!("x5desk: export ended after {:.1} s", t0.elapsed().as_secs_f64());
        *run.lock().unwrap_or_else(PoisonError::into_inner) = None;
        t.it.set(match r {
            Ok(p) => St::Done(p, t0.elapsed().as_secs_f64()),
            Err(_) if t.it.stop.load(Relaxed) => St::Cancelled,
            Err(e) => {
                eprintln!("x5desk: export failed: {e}");
                St::Failed(e)
            }
        });
        ctx.request_repaint();
    }
}

/// Privacy regions per frame.
type Regs = Vec<Vec<track::Region>>;

/// The source span (s) a job of `r` plays at `fps`: a grab is one frame from `r[0]`, ending at the clip's end (`dur`)
/// at the latest; every span at least a frame, from 0 on.
pub(crate) fn span(r: [f64; 2], grab: bool, fps: edit::Rate, dur: f64) -> [f64; 2] {
    let [a, b] = match grab {
        true => [r[0], (r[0] + fps.t(1)).min(dur)],
        false => r,
    };
    [a.min(b - fps.t(1)).max(0.0), b]
}

/// One clip of `files` (`dur` s, the source's rate `src`) at 1× over `ab` (from `span`) with `x`: the sheet's
/// job and the agents'. `grab`: its first frame as a JPEG; `at`: the flat view per output time; `fx`: the caller's
/// hooks (privacy blur, Effects); `flat`: Lab's 2:1 non-sphere. Also returns the timeline's frames
/// (`Progress::total`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn clip_job(
    files: &[PathBuf],
    dur: f64,
    src: edit::Rate,
    x: &Set,
    [a, b]: [f64; 2],
    grab: bool,
    at: impl FnMut(f64) -> View + Send + 'static,
    path: PathBuf,
    fx: Option<export::Hook>,
    flat: bool,
) -> (export::Job, u64) {
    let fps = x.rate(src);
    let mut tl = edit::Timeline::new(fps);
    tl.files.push(edit::File {
        path: files[0].to_string_lossy().into(),
        dur,
    });
    let id = x.look.map_or("", |l| l.name());
    tl.clips.push(edit::Clip {
        look: id.into(),
        amt: x.amt,
        adj: x.adj,
        ..edit::Clip::new(0, a, b)
    });
    tl.fix();
    let n = tl.len();
    let e = export::Edit {
        tl,
        files: vec![files.to_vec()],
        looks: x
            .look
            .map(|l| (id.to_string(), l.cube()))
            .into_iter()
            .collect(),
        over: vec![],
        abr: ABR,
        denoise: x.denoise,
        wind: x.wind,
    };
    let job = export::Job {
        cut: export::Cut::Edit(Box::new(e)),
        path,
        out: match x.pano {
            true => export::Out::Pano(x.w),
            false => export::Out::Flat {
                w: x.w,
                h: x.h,
                view: Some(Box::new(at)),
            },
        },
        enc: match grab {
            true => export::Enc::Jpeg(x.jq, x.nr),
            false => export::Enc::Video {
                codec: x.codec,
                deep: x.deep && x.codec == Codec::H265,
                rate: x
                    .qp
                    .map_or(Rate::Cbr((x.mbps as f64 * 1e6) as u64), Rate::Qp),
                gop: ((fps.num + fps.den / 2) / fps.den).max(1),
            },
        },
        raft: x.raft,
        colour: x.colour.then_some(0.1),
        stab: x.stab.map(|l| (l, x.smooth)),
        fx,
        flat,
        pre: None,
    };
    (job, n)
}

impl Keep {
    fn video(
        &mut self,
        g: &Arc<Gpu>,
        cx: &Ctx,
        t: &Task,
        ctx: &egui::Context,
    ) -> Result<export::Progress, String> {
        let (s, x) = (&t.spec, &t.set);
        let stab = x.stab.map(|l| (l, x.smooth));
        let (src, _) = probe(&s.files[0])?;
        // a grab: one output frame from the frame shown
        let r = if t.grab { [s.t; 2] } else { t.range };
        let [a, b] = span(r, t.grab, x.rate(src), s.dur);
        self.ahead(g, cx, t, &s.files, stab, ctx)?;
        let faces = match x.faces || x.plates {
            true => Some(self.privacy(g, cx, t, &s.files, stab, [a, b], src, &mut [0; 7], ctx)?),
            false => None,
        };
        let v = s.view;
        // a followed subject or auto framing: its directions turned into the frame this export stitches in
        let fol = match (&s.follow, x.pano) {
            (Some(f), false) => {
                let q = crate::ai::rots(&effects::Clip::open(&s.files[0])?, (x.stab, x.smooth))?;
                Some((f.clone(), Arc::<[Quat]>::from(q)))
            }
            _ => None,
        };
        // output time t shows source a + t (one clip at 1×)
        let at = move |t: f64| {
            let d = fol.as_ref().and_then(|(f, q)| {
                let k = f.frame(a + t);
                Some(f.turn(k, *q.get(k)?)? * f.dir(k)?)
            });
            d.map_or(v, |d| {
                let [yaw, pitch] = track::yaw_pitch(d);
                View { yaw, pitch, ..v }
            })
        };
        let deep = x.deep && x.codec == Codec::H265 && !t.grab;
        let [w, h] = x.size();
        let fmt = match deep {
            true => wgpu::TextureFormat::Rgba16Float,
            false => wgpu::TextureFormat::Rgba8Unorm,
        };
        let mut fxs: Vec<export::Hook> = vec![];
        if let Some(f) = faces {
            // the blur in the view of each output frame (the follow view turns)
            let at = at.clone();
            fxs.push(hook(g, !x.pano, vec![f], move |_, t| {
                Some((0, a + t, at(t)))
            }));
        }
        // the background behind the followed subject: its box per output frame in the frame's pixels, gaps of up to
        // GAP between tracked frames bridged; a frame without one is all background
        let miss = Arc::new(std::sync::atomic::AtomicU64::new(0));
        if let (Some(bg), Some(f)) = (back(x, s).filter(|_| !t.grab), &s.follow) {
            let bx = fill(
                &f.boxes((x.stab, x.smooth))?,
                (GAP * src.num as f64 / src.den as f64) as usize,
            );
            let (f, at, m) = (f.clone(), at.clone(), miss.clone());
            let back = match bg {
                Bg::Color | Bg::Off => effects::Back::Color(x.bgc),
                Bg::Image => {
                    let (px, w, h) = picture(
                        x.bgi
                            .ok_or(crate::l10n::t("Choose a still for the background."))?,
                    )?;
                    effects::Back::Image(px, w, h)
                }
                Bg::Blur => effects::Back::Blur(x.bgr / 100.0),
            };
            let ex = effects::Ctx::new(&g.device, &g.queue);
            // the person network runs through burn, which submits from this thread: under BURN (a job calls its hook
            // outside GATE)
            let mut h = {
                let _b = crate::BURN.lock();
                effects::Matte::new(g, &ex, w, h, fmt, back)?
            }
            .hook(move |_, t| {
                let k = f.frame(a + t).checked_sub(f.k0);
                let r = (k.and_then(|k| bx.get(k).copied().flatten()))
                    .and_then(|(d, sz)| rect(&at(t), [w, h], d, sz));
                if r.is_none() {
                    m.fetch_add(1, Relaxed);
                }
                r
            });
            fxs.push(Box::new(move |x: export::Fx| {
                let _b = crate::BURN.lock();
                h(x)
            }));
        }
        let flat = t.lab.as_ref().is_some_and(|l| l.flat);
        if let Some(l) = &t.lab {
            // the hook is made here, on the export thread, from the maker the job carries
            let mk = l.hook.lock().unwrap_or_else(|e| e.into_inner()).take();
            fxs.push((mk.ok_or(crate::l10n::t("the effect ran already"))?)(
                g, w, h, fmt,
            )?);
        }
        let fx: Option<export::Hook> = match fxs.len() {
            0 => None,
            1 => fxs.pop(),
            _ => Some(Box::new(move |f: export::Fx| {
                let export::Fx {
                    enc,
                    tex,
                    k,
                    t,
                    sub,
                } = f;
                for h in &mut fxs {
                    h(export::Fx {
                        enc: &mut *enc,
                        tex,
                        k,
                        t,
                        sub: &mut *sub,
                    });
                }
            })),
        };
        let path = t.it.path.clone();
        let (job, _) = clip_job(&s.files, s.dur, src, x, [a, b], t.grab, at, path, fx, flat);
        let d = t.dest.lock().unwrap_or_else(|e| e.into_inner()).take();
        let (it, mut last) = (&t.it, Instant::now());
        let r = export::run_into(
            g,
            cx,
            &mut self.raft,
            job,
            d.unwrap_or_default(),
            &it.stop,
            &mut |p| {
                it.set(St::Run(p));
                if last.elapsed().as_millis() >= 100 {
                    last = Instant::now();
                    ctx.request_repaint();
                }
            },
        );
        if let (Ok(p), n @ 1..) = (&r, miss.load(Relaxed)) {
            let mut o = it.note.lock().unwrap_or_else(|e| e.into_inner());
            let m = tr!(
                "the subject missing on {n} of {all} frames: background only there",
                n,
                all = p.total
            );
            *o = match o.is_empty() {
                true => m,
                false => format!("{o}; {m}"),
            };
        }
        r
    }

    /// An editor timeline: its cuts, speeds, freeze frames, views (flat output), looks and soundtrack through
    /// `export::Cut::Edit`, with the job's output, codec, seam and privacy blur settings.
    fn timeline(
        &mut self,
        g: &Arc<Gpu>,
        cx: &Ctx,
        t: &Task,
        e: &Tl,
        ctx: &egui::Context,
    ) -> Result<export::Progress, String> {
        let (x, fps) = (&t.set, e.tl.out.fps);
        let stab = e.stab.map(|l| (l, e.smooth));
        for f in &e.files {
            self.ahead(g, cx, t, f, stab, ctx)?;
        }
        let fx = match x.faces || x.plates {
            true => {
                // a privacy pass per clip over its source span; an output frame takes its clip's regions and view
                let (mut sets, mut sum) = (vec![], [0; 7]);
                for c in &e.tl.clips {
                    let f = &e.files[c.file as usize];
                    let (r, _) = probe(&f[0])?;
                    sets.push(self.privacy(g, cx, t, f, stab, [c.a, c.b], r, &mut sum, ctx)?);
                }
                let tl = e.tl.clone();
                Some(hook(g, !x.pano, sets, move |n, _| {
                    let v = tl.frame(n)?;
                    Some((v.k, v.src, export::view(&v.view)))
                }))
            }
            false => None,
        };
        let job = export::Job {
            cut: export::Cut::Edit(Box::new(export::Edit {
                tl: e.tl.clone(),
                files: e.files.clone(),
                looks: e.looks.clone(),
                over: e.over.clone(),
                abr: ABR,
                denoise: e.denoise,
                wind: e.wind,
            })),
            path: t.it.path.clone(),
            out: match x.pano {
                true => export::Out::Pano(x.w),
                false => export::Out::Flat {
                    w: x.w,
                    h: x.h,
                    view: None,
                },
            },
            enc: export::Enc::Video {
                codec: x.codec,
                deep: x.deep && x.codec == Codec::H265,
                rate: x
                    .qp
                    .map_or(Rate::Cbr((x.mbps as f64 * 1e6) as u64), Rate::Qp),
                gop: ((fps.num + fps.den / 2) / fps.den).max(1),
            },
            raft: x.raft,
            colour: x.colour.then_some(0.1),
            stab,
            fx,
            flat: false,
            pre: None,
        };
        let (it, mut last) = (&t.it, Instant::now());
        export::run(g, cx, &mut self.raft, job, &it.stop, &mut |p| {
            it.set(St::Run(p));
            if last.elapsed().as_millis() >= 100 {
                last = Instant::now();
                ctx.request_repaint();
            }
        })
    }

    /// The forward view's analysis of clip `f` (`export::travel`, kept for the process) with its progress
    /// (`St::Pass`) and cancel, before the privacy pass, which stitches with the job's stabilisation; the job's plan
    /// then finds it kept.
    fn ahead(
        &mut self,
        g: &Arc<Gpu>,
        cx: &Ctx,
        t: &Task,
        f: &[PathBuf],
        stab: Option<(stab::Lock, f64)>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        if !matches!(stab, Some((stab::Lock::Forward, _))) {
            return Ok(());
        }
        let it = &t.it;
        export::travel(g, cx, f, &it.stop, &mut |i, n| {
            it.set(St::Pass(i as usize, n as usize, "the direction of travel"));
            ctx.request_repaint();
        })
        .map(drop)
    }

    /// The app's own jobs' privacy pass (`privacy_pass`, the models held for all of it) for the job's faces and
    /// licence plates over source span `ab` (s) of clip `f`: its progress (`St::Pass`), cancel and note. Adds its
    /// counts to `sum` (face and plate detections, frames searched, face and plate tracks, frames blurred, frames) and
    /// notes the totals; the frame times, the regions per frame.
    #[allow(clippy::too_many_arguments)]
    fn privacy(
        &mut self,
        g: &Arc<Gpu>,
        cx: &Ctx,
        t: &Task,
        f: &[PathBuf],
        stab: Option<(stab::Lock, f64)>,
        ab: [f64; 2],
        fps: edit::Rate,
        sum: &mut [usize; 7],
        ctx: &egui::Context,
    ) -> Result<(Vec<f64>, Regs), String> {
        let (fa, pl) = (t.set.faces, t.set.plates);
        let what = match (fa, pl) {
            (true, false) => "faces",
            (false, true) => "license plates",
            _ => "faces and license plates",
        };
        let it = &t.it;
        let (times, r, c) = privacy_pass(
            g,
            cx,
            f,
            stab,
            ab,
            fps,
            [fa, pl],
            Hold::Pass,
            &it.stop,
            Some(ctx),
            &mut |i, n| {
                it.set(St::Pass(i, n, what));
                // none before the models load
                if i > 0 {
                    ctx.request_repaint();
                }
            },
        )?;
        for (s, x) in sum.iter_mut().zip(c) {
            *s += x;
        }
        let [ff, fp, n, tf, tp, on, all] = *sum;
        let (d, tk) = match (fa, pl) {
            (true, false) => (tr!("{ff} face", ff), tf.to_string()),
            (false, true) => (tr!("{fp} plate", fp), tp.to_string()),
            _ => (
                tr!("{ff} face and {fp} plate", ff, fp),
                tr!("{tf} and {tp}", tf, tp),
            ),
        };
        *it.note.lock().unwrap_or_else(|e| e.into_inner()) = tr!(
            "{d} detections on {n} frames, {tk} tracks, blurred on {on} of {all} frames",
            d,
            n,
            tk,
            on,
            all
        );
        Ok((times, r))
    }

    /// A photo: its 360 or its view through the preview, the look and adjustments, the faces and plates blurred; a JPEG
    /// (GPano for 360).
    fn photo(&mut self, g: &Arc<Gpu>, cx: &Ctx, t: &Task) -> Result<export::Progress, String> {
        let (s, x) = (&t.spec, &t.set);
        let (px, w0, h0) = photo::load(&s.files[0])?;
        if let Some(e) = photo::flat(&s.files[0], w0, h0) {
            return Err(e);
        }
        let src = photo::upload(g, &px, w0, h0)?;
        drop(px);
        let pano = cx.pano(&src.create_view(&Default::default()));
        let [w, h] = x.size();
        let f = wgpu::TextureFormat::Rgba8Unorm;
        use wgpu::TextureUsages as U;
        let tex = |w, h, usage| {
            g.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("photo export"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: f,
                usage,
                view_formats: &[],
            })
        };
        let pv = Preview::pano(cx, f);
        let eq = View {
            mode: Mode::Equirect,
            ..View::default()
        };
        // faces and plates on an equirect of the photo at the face tiles' resolution (`PLATES_W` with plates), in the
        // photo's frame
        let (regs, nf) = match x.faces || x.plates {
            true => {
                let ew = if x.plates { PLATES_W } else { FACES_W };
                let d = tex(ew, ew / 2, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
                let dv = d.create_view(&Default::default());
                let mut e = g.device.create_command_encoder(&Default::default());
                pv.render(&mut e, &dv, [ew, ew / 2], &eq, &pano);
                {
                    let _g = crate::GATE.read();
                    g.queue.submit([e.finish()]);
                }
                crate::ai::MODELS.with(g, false, None, |ai| {
                    let _b = crate::BURN.lock();
                    let p = ai.pano(&dv);
                    let mut r = match x.faces {
                        true => ai.faces(&p, &track::face_tiles(), MIN)?,
                        false => vec![],
                    };
                    let nf = r.len();
                    if x.plates {
                        r.extend(ai.plates_still(&p)?);
                    }
                    Ok((r, nf))
                })?
            }
            false => (vec![], 0),
        };
        let out = tex(
            w,
            h,
            U::RENDER_ATTACHMENT
                | U::TEXTURE_BINDING
                | U::STORAGE_BINDING
                | U::COPY_SRC
                | U::COPY_DST,
        );
        let ov = out.create_view(&Default::default());
        let v = if x.pano { eq } else { s.view };
        let mut e = g.device.create_command_encoder(&Default::default());
        pv.render(&mut e, &ov, [w, h], &v, &pano);
        if x.look.is_some() || x.adj != fx::Params::default() {
            let c = self
                .fx
                .get_or_insert_with(|| fx::Ctx::new(&g.device, &g.queue));
            let mut fx = fx::Fx::new(c, w, h, x.pano);
            fx.set(&fx::Params {
                mix: x.amt,
                ..x.adj
            });
            fx.look(x.look.map(|l| l.cube()).as_ref());
            let io = fx.io(&out, &out);
            fx.run(&mut e, &io, &[]);
        }
        if !regs.is_empty() {
            let tmp = tex(w, h, U::TEXTURE_BINDING | U::COPY_DST);
            e.copy_texture_to_texture(out.as_image_copy(), tmp.as_image_copy(), out.size());
            let tv = tmp.create_view(&Default::default());
            match x.pano {
                true => {
                    track::Blur::new(&g.device, f).run(&g.device, &g.queue, &mut e, &tv, &ov, &regs)
                }
                false => {
                    Blur::new(&g.device, f).run(&g.device, &g.queue, &mut e, &tv, &ov, &v, &regs)
                }
            }
        }
        let px = {
            let _g = crate::GATE.read();
            g.queue.submit([e.finish()]);
            stitch::read_texture(&g.device, &g.queue, &out)
        };
        let np = regs.len() - nf;
        *t.it.note.lock().unwrap_or_else(|e| e.into_inner()) = match (x.faces, x.plates) {
            (true, false) => tr!("{nf} faces blurred", nf),
            (false, true) => tr!("{np} plates blurred", np),
            (true, true) => tr!("{nf} faces and {np} plates blurred", nf, np),
            _ => String::new(),
        };
        let b = export::jpeg::encode(
            &px,
            w,
            h,
            x.jq,
            x.pano.then(|| export::jpeg::gpano(w, h)).as_deref(),
        )?;
        let mut part = t.it.path.clone().into_os_string();
        part.push(".part");
        let io = |e: std::io::Error| format!("{}: {e}", t.it.path.display());
        std::fs::write(&part, b).map_err(io)?;
        std::fs::rename(&part, &t.it.path).map_err(io)?;
        Ok(export::Progress {
            done: 1,
            total: 1,
            ..Default::default()
        })
    }
}

/// The background behind a followed subject: a gap of up to this long (s) between frames the tracker had the subject
/// in (a missed or lost box, someone passing in front) takes its box between the two, the network still finding the
/// person on each frame; a longer one, and the frames before or after the track, show the background alone (what
/// replaces it stays replaced, a still hiding the place included).
const GAP: f64 = 1.0;

/// `b` (a box per frame where the subject was tracked) with each gap of up to `n` frames between two boxes filled in:
/// the direction turned and the size changed evenly from one to the other.
pub(crate) fn fill(b: &[Option<(Vec3, Vec2)>], n: usize) -> Vec<Option<(Vec3, Vec2)>> {
    let mut o = b.to_vec();
    let mut last = None::<usize>;
    for (k, x) in b.iter().enumerate() {
        let Some((d1, s1)) = *x else { continue };
        if let Some(j) = last.filter(|&j| k - j - 1 <= n)
            && let Some((d0, s0)) = b[j]
        {
            for (i, y) in o.iter_mut().enumerate().take(k).skip(j + 1) {
                let f = (i - j) as f32 / (k - j) as f32;
                let q = Quat::IDENTITY.slerp(Quat::from_rotation_arc(d0, d1), f);
                *y = Some((q * d0, s0.lerp(s1, f)));
            }
        }
        last = Some(k);
    }
    o
}

/// The bounds (frame pixels: left, top, right, bottom) of the box at `dir` of angular `size` (its sides great circles,
/// as `ai::outline` draws it) in view `v` on an `s` frame; None where some of it leaves the projection.
pub(crate) fn rect(v: &View, s: [u32; 2], dir: Vec3, size: Vec2) -> Option<[f32; 4]> {
    const N: usize = 8;
    let (m, mode, f, d) = proj(v);
    let s = Vec2::new(s[0] as f32, s[1] as f32);
    let b = track::Cam::new(dir, Vec3::Z, (size / 2.0).map(|a| a.to_radians().tan()));
    let o = px(m.transpose() * dir, mode, f, d, s)?;
    let c = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(Vec2::from);
    let (mut lo, mut hi) = (o, o);
    for i in 0..4 * N {
        let w = b.ray(c[i / N].lerp(c[(i / N + 1) % 4], (i % N) as f32 / N as f32));
        let mut q = px(m.transpose() * w, mode, f, d, s)?;
        // the equirect's columns wrap: the side goes on past the edge
        if mode == 1 {
            q.x += ((o.x - q.x) / s.x).round() * s.x;
        }
        (lo, hi) = (lo.min(q), hi.max(q));
    }
    Some([lo.x, lo.y, hi.x, hi.y])
}

/// A still for the background: PNG or JPEG, RGBA8.
fn picture(p: &Path) -> Result<(Vec<u8>, u32, u32), String> {
    let b = std::fs::read(p).map_err(|e| {
        tr!(
            "{file}: the background still is not there ({e})",
            file = p.display(),
            e
        )
    })?;
    match p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        true => fx::Image::png(&b)
            .map(|i| (i.px, i.w, i.h))
            .map_err(|e| format!("{}: {e}", p.display())),
        false => photo::load(p),
    }
}

/// How a privacy or auto framing pass holds `ai::MODELS` (one user at a time): for the whole pass, as the app's own jobs
/// always have (a tracking run, auto edit or preview started meanwhile waits for it), or per searched frame (the agents'
/// lanes: a still's one frame waits for one detection of an export's pass, not for the whole pass).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Hold {
    Pass,
    Frame,
}

/// The first and last source frame of a privacy pass over `[a, b]` (s) of a clip with frame times `times`, and the
/// frames it searches: every `STEP`th from the first.
pub(crate) fn keys(times: &[f64], [a, b]: [f64; 2]) -> (usize, usize, Vec<usize>) {
    let k0 = clip::frame_at(times, a);
    let k1 = times.partition_point(|&x| x < b - 1e-3).max(k0 + 1) - 1;
    (k0, k1, (k0..=k1).step_by(STEP).collect())
}

/// A searched frame's faces as `Ai::looked` gives them (for `Hide::looked`) and its plates: the vehicle crops' and
/// those only the horizon ring found (for `Hide::ring`).
type Found = (Vec<(track::Region, Option<f32>)>, [Vec<track::Region>; 2]);

/// One searched frame's faces and plates on equirect `p` (as `[fa, pl]` asks; none of a kind not asked), under BURN
/// (burn submits throughout). `ring`: the frame's index among those searched, for its half of the ring
/// (`track::plate_ring`); None for the pass's only frame, whose plates are a photo's (no track to judge them by, and
/// so none of the ring's: what it adds alone is mostly lettering that only `Hide`'s rule keeps out).
fn detect(
    ai: &mut track::Ai,
    p: &track::Pano,
    tiles: &[track::Cam],
    [fa, pl]: [bool; 2],
    ring: Option<usize>,
) -> Result<Found, String> {
    let _b = crate::BURN.lock();
    let f = if fa {
        ai.looked(p, tiles, MIN)
    } else {
        Ok(vec![])
    };
    let q = match (pl, ring) {
        (false, _) => Ok([vec![], vec![]]),
        (true, Some(i)) => ai.plates(p, PMIN, &track::plate_ring(Some(i))),
        (true, None) => ai.plates_still(p).map(|r| [r, vec![]]),
    };
    f.and_then(|f| Ok((f, q?)))
}

/// The faces and licence plates (`[fa, pl]`) of source span `ab` (s) of clip `f` every `STEP` frames, found on the
/// clip stitched level (`ai::level`: with the poses the export stitches with when they are; `PLATES_W` wide with
/// plates, else `FACES_W`), each linked into regions for every frame by a `Hide` of its own (faces: the second look
/// per track, `Hide::looked`) and turned into the export's frame, the models held as `hold` says. `stop` cancels it at
/// the next searched frame (and a wait for the models, `Hold::Frame`); `say(i, n)`: i of n frames searched (0 before
/// the models load); `ctx` repaints while they load. Returns the frame times, the regions per source frame (faces
/// first) and its counts: face (every one of the first pass) and plate detections, frames searched, face and plate
/// tracks, frames blurred, frames.
#[allow(clippy::too_many_arguments)]
pub(crate) fn privacy_pass(
    g: &Arc<Gpu>,
    cx: &Ctx,
    f: &[PathBuf],
    stab: Option<(stab::Lock, f64)>,
    ab: [f64; 2],
    fps: edit::Rate,
    [fa, pl]: [bool; 2],
    hold: Hold,
    stop: &AtomicBool,
    ctx: Option<&egui::Context>,
    say: &mut dyn FnMut(usize, usize),
) -> Result<(Vec<f64>, Regs, [usize; 7]), String> {
    if f.len() > 1 {
        return Err(t("privacy blur: recordings in a file per lens are not supported yet").into());
    }
    let c = effects::Clip::open(&f[0])?;
    let (poses, turn) = crate::ai::level(&c, stab.map_or((None, 0.0), |(l, s)| (Some(l), s)))
        .map_err(|e| tr!("privacy blur: {e}", e))?;
    let (k0, k1, ks) = keys(&c.times, ab);
    let (n, tiles) = (ks.len(), track::face_tiles());
    // a frame grab searches one frame: `Hide::plates` wants a plate seen twice, so its plates are judged as a photo's
    let still = n == 1;
    let plates = match still {
        true => track::Hide::new(),
        false => track::Hide::plates(PLATES_W),
    };
    let (mut hide, mut i, mut found) = ([track::Hide::new(), plates], 0, [0; 2]);
    // searched frame `k`'s index among the searched (`detect`'s `ring`)
    let ring = |k: usize| (!still).then_some((k - k0) / STEP);
    say(0, n);
    // a searched frame's regions
    let mut keep = |k, (f, [q, o]): Found| {
        found = [found[0] + f.len(), found[1] + q.len() + o.len()];
        hide[0].looked(k, f);
        hide[1].push(k, q);
        hide[1].ring(k, o);
        i += 1;
        say(i, n);
    };
    let w = if pl { PLATES_W } else { FACES_W };
    let pose = |k| c.pose(k, poses.as_deref());
    // effects decodes and submits each stitch on this thread between the calls: a surface configure the UI retries
    // waits for that (no wait there depends on another thread); the detection runs under BURN instead, never inside
    // GATE (the UI takes BURN, then GATE), and so does a wait for the models
    match hold {
        Hold::Pass => crate::ai::MODELS.with(g, false, ctx, |ai| {
            let (mut gate, mut pano) = (Some(crate::GATE.read()), None);
            c.frames(g, cx, w, false, &ks, pose, |tex, k| {
                if stop.load(Relaxed) {
                    return Err(CANCELLED.into());
                }
                let p = pano.get_or_insert_with(|| ai.pano(&tex.create_view(&Default::default())));
                gate.take();
                let r = detect(ai, p, &tiles, [fa, pl], ring(k));
                gate = Some(crate::GATE.read());
                keep(k, r?);
                Ok(())
            })
        }),
        Hold::Frame => {
            let mut gate = Some(crate::GATE.read());
            c.frames(g, cx, w, false, &ks, pose, |tex, k| {
                if stop.load(Relaxed) {
                    return Err(CANCELLED.into());
                }
                gate.take();
                // the frame bound afresh: the models may have been loaded again since the last
                let r = crate::ai::MODELS.with_stop(g, stop, ctx, |ai| {
                    let p = ai.pano(&tex.create_view(&Default::default()));
                    detect(ai, &p, &tiles, [fa, pl], ring(k))
                });
                gate = Some(crate::GATE.read());
                keep(k, r?);
                Ok(())
            })
        }
    }?;
    let fps = fps.num as f32 / fps.den as f32;
    let [rf, rp] = hide.each_ref().map(|h| h.regions(c.times.len(), fps));
    let r: Regs = (rf.into_iter().zip(rp).enumerate())
        .map(|(k, (a, b))| match &turn {
            Some(t) => a.iter().chain(&b).map(|x| x.turn(t[k])).collect(),
            None => [a, b].concat(),
        })
        .collect();
    let on = r[k0..=k1].iter().filter(|r| !r.is_empty()).count();
    let tr = hide.each_ref().map(|h| h.tracks(fps).len());
    Ok((
        c.times,
        r,
        [found[0], found[1], n, tr[0], tr[1], on, k1 + 1 - k0],
    ))
}

/// The export's effect hook that blurs the privacy regions of each output frame: `pick(k, t)` gives output frame k at
/// time t (s) its privacy pass (an index into `sets`: frame times, regions per frame), source time and view (that of a
/// `flat` output; unused on a 360 one); the regions of the pass's frame with the latest time ≤ that source time blur.
fn hook(
    g: &Gpu,
    flat: bool,
    sets: Vec<(Vec<f64>, Regs)>,
    mut pick: impl FnMut(u64, f64) -> Option<(usize, f64, View)> + Send + 'static,
) -> export::Hook {
    let (dev, q) = (g.device.clone(), g.queue.clone());
    enum Pass {
        Pano(track::Blur),
        Flat(Blur),
    }
    // per frame texture (a new one per decode pass): it, its copy, views of both, the pass made for its format
    let mut st: Option<(
        wgpu::Texture,
        wgpu::Texture,
        wgpu::TextureView,
        wgpu::TextureView,
        Pass,
    )> = None;
    Box::new(move |x: export::Fx| {
        let Some((i, s, v)) = pick(x.k, x.t) else {
            return;
        };
        let (times, regs) = &sets[i];
        let k = times.partition_point(|&t| t <= s + 1e-6).saturating_sub(1);
        let r = &regs[k.min(regs.len() - 1)];
        if r.is_empty() {
            return;
        }
        if st.as_ref().is_none_or(|s| &s.0 != x.tex) {
            let t = dev.create_texture(&wgpu::TextureDescriptor {
                label: Some("blur input"),
                size: x.tex.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: x.tex.format(),
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let f = x.tex.format();
            let p = match flat {
                true => Pass::Flat(Blur::new(&dev, f)),
                false => Pass::Pano(track::Blur::new(&dev, f)),
            };
            let (tv, dv) = (
                t.create_view(&Default::default()),
                x.tex.create_view(&Default::default()),
            );
            st = Some((x.tex.clone(), t, tv, dv, p));
        }
        let (_, t, tv, dv, p) = st.as_mut().unwrap();
        x.enc
            .copy_texture_to_texture(x.tex.as_image_copy(), t.as_image_copy(), x.tex.size());
        match p {
            Pass::Pano(b) => b.run(&dev, &q, x.enc, tv, dv, r),
            Pass::Flat(b) => b.run(&dev, &q, x.enc, tv, dv, &v, r),
        }
    })
}

/// The preview's projection of `v` (crate stitch, `Preview::set`): view camera → world, mode (0 perspective / Panini,
/// 1 equirect, 2 planet), plane half-width, Panini or planet distance.
pub(crate) fn proj(v: &View) -> (Mat3, u32, f32, f32) {
    let c = track::Cam::view(v.yaw, v.pitch, v.roll, 90.0, 1.0);
    let m = Mat3::from_cols(c.r, c.u, c.f);
    let r = f32::to_radians;
    match v.mode {
        Mode::Perspective => {
            let d = v.panini.clamp(0.0, 1.0);
            let h = r(v.fov / 2.0).min(r(89.5) + d * r(90.0));
            (m, 0, (d + 1.0) / (d + h.cos()) * h.sin(), d)
        }
        Mode::Equirect => (m, 1, 1.0, 0.0),
        Mode::Planet => {
            let d = v.planet.clamp(0.0, 1.0) as f64;
            let h = (v.fov as f64 / 2.0)
                .to_radians()
                .min((-d).acos() - 0.5f64.to_radians())
                / 2.0;
            let f = (d + 1.0) * 2.0 * h.sin() * h.cos() / (d - 1.0 + 2.0 * h.cos() * h.cos());
            (m, 2, f as f32, d as f32)
        }
    }
}

/// Target pixel of camera-frame direction `c` (x right, y up, z forward) on a `s` target under `proj`'s mode, plane
/// half-width and distance; None behind the projection. `blur.wgsl` `uv` times the size.
pub(crate) fn px(c: Vec3, mode: u32, f: f32, d: f32, s: Vec2) -> Option<Vec2> {
    let x = match mode {
        1 => {
            let u = Vec2::new(
                c.x.atan2(c.z) / std::f32::consts::TAU + 0.5,
                0.5 - c.y.clamp(-1.0, 1.0).asin() / std::f32::consts::PI,
            );
            return Some(u * s);
        }
        2 => {
            let t = c.z.clamp(-1.0, 1.0).acos();
            if d + t.cos() < 1e-3 {
                return None;
            }
            (d + 1.0) * t.sin() / (d + t.cos()) * Vec2::new(c.x, c.y).normalize_or_zero()
        }
        _ => {
            let (lon, l) = (c.x.atan2(c.z), Vec2::new(c.x, c.z).length());
            if d + lon.cos() < 1e-3 || l < 1e-6 {
                return None;
            }
            let k = (d + 1.0) / (d + lon.cos());
            Vec2::new(k * lon.sin(), k * c.y / l)
        }
    };
    Some(Vec2::new(x.x / f + 1.0, 1.0 - x.y * s.x / (f * s.y)) * 0.5 * s)
}

/// The preview's ray of pixel `p` on an `s` target (`blur.wgsl` `ray`, `stitch.wgsl`), in the view camera frame:
/// `px` inverted.
pub(crate) fn ray(p: Vec2, mode: u32, f: f32, d: f32, s: Vec2) -> Vec3 {
    let u = p / s;
    let x = Vec2::new(2.0 * u.x - 1.0, (1.0 - 2.0 * u.y) * s.y / s.x) * f;
    let pi = std::f32::consts::PI;
    let r = match mode {
        1 => {
            let (lon, lat) = ((2.0 * u.x - 1.0) * pi, (0.5 - u.y) * pi);
            Vec3::new(lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos())
        }
        2 => {
            let p = x.length();
            let k = p * p / ((d + 1.0) * (d + 1.0));
            let e = (d + (k * (1.0 - d * d) + 1.0).sqrt()) / (k + 1.0);
            (p * e / (d + 1.0) * (x + Vec2::new(1e-12, 0.0)).normalize()).extend(e - d)
        }
        _ => {
            let k = x.x * x.x / ((d + 1.0) * (d + 1.0));
            let cl = (-k * d + (k * k * d * d - (k + 1.0) * (k * d * d - 1.0)).sqrt()) / (k + 1.0);
            let s = (d + 1.0) / (d + cl);
            let (lon, lat) = (x.x.atan2(s * cl), x.y.atan2(s));
            Vec3::new(lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos())
        }
    };
    r.normalize()
}

/// `blur.wgsl` `Reg`: forward, right, up, ellipse half extents and blur radius, quad.
type Reg = [[f32; 4]; 5];

/// Privacy blur in a flat view: crate track's `Blur` (an equirect) through the preview's projection, so the faces
/// found on the sphere blur where the view shows them. A render pass from `src` into `dst` (the same size, the format
/// given); regions in the world frame of the view (the output frame the faces were found in). One `run` per submit.
pub struct Blur {
    pipe: [wgpu::RenderPipeline; 2],
    bgl: wgpu::BindGroupLayout,
    smp: wgpu::Sampler,
    ub: wgpu::Buffer,
    buf: wgpu::Buffer,
    regs: Vec<Reg>,
}

impl Blur {
    pub fn new(dev: &wgpu::Device, format: wgpu::TextureFormat) -> Blur {
        let e = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let bgl = dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                e(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                e(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                e(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                e(
                    3,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let layout = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let m = dev.create_shader_module(wgpu::include_wgsl!("export/blur.wgsl"));
        let pipe = |vs, fs, topology, blend| {
            dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("flat blur"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &m,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &m,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::{BlendComponent as C, BlendFactor as F, BlendOperation as O};
        // premultiplied over, the destination's alpha kept
        let over = wgpu::BlendState {
            color: C {
                src_factor: F::One,
                dst_factor: F::OneMinusSrcAlpha,
                operation: O::Add,
            },
            alpha: C {
                src_factor: F::Zero,
                dst_factor: F::One,
                operation: O::Add,
            },
        };
        let buf = |size, usage| {
            dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("flat blur"),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Blur {
            pipe: [
                pipe("full", "copy", wgpu::PrimitiveTopology::TriangleList, None),
                pipe(
                    "quad",
                    "blur",
                    wgpu::PrimitiveTopology::TriangleStrip,
                    Some(over),
                ),
            ],
            bgl,
            smp: dev.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            ub: buf(80, wgpu::BufferUsages::UNIFORM),
            buf: buf(64 * size_of::<Reg>() as u64, wgpu::BufferUsages::STORAGE),
            regs: vec![],
        }
    }

    /// Records `dst` = `src` with regions `r` blurred where view `v` shows them.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        dev: &wgpu::Device,
        q: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
        v: &View,
        r: &[track::Region],
    ) {
        let t = src.texture().size();
        let s = Vec2::new(t.width as f32, t.height as f32);
        let (m, mode, f, d) = proj(v);
        let mut u = [0f32; 20];
        for (c, col) in m.to_cols_array().chunks(3).enumerate() {
            u[4 * c..4 * c + 3].copy_from_slice(col);
        }
        u[12..14].copy_from_slice(&s.to_array());
        u[14] = f32::from_bits(mode);
        u[15] = f;
        u[16] = d;
        q.write_buffer(&self.ub, 0, bytemuck::cast_slice(&u));
        self.regs.clear();
        for x in r {
            let ext = Vec2::new(
                (x.size.x / 2.0).to_radians().tan(),
                (x.size.y / 2.0).to_radians().tan(),
            );
            let c = track::Cam::new(x.dir, x.up, ext);
            // the quad: the feathered ellipse's outline (1.25 of it) in the view, or the whole frame where some of
            // it does not map (an equirect view, a region reaching behind the projection)
            let mut b = [s.x, s.y, 0.0, 0.0];
            let pts = (0..16).map(|i| {
                let a = Vec2::from_angle(i as f32 * std::f32::consts::TAU / 16.0) * 1.25 * ext;
                px(
                    m.transpose() * (c.f + a.x * c.r + a.y * c.u).normalize(),
                    mode,
                    f,
                    d,
                    s,
                )
            });
            for p in pts.chain([px(m.transpose() * c.f, mode, f, d, s)]) {
                match p.filter(|_| mode != 1) {
                    Some(p) => b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)],
                    None => {
                        b = [0.0, 0.0, s.x, s.y];
                        break;
                    }
                }
            }
            let b = [
                (b[0] - 2.0).max(0.0),
                (b[1] - 2.0).max(0.0),
                (b[2] + 2.0).min(s.x),
                (b[3] + 2.0).min(s.y),
            ];
            if b[0] >= b[2] || b[1] >= b[3] {
                continue;
            }
            let w = |v: Vec3| [v.x, v.y, v.z, 0.0];
            self.regs.push([
                w(c.f),
                w(c.r),
                w(c.u),
                [ext.x, ext.y, ext.min_element() / 3.0, 0.0],
                b,
            ]);
        }
        if (self.regs.len() * size_of::<Reg>()) as u64 > self.buf.size() {
            self.buf = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("flat blur"),
                size: (self.regs.len().next_power_of_two() * size_of::<Reg>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        q.write_buffer(&self.buf, 0, bytemuck::cast_slice(&self.regs));
        let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.smp),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.ub.as_entire_binding(),
                },
            ],
        });
        let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flat blur"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: dst,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        rp.set_bind_group(0, &bg, &[]);
        rp.set_pipeline(&self.pipe[0]);
        rp.draw(0..3, 0..1);
        if !self.regs.is_empty() {
            rp.set_pipeline(&self.pipe[1]);
            rp.draw(0..4, 0..self.regs.len() as u32);
        }
    }
}

#[cfg(test)]
mod tests;

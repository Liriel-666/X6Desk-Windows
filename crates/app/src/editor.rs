//! Editor screen (PLAN.md milestone 7, groups 10, 12, 13) on crate edit's model: a timeline of clips from the
//! library (drag in, trim, split, delete, reorder, speed with ramp keys, freeze frames), reframing keys from the
//! viewer's view with easing and camera-movement presets (edit) or Effects cuts (effects), a look (ours or an
//! imported `.cube`) and colour adjustments per clip, overlays (fx), clip volume envelopes, mute, music with ducking
//! and denoise (media), undo / redo (edit's log for the timeline, steps of the extras between its steps), project
//! files and "Export…" (`export::Cut::Edit` through the Export sheet). The viewer frames what a flat export
//! shows and plays the timeline through decks (`deck`) on the preview sound's clock (`sound`); paused, it shows the
//! frame's RAFT stitch from the app's worker (`player::still`). Thumbnails come from a worker (`thumbs`).
//!
//! The Edit place in the Darkroom look: the bar (the project, undo / redo, Flat | 360, the preset the viewer frames
//! for, Export…), Media at the left, the viewer and its transport, the timeline (V1 with names, highlight marks and
//! keys, A1 with each clip's waveform, Music) and one inspector of five tabs: Clip, Reframe (the Viewer's lens presets
//! on the keys' views), Colour, Audio and Effects (`lab`: the Effects screen's effects on the selected clip's
//! recording, and the overlays).
//!
//! AI (`ai`): subject tracking from a box drawn in the viewer follows the subject from the playhead to the clip's end
//! and becomes the clip's reframing keys (its states on the clip in the timeline); auto framing's path keys the whole
//! clip the same way; auto edit puts a clip's highlights, framed automatically, on the timeline.

mod deck;
pub mod doc;
mod sound;
#[cfg(test)]
pub(crate) mod tests;
mod thumbs;

use crate::{
    ai, clip,
    export::{
        PRESETS, Spec, Tl,
        sheet::{bar as inline, dashed, row as toggle},
    },
    gyro,
    l10n::t,
    lab::Lab,
    player::{self, Eye, Lens, Look},
    press,
    theme::*,
    viewer,
};
use deck::{DECKS, Deck, Info, Viewer};
use doc::{Extra, Over, Pic};
use edit::{Clip, Ease, Key, On, Proj, Project, Rate};
use eframe::{
    egui::{self, Align2, FontId, Rect, Response, Sense, Ui, pos2, vec2},
    egui_wgpu::RenderState,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use stitch::{Mode, Pose, View};
use video::Gpu;

/// A new timeline's rate until its first clip gives its own.
const FPS: Rate = Rate {
    num: 30000,
    den: 1001,
};
const EASES: [(Ease, &str); 6] = [
    (Ease::Smooth, "Smooth"),
    (Ease::Linear, "Linear"),
    (Ease::In, "Ease in"),
    (Ease::Out, "Ease out"),
    (Ease::InOut, "Ease in-out"),
    (Ease::Hold, "Hold"),
];
/// Music files the import takes (crate media's `music`).
const MUSIC: [&str; 7] = ["mp3", "flac", "wav", "ogg", "m4a", "aac", "mp4"];
/// Timeline rows: ruler, video (V1: names, highlight marks, keys), audio (A1), music (heights, px), [`RG`] apart, and
/// the same in a low window; the rows' names in a column [`NAMES`] wide left of them.
const ROWS: [f32; 4] = [18.0, 56.0, 28.0, 28.0];
const RG: f32 = 6.0;
const LOW: ([f32; 4], f32) = ([16.0, 40.0, 20.0, 20.0], 4.0);
const NAMES: f32 = 44.0;
/// The design's icons (24 × 24 grid).
const UNDO: &str = "M9 14L4 9l5-5 M4 9h10a6 6 0 0 1 0 12h-3";
const REDO: &str = "M15 14l5-5-5-5 M20 9H10a6 6 0 0 0 0 12h3";
const PLUS: &str = "M12 5v14 M5 12h14";
const CLOSE: &str = "M6 6l12 12 M18 6L6 18";
const SPLIT: &str = "M6 4.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5z M6 14.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5z M8 8.5L20 18 M8 15.5L20 6";
const NOTE: &str = "M9 18V6l10-2v12 M9 18a2.5 2.5 0 1 1-5 0a2.5 2.5 0 1 1 5 0z M19 16a2.5 2.5 0 1 1-5 0a2.5 2.5 0 1 1 5 0z";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Clip,
    View,
    Colour,
    Audio,
    Fx,
}

const TABS: [(Tab, &str); 5] = [
    (Tab::Clip, "Clip"),
    (Tab::View, "Reframe"),
    (Tab::Colour, "Color"),
    (Tab::Audio, "Audio"),
    (Tab::Fx, "Effects"),
];

/// Test hook (`X5DESK_TEST`): what the editor does at start.
#[derive(Clone, Debug, Default)]
pub struct Hook {
    /// start on the editor
    pub on: bool,
    pub project: Option<PathBuf>,
    /// recordings appended in order
    pub add: Vec<PathBuf>,
    /// the playhead (s), the selected clip, the inspector tab (and the Effects tab's overlays); play (once the editor
    /// is idle)
    pub at: Option<f64>,
    pub sel: Option<usize>,
    pub tab: Option<(Tab, bool)>,
    /// undo / redo steps after loading
    pub undo: usize,
    pub redo: usize,
    /// save the project here once set up
    pub save: Option<PathBuf>,
    /// export the timeline with these settings (`export::parse` tokens)
    pub export: Option<String>,
    /// the export preset the viewer frames for (a key of `export::PRESETS`)
    pub preset: Option<String>,
    pub play: bool,
    /// preview volume (`vol=`)
    pub vol: Option<f32>,
    /// preview the 360 frame
    pub pano: bool,
    /// tracking: the box drawn once the editor is set up, 0..1 of the export preset's flat frame (16:9 for a 360
    /// preset) whatever the window
    pub tbox: Option<[f32; 4]>,
    /// highlight marks (s) every file shows on the timeline instead of its own
    pub marks: Vec<f64>,
}

/// A tracking or auto framing run for clip `k` (of file `path`, source `a..b`), keyed as view `v` turned onto the
/// subject.
struct Trk {
    t: Arc<ai::Track>,
    k: usize,
    path: String,
    a: f64,
    b: f64,
    v: edit::View,
    /// its keys are on the clip
    keyed: bool,
}

impl Tab {
    /// `etab=`: a tab by its name or its variant's; the old Overlays tab is the Effects tab showing the overlays.
    pub fn parse(s: &str) -> Option<(Tab, bool)> {
        if ["overlays", "over"]
            .iter()
            .any(|o| o.eq_ignore_ascii_case(s))
        {
            return Some((Tab::Fx, true));
        }
        TABS.iter()
            .find(|t| t.1.eq_ignore_ascii_case(s) || format!("{:?}", t.0).eq_ignore_ascii_case(s))
            .map(|t| (t.0, false))
    }
}

type PoseKey = deck::Key;
type Poses = (String, PoseKey, Result<Vec<stab::Pose>, String>);
/// a music file and its length as counted
type Count = (PathBuf, f64);

enum Drag {
    /// a clip's body
    Move(usize),
    /// a trim handle: clip, right edge, the clip at the start, pointer x at the start
    Trim(usize, bool, Clip, f32),
    /// a view key: track, its index now, its index at the start (its widget's id through the drag)
    Key(On, usize, usize),
    /// a speed key: clip, index, the clip at the start, pointer x at the start
    Speed(usize, usize, Clip, f32),
    /// a volume point: clip, index
    Vol(usize, usize),
    /// an inspector slider (or the Colour tab's adjustments, as one): its id; it edits the selected clip
    Slider(egui::Id),
}

/// What the timeline's widgets ask for, applied after drawing.
enum Act {
    Seek(f64),
    /// a drag of the ruler starts (pausing playback) or ends (resuming it)
    Scrub(bool),
    Sel(usize),
    Mv(usize, usize),
    Trim(usize, f64, f64),
    Hold(usize, f64),
    Begin,
    End,
    MvKey(On, usize, f64),
    KeySel(On, usize),
    Add(PathBuf, usize),
    Speed(usize, Vec<(f64, f64)>),
    Vol(usize, Vec<(f64, f32)>),
    /// a clip's menu: the clip, what was picked
    Menu(usize, Menu),
}

/// A clip's menu on the timeline.
#[derive(Clone, Copy)]
enum Menu {
    Split,
    Dup,
    /// to this index
    Mv(usize),
    Del,
}

/// An undo step: one of edit's (its log holds it), or the extras before (undone: after) a change.
enum Step {
    Ed,
    Ex(Extra),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dlg {
    Add,
    Open,
    Save,
    Music,
    /// auto edit's music
    Beat,
    Png,
    Nadir,
    Cube,
}

pub struct Editor {
    g: Arc<Gpu>,
    cx: stitch::Ctx,
    ctx: egui::Context,
    pub pj: Project,
    pub x: Extra,
    /// the wind filter and denoise strengths the user set last in the sound settings, which persist
    /// (`settings::Prefs::ed`): a new project starts with them ([`Editor::blank`])
    pub last: (Option<f32>, Option<f32>),
    pub path: Option<PathBuf>,
    /// the project as last saved or loaded
    saved: String,
    /// undo history: steps done, steps undone; edit's undo and redo depths as last seen, the extras as of its last
    /// step. Edit's log moves only through `flip` (both depths follow) or a change, which grows its undo and drops its
    /// redo: a drag that ends where it started leaves both as they were.
    hist: Vec<Step>,
    fut: Vec<Step>,
    eh: (usize, usize),
    xs: Extra,
    info: HashMap<String, Result<Info, String>>,
    decks: Vec<Deck>,
    vw: Viewer,
    thumbs: thumbs::Thumbs,
    /// the timeline's waveforms, the Media list's rows
    waves: sound::Waves,
    rows: thumbs::Rows,
    snd: Option<sound::Sound>,
    /// RAFT stitch of the paused frame: the app's worker, its replies, lens picture copies, the stitch and its frame,
    /// a job out, RAFT failed, since when the frame shows
    rw: mpsc::Sender<player::Job>,
    rr: (mpsc::Sender<player::Reply>, mpsc::Receiver<player::Reply>),
    snap: Option<player::Snap>,
    seam: Option<(player::Key, stitch::Pano)>,
    busy: bool,
    raft_off: bool,
    since: Instant,
    pq: (mpsc::Sender<Poses>, mpsc::Receiver<Poses>),
    /// a music file whose length is being counted (its container does not say), and the count
    mq: (Option<PathBuf>, mpsc::Sender<Count>, mpsc::Receiver<Count>),
    /// files whose poses are being made, and for which setting: one thread per file, the latest setting next
    asked: HashMap<String, PoseKey>,
    /// playhead, output s
    pub t: f64,
    pub playing: bool,
    pub sel: Option<usize>,
    /// keys go on the output timeline's track (else the clip under the playhead)
    pub whole: bool,
    key: Option<(On, usize)>,
    /// the viewer's view as the user turned it, until a key or playback takes over
    free: Option<View>,
    pano: bool,
    zoom: f32,
    /// the playhead the timeline last showed and its view's width; a ruler drag paused playback
    seen: (f64, f32),
    resume: bool,
    pub vol: f32,
    ease: Ease,
    pub tab: Tab,
    /// the Effects tab shows the overlays; the lens preset picked last (it tells Linear from Narrow, both straight);
    /// the window is low (the timeline compact)
    over: bool,
    eye: Eye,
    low: bool,
    /// edit generation (deck assignments), a new frame or view to draw, the viewer's size
    ver: u64,
    fresh: bool,
    dirty: bool,
    size: [u32; 2],
    drag: Option<Drag>,
    /// an undo group is open
    grp: bool,
    /// freeze length, a camera movement's length and turns
    hold: f64,
    pdur: f64,
    turns: f32,
    /// export: preset key, RAFT seam
    pub preset: usize,
    raft: bool,
    pub err: Option<String>,
    dlg: Option<(Dlg, mpsc::Receiver<Option<PathBuf>>)>,
    /// the unsaved project's question (`unsaved.rs`): New or Open… asked for with changes not saved (the window asks
    /// first, then goes on to it); the question up (`App::ui` sets it each pass: the Project popup's New and Open…
    /// wait for its answer); the changes dropped by a close's Don't Save (the close then goes on without asking
    /// again; cleared by a new project, [`Editor::take`], and by a cancelled close); its Save As up (None), then
    /// whether it saved ([`Editor::save_as`], [`Editor::saved_as`]); the project as Open…'s dialog found it, and its
    /// pick held for the question while the project got changes since (Linux and Windows leave the window usable
    /// under the dialog: [`Editor::pick`]), loaded once it goes on (dropped by a new project and a cancelled question)
    pub replace: Option<crate::unsaved::Route>,
    pub asking: bool,
    pub dropped: bool,
    then: Option<Option<bool>>,
    open_at: Option<String>,
    pub opening: Option<PathBuf>,
    /// a timeline export with its `export::parse` tokens: for the Export sheet, or queued at once
    pub ask: Option<(Tl, String, bool)>,
    hook: Option<Hook>,
    /// test hook: playback statistics (frames shown, start: wall time and playhead); play once idle; say once the
    /// set-up settled
    log: Option<(u64, Option<(std::time::Instant, f64)>)>,
    autoplay: bool,
    settle: bool,
    /// test hook: the highlight marks every file shows instead of its own (`marks=`)
    marks: Option<Vec<f64>>,
    /// tracking: the run, armed (a box drawn in the viewer starts one), the box being drawn
    trk: Option<Trk>,
    arm: bool,
    from: Option<egui::Pos2>,
    tbox: Option<[f32; 4]>,
    /// an auto edit being made; export it with these `export::parse` tokens once it is on the timeline (test hook)
    auto: Option<Arc<ai::Auto>>,
    pub autox: Option<String>,
    /// the music auto edits lay under their highlights, the cuts on its beats
    beat: Option<PathBuf>,
}

fn name(p: &str) -> &str {
    Path::new(p)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(p)
}

fn mmss(t: f64) -> String {
    format!("{}:{:05.2}", (t / 60.0) as u32, t % 60.0)
}

/// The editor view of a viewer view.
pub fn to_edit(v: &View) -> edit::View {
    let p = match v.mode {
        Mode::Perspective if v.panini > 0.0 => Proj::Panini(v.panini.min(1.0)),
        Mode::Perspective => Proj::Persp,
        Mode::Planet => Proj::Planet(v.planet.clamp(0.0, 1.0)),
        Mode::Equirect => Proj::Equirect,
    };
    edit::View::look(v.yaw, v.pitch, v.roll, v.fov.clamp(1.0, 360.0), p)
}

fn look_of(v: &View) -> Look {
    match v.mode {
        Mode::Equirect => Look::Equirect,
        Mode::Planet => Look::Planet,
        _ if v.panini > 0.0 => Look::Panini,
        _ => Look::Perspective,
    }
}

/// The Viewer's lens preset (or the whole sphere) view `v` is in: by its projection, the nearest preset's planet
/// distance (a camera movement's fold passes between them); `last`, the one picked last, tells Narrow from Linear with
/// Dewarp (both rectilinear) while the field of view is in its zoom range, else the nearer preset's does. Dewarp, where
/// it changes nothing, stays as `last` has it.
fn eye_of(v: &View, last: Eye) -> Eye {
    let e = |lens, dewarp| Eye {
        lens,
        dewarp,
        sphere: false,
    };
    let straight =
        !last.sphere && (last.lens == Lens::Narrow || last.lens == Lens::Linear && last.dewarp);
    match v.mode {
        Mode::Equirect => Eye {
            sphere: true,
            ..last
        },
        Mode::Planet => {
            let d = |(l, w): &(Lens, bool)| (l.view(*w).planet - v.planet).abs();
            let c = [
                (Lens::Planet, last.dewarp),
                (Lens::Wide, false),
                (Lens::Linear, false),
            ];
            let (l, w) = c.into_iter().min_by(|a, b| d(a).total_cmp(&d(b))).unwrap();
            e(l, w)
        }
        _ if v.panini > 0.0 => e(Lens::Wide, true),
        _ if straight && (last.fov()[0]..=last.fov()[1]).contains(&v.fov) => last,
        _ if v.fov < 85.0 => e(Lens::Narrow, last.dewarp),
        _ => e(Lens::Linear, true),
    }
}

/// `VID_20260116_154751_00_605…` → `…605`; another name: its stem.
fn short(p: &str) -> String {
    let stem = Path::new(p)
        .file_stem()
        .map_or(p.into(), |s| s.to_string_lossy());
    match stem.split('_').collect::<Vec<_>>()[..] {
        [_, d, _, .., k] if d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()) => {
            format!("…{k}")
        }
        _ => stem.into(),
    }
}

/// A Media row's name: `3:47 PM · …605` from a camera's file name (the time it started recording), else its stem.
fn row_name(p: &Path) -> String {
    let s = p.to_string_lossy();
    let stem = p.file_stem().map_or(s.clone(), |s| s.to_string_lossy());
    match stem.split('_').collect::<Vec<_>>()[..] {
        [_, d, t, .., _]
            if d.len() == 8 && t.len() == 6 && t.bytes().all(|b| b.is_ascii_digit()) =>
        {
            let n = |r: std::ops::Range<usize>| t[r].parse().unwrap_or(0);
            format!("{} · {}", crate::library::hm2(n(0..2), n(2..4)), short(&s))
        }
        _ => stem.into(),
    }
}

/// A ruler's time at a step of `step` s: `0:10`, or `0:10.5` below a second.
fn tick_label(t: f64, step: f64) -> String {
    let (m, s) = ((t / 60.0) as u32, t % 60.0);
    match step < 1.0 {
        true => format!("{m}:{s:04.1}"),
        false => format!("{m}:{:02}", s.round() as u32),
    }
}

/// A bordered icon button `w` square (undo, redo, add, remove); greyed unless `on`.
fn square(ui: &mut Ui, d: &str, w: f32, tip: &str, on: bool) -> Response {
    let (s, tip) = (if on { Sense::click() } else { Sense::hover() }, t(tip));
    let (r, res) = ui.allocate_exact_size(vec2(w, w), s);
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, tip));
    let hot = on && (res.hovered() || res.has_focus());
    let (fill, line, c) = match (on, hot) {
        (false, _) => (egui::Color32::TRANSPARENT, DIVIDER, OFF),
        (_, true) => (LINE, QUIET, TEXT),
        _ => (SURFACE, LINE, SECOND),
    };
    let p = ui.painter();
    p.rect(r, 8.0, fill, (1.0, line), egui::StrokeKind::Inside);
    icon(
        p,
        Rect::from_center_size(r.center(), vec2(16.0, 16.0)),
        d,
        1.75,
        c,
    );
    res.on_hover_text(tip)
}

/// A bordered button of the timeline's toolbar and the inspector, 30 tall: `d`'s icon (if any) and `s`; greyed unless
/// `on`.
fn tool(ui: &mut Ui, d: Option<&str>, s: &str, on: bool) -> Response {
    let (c, s) = (if on { TEXT } else { OFF }, t(s));
    let g = ui.painter().layout_no_wrap(s.into(), medium(12.0), c);
    let iw = if d.is_some() { 20.0 } else { 0.0 };
    let sense = if on { Sense::click() } else { Sense::hover() };
    let (r, res) = ui.allocate_exact_size(vec2(g.size().x + iw + 20.0, 30.0), sense);
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, s));
    let hot = on && (res.hovered() || res.has_focus());
    let p = ui.painter();
    p.rect(
        r,
        7.0,
        if hot { LINE } else { RAISED },
        (1.0, LINE),
        egui::StrokeKind::Inside,
    );
    if let Some(d) = d {
        icon(
            p,
            Rect::from_center_size(pos2(r.left() + 17.0, r.center().y), vec2(14.0, 14.0)),
            d,
            1.75,
            c,
        );
    }
    p.galley(
        pos2(r.left() + 10.0 + iw, r.center().y - g.size().y / 2.0),
        g,
        c,
    );
    match on {
        true => res.on_hover_cursor(egui::CursorIcon::PointingHand),
        false => res,
    }
}

/// A pill of the design (speed ramps, volume shapes), 30 tall; raised while `on`.
fn chip(ui: &mut Ui, s: &str, on: bool) -> Response {
    let s = t(s);
    let g = ui.painter().layout_no_wrap(s.into(), medium(12.0), TEXT);
    let (r, res) = ui.allocate_exact_size(vec2(g.size().x + 22.0, 30.0), Sense::click());
    res.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, s));
    let hot = res.hovered() || res.has_focus();
    let fill = if on || hot { LINE } else { RAISED };
    let p = ui.painter();
    p.rect(r, 15.0, fill, (1.0, LINE), egui::StrokeKind::Inside);
    p.galley(r.center() - g.size() / 2.0, g, TEXT);
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// An inspector tab's head: `title` and, under it, `sub`.
fn head(ui: &mut Ui, title: &str, sub: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(
            egui::RichText::new(t(title))
                .font(semibold(15.0))
                .color(TEXT),
        );
        viewer::text(ui, sub, 12.0, QUIET);
    });
}

/// A divider between an inspector tab's groups.
fn rule(ui: &mut Ui) {
    let y = ui.cursor().top() + 2.0;
    ui.painter()
        .hline(ui.max_rect().x_range(), y, (1.0, DIVIDER));
    ui.add_space(4.0);
}

/// A small label over a field (In, Out, Yaw).
fn above(ui: &mut Ui, s: &str) -> Response {
    ui.label(egui::RichText::new(t(s)).size(12.0).color(SECOND))
}

/// A field of the design for a number (34 tall, mono, on the surface): drag to change it, click to type.
fn field(ui: &mut Ui, w: f32, dv: egui::DragValue) -> Response {
    ui.scope(|ui| {
        let s = ui.style_mut();
        s.override_font_id = Some(mono(13.0));
        s.spacing.interact_size = vec2(w, 34.0);
        s.spacing.button_padding.x = 10.0;
        let v = &mut s.visuals.widgets;
        (v.inactive.weak_bg_fill, v.inactive.bg_fill) = (SURFACE, SURFACE);
        ui.add_sized(vec2(w, 34.0), dv)
    })
    .inner
}

/// A timecode field (In, Out) within `lo..=hi` s: `0:12.00`, typed as that or as seconds.
fn tc(ui: &mut Ui, w: f32, v: &mut f64, lo: f64, hi: f64) -> Response {
    let dv = egui::DragValue::new(v)
        .range(lo..=hi)
        .speed(0.02)
        .custom_formatter(|t, _| mmss(t))
        .custom_parser(|s| match s.trim().split_once(':') {
            Some((m, s)) => {
                Some(m.trim().parse::<f64>().ok()? * 60.0 + s.trim().parse::<f64>().ok()?)
            }
            None => s.trim().parse().ok(),
        });
    field(ui, w, dv)
}

/// The Edit place's plain keys pressed in a pass ([`keys`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pressed {
    pub play: bool,
    pub split: bool,
    pub delete: bool,
    pub key: bool,
    /// the playhead a frame back or on (-1, 1), with Shift a second
    pub step: Option<(f64, bool)>,
}

/// The Edit place's plain keys in input `i`, none while `busy` (`menu::busy`) and none with Cmd held (the menus'
/// keys; off macOS Ctrl, nor Alt there): Space plays or pauses, S splits, Delete deletes the selected clip (also
/// Backspace on macOS, the key its keyboards label delete; fn+delete is Delete), K adds a reframing key, ← and → move
/// the playhead a frame, with Shift a second (as Resolve).
pub fn keys(i: &egui::InputState, busy: bool) -> Pressed {
    use crate::menu::bare;
    use egui::Key as K;
    if busy {
        return Pressed::default();
    }
    let on = |k| bare(i, k).is_some();
    let arrow = |k, d| bare(i, k).map(|shift| (d, shift));
    Pressed {
        play: on(K::Space),
        split: on(K::S),
        delete: on(K::Delete) || cfg!(target_os = "macos") && on(K::Backspace),
        key: on(K::K),
        step: arrow(K::ArrowLeft, -1.0).or(arrow(K::ArrowRight, 1.0)),
    }
}

/// The source time clip `k` starts on (a freeze frame's picture).
fn src0(tl: &edit::Timeline, k: usize) -> f64 {
    let c = &tl.clips[k];
    if c.hold > 0.0 {
        c.a
    } else {
        tl.content(k, 0.0)
    }
}

impl Editor {
    /// `still`: the app's RAFT worker (`player::still`).
    pub fn new(
        g: &Arc<Gpu>,
        cx: &stitch::Ctx,
        ctx: &egui::Context,
        still: mpsc::Sender<player::Job>,
        hook: Option<Hook>,
    ) -> Editor {
        let pj = Project::new(FPS).expect("a valid frame rate");
        let x = Extra::default();
        Editor {
            saved: doc::save(&pj, &x),
            hist: vec![],
            fut: vec![],
            eh: (0, 0),
            xs: x.clone(),
            g: g.clone(),
            cx: cx.clone(),
            ctx: ctx.clone(),
            pj,
            x,
            last: (None, None),
            path: None,
            info: HashMap::new(),
            decks: vec![],
            vw: Viewer::new(g),
            thumbs: thumbs::Thumbs::new(g, cx, ctx),
            waves: sound::Waves::new(ctx),
            rows: thumbs::Rows::new(ctx),
            snd: None,
            rw: still,
            rr: mpsc::channel(),
            snap: None,
            seam: None,
            busy: false,
            raft_off: false,
            since: Instant::now(),
            pq: mpsc::channel(),
            mq: {
                let (tx, rx) = mpsc::channel();
                (None, tx, rx)
            },
            asked: HashMap::new(),
            t: 0.0,
            playing: false,
            sel: None,
            whole: false,
            key: None,
            free: None,
            pano: false,
            zoom: 60.0,
            seen: (0.0, 0.0),
            resume: false,
            vol: hook
                .as_ref()
                .map_or(1.0, |h| h.vol.unwrap_or(0.1).clamp(0.0, 1.0)),
            ease: Ease::Smooth,
            tab: Tab::Clip,
            over: false,
            eye: Eye::default(),
            low: false,
            ver: 0,
            fresh: false,
            dirty: true,
            size: [0; 2],
            drag: None,
            grp: false,
            hold: 1.0,
            pdur: 2.0,
            turns: 1.0,
            preset: 4,
            raft: true,
            err: None,
            dlg: None,
            replace: None,
            asking: false,
            dropped: false,
            then: None,
            open_at: None,
            opening: None,
            ask: None,
            hook,
            log: None,
            autoplay: false,
            settle: false,
            marks: None,
            trk: None,
            arm: false,
            from: None,
            tbox: None,
            auto: None,
            autox: None,
            beat: None,
        }
    }

    /// Starts on the editor (test hook).
    pub fn first(&self) -> bool {
        self.hook.as_ref().is_some_and(|h| h.on)
    }

    /// Its tracking or auto framing run and its auto edit stop (the window closed: their threads hold the GPU).
    pub fn stop(&self) {
        let t = self.trk.iter().map(|t| &t.t.stop);
        for s in t.chain(self.auto.iter().map(|a| &a.stop)) {
            s.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn changed(&mut self) {
        self.ver += 1;
        self.dirty = true;
        for d in &mut self.decks {
            d.k = None;
        }
        // a change that is not the drag's own ends it, also one that skipped `ed`'s halt (a moved clip ends unplaced)
        self.halt();
        if self.playing {
            self.pause();
        }
        // a shorter timeline: the playhead stays on it
        if self.t > self.pj.tl().dur() {
            self.seek(self.t);
        }
        let n = self.pj.tl().clips.len();
        if self.sel.is_some_and(|k| k >= n) {
            self.sel = n.checked_sub(1);
        }
        let paths: Vec<String> = self.clip_files();
        for p in paths {
            self.thumbs.ask(&p);
            self.waves.ask(&p);
            self.info(&p);
        }
    }

    /// Paths of the files clips use.
    fn clip_files(&self) -> Vec<String> {
        let tl = self.pj.tl();
        let mut v: Vec<String> = vec![];
        for c in &tl.clips {
            let p = &tl.files[c.file as usize].path;
            if !v.contains(p) {
                v.push(p.clone());
            }
        }
        v
    }

    /// An edit's result: on success the timeline changed.
    fn did<T>(&mut self, r: edit::Result<T>) -> Option<T> {
        match r {
            Ok(v) => {
                self.err = None;
                self.changed();
                Some(v)
            }
            Err(e) => {
                self.err = Some(e.0);
                None
            }
        }
    }

    /// An edit of the project; on success the timeline changed. An open drag ends first (`halt`).
    fn ed<T>(&mut self, f: impl FnOnce(&mut Project) -> edit::Result<T>) -> Option<T> {
        self.halt();
        let r = f(&mut self.pj);
        self.did(r)
    }

    /// Ends the open drag and its undo step, before an edit that is not its own (Delete or S mid-drag, a tracking run's
    /// keys): it names its clip, key or point by index, which may be another's afterwards (its widget's id too).
    fn halt(&mut self) {
        if self.drag.take().is_some() {
            self.ctx.stop_dragging();
            if self.grp {
                self.end();
            }
        }
    }

    /// `f` as the open drag's own work (its undo group, its edits): the drag goes on through it.
    fn own<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let d = self.drag.take();
        let r = f(self);
        self.drag = d;
        r
    }

    fn begin(&mut self) {
        self.halt();
        self.pj.begin();
        self.grp = true;
    }

    fn end(&mut self) {
        self.pj.end();
        self.grp = false;
    }

    /// Appends (or inserts before clip `at`) the whole recording of `p`; returns the clip's index.
    pub fn add(&mut self, p: &Path, at: Option<usize>) -> Result<usize, String> {
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let w = crate::library::pair(&p);
        let main = w
            .main
            .first()
            .ok_or_else(|| tr!("{file}: no full-resolution file", file = p.display()))?;
        let (rate, dur) = crate::export::probe(main)?;
        let s = main.to_string_lossy().to_string();
        let f = self.pj.file(&s, dur).map_err(|e| e.0)?;
        let (c, tl) = (Clip::new(f, 0.0, dur), self.pj.tl());
        tl.ok(&c).map_err(|e| e.0)?;
        let k = at.unwrap_or(tl.clips.len()).min(tl.clips.len());
        // a first clip brings its frame rate: one step with the insert
        let fps = tl.is_empty() && tl.out.fps != rate;
        self.begin();
        let r = match fps {
            true => self.pj.edit_out(|o| o.fps = rate),
            false => Ok(()),
        }
        .and_then(|_| self.pj.insert(k, c));
        self.end();
        r.map_err(|e| e.0)?;
        self.sel = Some(k);
        self.changed();
        Ok(k)
    }

    pub fn split(&mut self) {
        if let Some(k) = {
            let t = self.t;
            self.ed(|p| p.split(t))
        } {
            self.sel = Some(k);
        }
    }

    pub fn freeze(&mut self) {
        let h = self.hold;
        if let Some(k) = {
            let t = self.t;
            self.ed(|p| p.freeze(t, h))
        } {
            self.sel = Some(k);
        }
    }

    pub fn delete(&mut self, k: usize) {
        self.ed(|p| p.delete(k));
    }

    pub fn mv(&mut self, from: usize, to: usize) {
        if self.ed(|p| p.mv(from, to)).is_some() {
            self.sel = Some(to);
        }
    }

    /// A copy of clip `k` right after it.
    pub fn duplicate(&mut self, k: usize) {
        self.ed(|p| p.dup(k));
    }

    /// The playhead a frame back or on (`d`: -1, 1), with `second` a second (as Resolve's Shift+arrows).
    pub fn nudge(&mut self, d: f64, second: bool) {
        let dt = if second {
            1.0
        } else {
            self.pj.tl().out.fps.t(1)
        };
        self.seek(self.t + d * dt);
    }

    /// Brings the history up to date: edit's new steps, then the extras once they settle (no button held, no text
    /// being typed: a slider's drag or a text's edit is one step). A change drops the steps undone, as edit does.
    fn sync(&mut self) {
        if self.grp {
            return;
        }
        let (u, r) = self.pj.history();
        if u > self.eh.0 {
            self.fut.clear();
        }
        self.hist.extend((self.eh.0..u).map(|_| Step::Ed));
        self.eh = (u, r);
        if self.x != self.xs
            && !self.ctx.input(|i| i.pointer.any_down())
            && !self.ctx.text_edit_focused()
        {
            self.hist
                .push(Step::Ex(std::mem::replace(&mut self.xs, self.x.clone())));
            self.fut.clear();
        }
    }

    /// Undoes (`back`) or redoes step `s`; returns the step that goes the other way.
    fn flip(&mut self, s: Step, back: bool) -> Step {
        let s = match s {
            Step::Ed => {
                let ok = match back {
                    true => self.pj.undo(),
                    false => self.pj.redo(),
                };
                debug_assert!(ok, "the history is out of step with edit's log");
                self.eh = self.pj.history();
                Step::Ed
            }
            Step::Ex(x) => {
                self.xs = x.clone();
                Step::Ex(std::mem::replace(&mut self.x, x))
            }
        };
        self.free = None;
        self.changed();
        s
    }

    /// Undoes the last step; nothing mid-drag (edit would close the drag's step).
    pub fn undo(&mut self) {
        self.sync();
        if self.grp {
            return;
        }
        if let Some(s) = self.hist.pop() {
            let s = self.flip(s, true);
            self.fut.push(s);
        }
    }

    pub fn redo(&mut self) {
        self.sync();
        if self.grp {
            return;
        }
        if let Some(s) = self.fut.pop() {
            let s = self.flip(s, false);
            self.hist.push(s);
        }
    }

    /// Undo and redo depths.
    pub fn history(&self) -> (usize, usize) {
        (self.hist.len(), self.fut.len())
    }

    /// The depths with the steps not in the history yet: an edit since the last [`Editor::sync`], or extras not
    /// settled (the menus' Undo and Redo, which take them in).
    pub fn depths(&self) -> (usize, usize) {
        let new = self.pj.history().0.saturating_sub(self.eh.0) + (self.x != self.xs) as usize;
        match new {
            0 => self.history(),
            n => (self.hist.len() + n, 0),
        }
    }

    /// The track keys go on: the output timeline's or the clip's under the playhead.
    fn on(&self) -> Option<On> {
        let tl = self.pj.tl();
        match self.whole {
            true => Some(On::Out),
            false => tl.frame_at(self.t).and_then(|n| tl.find(n)).map(On::Clip),
        }
    }

    /// The view the viewer shows: the user's, or the keys' at the playhead.
    pub fn shown(&self) -> View {
        if let Some(v) = self.free {
            return v;
        }
        let tl = self.pj.tl();
        match tl.at(self.t.min(tl.dur() - 1e-6).max(0.0)) {
            Some(e) => export::view(&e.view),
            None => Look::Perspective.view(),
        }
    }

    /// Whether keys move the view at the playhead.
    fn keyed(&self) -> bool {
        let tl = self.pj.tl();
        !tl.out.view.is_empty()
            || tl
                .at(self.t.max(0.0))
                .is_some_and(|e| !e.clip.view.is_empty())
    }

    /// A key at the playhead from the viewer's view.
    pub fn key_here(&mut self) {
        let Some(on) = self.on() else {
            self.err = Some(t("The playhead is outside the timeline.").into());
            return;
        };
        let v = to_edit(&self.shown());
        if let Some(i) = {
            let (t, e) = (self.t, self.ease);
            self.ed(|p| p.key(on, t, v, e))
        } {
            (self.key, self.free) = (Some((on, i)), None);
        }
    }

    /// Tracking of subject `s` (`ai::subject` of a box in the viewer's perspective view) from the playhead to the end
    /// of its clip: the result becomes the clip's reframing keys, the viewer's view turned onto it.
    pub fn track(&mut self, s: track::Subject) -> Result<(), String> {
        let v = self.shown();
        if self.pano || look_of(&v) != Look::Perspective {
            return Err(t("Tracking: draw the box in the perspective view").into());
        }
        let (i, ..) = self
            .cur()
            .ok_or(t("Tracking: the frame at the playhead is not shown yet"))?;
        let d = &self.decks[i];
        let (k, k0) = (d.k.ok_or(t("no clip"))?.0, d.held.ok_or(t("no frame"))?.k);
        let c = self.pj.tl().clips[k].clone();
        if c.hold > 0.0 || c.rev {
            return Err(t("Tracking follows clips that play forwards").into());
        }
        let k1 = clip::frame_at(&d.s.v.times, c.b);
        let path = self.pj.tl().files[c.file as usize].path.clone();
        let f = self
            .info(&path)
            .and_then(|i| i.files.first().cloned())
            .ok_or(t("no main file"))?;
        if let Some(t) = &self.trk {
            t.t.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let (a, bb) = (c.a, c.b);
        let t = ai::Track::start(
            &self.g,
            &self.cx,
            &self.ctx,
            f,
            (self.x.stab, self.x.smooth),
            k0,
            k1,
            s,
        );
        self.trk = Some(Trk {
            t,
            k,
            path,
            a,
            b: bb,
            v: to_edit(&v),
            keyed: false,
        });
        (self.arm, self.err) = (false, None);
        Ok(())
    }

    /// Auto framing of the clip at the playhead (`ai::Track::framing` over its whole file): the result becomes the clip's
    /// reframing keys over all of it, the viewer's view turned onto it.
    pub fn frame(&mut self) -> Result<(), String> {
        let v = self.shown();
        if self.pano || !matches!(look_of(&v), Look::Perspective | Look::Panini) {
            return Err(
                t("Auto framing keys a perspective or Panini view (not the 360 frame)").into(),
            );
        }
        let tl = self.pj.tl();
        let k = (tl.at(self.t.min(tl.dur() - 1e-6).max(0.0)))
            .ok_or(t("Auto framing: no clip at the playhead"))?
            .k;
        let c = tl.clips[k].clone();
        if c.hold > 0.0 || c.rev {
            return Err(t("Auto framing frames clips that play forwards").into());
        }
        let path = tl.files[c.file as usize].path.clone();
        let f = self
            .info(&path)
            .and_then(|i| i.files.first().cloned())
            .ok_or(t("no main file"))?;
        if let Some(t) = &self.trk {
            t.t.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let st = (self.x.stab, self.x.smooth);
        let t = ai::Track::framing(&self.g, &self.cx, &self.ctx, f, st, self.aspect());
        self.trk = Some(Trk {
            t,
            k,
            path,
            a: c.a,
            b: c.b,
            v: to_edit(&v),
            keyed: false,
        });
        (self.arm, self.err) = (false, None);
        Ok(())
    }

    /// A finished run's keys onto its clip (one undo step): keys every 0.5 s from where the run started (auto framing:
    /// the clip's start) to the clip's end replace the clip's keys there.
    fn rekey(&mut self) {
        let Some(t) = self.trk.as_mut().filter(|t| !t.keyed && t.t.st().over()) else {
            return;
        };
        t.keyed = true;
        let w = crate::l10n::t(["Tracking", "Auto framing"][t.t.auto as usize]);
        match t.t.st() {
            ai::St::Done => {}
            ai::St::Failed(e) => {
                self.err = Some(format!("{w}: {e}"));
                return;
            }
            _ => return,
        }
        let (k, path, a, b) = (t.k, t.path.clone(), t.a, t.b);
        let s0 = match t.t.auto {
            true => a,
            false => (t.t.times.get())
                .and_then(|v| v.get(t.t.k0).copied())
                .unwrap_or(a),
        };
        let keys = ai::keys(&t.t, s0.max(a), b, 0.5, &t.v);
        let tl = self.pj.tl();
        if tl
            .clips
            .get(k)
            .is_none_or(|c| tl.files[c.file as usize].path != path || c.a > s0 || c.b < s0)
        {
            self.err = Some(tr!("{w}: the clip changed while it was tracked", w));
            return;
        }
        if keys.len() < 2 {
            self.err = Some(tr!("{w}: too short a track for keys", w));
            return;
        }
        let (lo, hi) = (keys[0].t, keys[keys.len() - 1].t);
        if self
            .ed(|p| {
                p.edit(k, |c| {
                    c.view
                        .retain(|x| x.t < lo - edit::GAP || x.t > hi + edit::GAP);
                    c.view.extend(keys);
                    c.view.sort_by(|x, y| x.t.total_cmp(&y.t));
                })
            })
            .is_some()
        {
            self.free = None;
        }
    }

    /// Puts an auto edit of `p` (highlights framed for the export preset, cut to the beats of the music chosen for auto
    /// edits) on the timeline once made; an empty timeline takes stabilisation `stab` (the player's) first, a timeline
    /// with clips keeps its own, which the analysis uses.
    pub fn auto(&mut self, p: &Path, stab: (gyro::Mode, f64)) {
        let f = crate::library::pair(p).main.into_iter().next();
        let Some(f) = f else {
            self.err = Some(tr!(
                "{file}: auto edit needs the main file",
                file = p.display()
            ));
            return;
        };
        if self.pj.tl().is_empty() {
            self.adopt(stab);
        }
        if let Some(a) = &self.auto {
            a.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.auto = Some(ai::Auto::start(
            &self.g,
            &self.cx,
            &self.ctx,
            f,
            (self.x.stab, self.x.smooth),
            self.aspect(),
            self.beat.clone(),
        ));
    }

    /// The export preset's flat frame, whatever the window: a flat preset's own (the viewer letterboxes to it), 16:9
    /// for a 360 one (a flat 1080p export's, as the player's `box=`).
    fn aspect(&self) -> f32 {
        match crate::export::PRESETS[self.preset] {
            (_, _, true, ..) => 16.0 / 9.0,
            (_, _, _, [w, h], ..) => w as f32 / h as f32,
        }
    }

    /// A finished auto edit's clips onto the timeline.
    fn place(&mut self) {
        let Some(a) = self.auto.take_if(|a| a.st().over()) else {
            return;
        };
        let tl = match (
            a.st(),
            a.out.lock().unwrap_or_else(|e| e.into_inner()).take(),
        ) {
            (ai::St::Done, Some(tl)) => tl,
            (st, _) => {
                if !matches!(st, ai::St::Cancelled) {
                    self.err = Some(st.line("Auto edit"));
                }
                return;
            }
        };
        match self.put(tl.clone(), a.stab) {
            Ok(_) => {
                eprintln!(
                    "x5desk editor: auto edit of {}: {} highlights, {:.2} s",
                    name(&tl.files[0].path),
                    tl.clips.len(),
                    tl.dur()
                );
                if let Some(tok) = self.autox.take() {
                    self.export(tok, true);
                }
            }
            Err(e) => self.err = Some(e),
        }
    }

    /// The clips of `tl` (of its first file; views in its frame stitched with `stab`) onto the end of the timeline as
    /// one undo step; an empty timeline takes its frame rate and `stab`. Its music, if any, becomes the timeline's,
    /// moved with the clips (earlier clips play without). Returns the first new clip's index.
    pub fn put(&mut self, tl: edit::Timeline, stab: (gyro::Mode, f64)) -> Result<usize, String> {
        let f0 = tl.files.first().ok_or(t("no file"))?;
        let empty = self.pj.tl().is_empty();
        if !empty && stab != (self.x.stab, self.x.smooth) {
            return Err(tr!(
                "These views are for {mode} stabilization, the timeline has another: set it in Reframe first",
                mode = t(gyro::MODES
                    .iter()
                    .find(|m| m.0 == stab.0)
                    .map_or("", |m| m.1))
            ));
        }
        let r = self.pj.file(&f0.path, f0.dur).and_then(|f| {
            let fps = empty && self.pj.tl().out.fps != tl.out.fps;
            let (n, t0) = (self.pj.tl().clips.len(), self.pj.tl().dur());
            self.begin();
            let mut r = match fps {
                true => self.pj.edit_out(|o| o.fps = tl.out.fps),
                false => Ok(()),
            };
            if let Some(m) = &tl.out.music
                && r.is_ok()
            {
                let mf = &tl.files[m.file as usize];
                r = self.pj.file(&mf.path, mf.dur).and_then(|file| {
                    self.pj.edit_out(|o| {
                        o.music = Some(edit::Music {
                            file,
                            offset: m.offset - t0,
                            ..m.clone()
                        })
                    })
                });
            }
            for (i, c) in tl.clips.iter().enumerate() {
                if r.is_ok() {
                    r = self.pj.insert(
                        n + i,
                        edit::Clip {
                            file: f,
                            ..c.clone()
                        },
                    );
                }
            }
            self.end();
            r.map(|_| n)
        });
        let n = self
            .did(r)
            .ok_or_else(|| self.err.clone().unwrap_or_default())?;
        if empty {
            self.adopt(stab);
        }
        (self.sel, self.free) = (Some(n), None);
        self.seek(self.pj.tl().out.fps.t(self.pj.tl().frames(n).start));
        Ok(n)
    }

    fn preset(&mut self, keys: edit::Result<Vec<Key>>) {
        let Some(on) = self.on() else { return };
        let r = keys.and_then(|k| self.pj.preset(on, self.t, &k));
        if self.did(r).is_some() {
            self.free = None;
        }
    }

    /// Moves the playhead; a keyed view follows it.
    pub fn seek(&mut self, t: f64) {
        let d = self.pj.tl().dur();
        self.t = t.clamp(0.0, d.max(0.0));
        if self.keyed() {
            self.free = None;
        }
        if self.playing {
            self.pause();
            self.play();
        }
        self.dirty = true;
    }

    pub fn play(&mut self) {
        let tl = self.pj.tl();
        if tl.is_empty() {
            return;
        }
        if self.t >= tl.dur() - tl.out.fps.t(1) {
            self.t = 0.0;
        }
        if self.keyed() {
            self.free = None;
        }
        let files = tl.files.iter().map(|f| PathBuf::from(&f.path)).collect();
        let m = sound::Mix {
            tl: tl.clone(),
            files,
            denoise: self.x.denoise,
            wind: self.x.wind,
        };
        self.snd = Some(sound::Sound::start(m, self.t, self.vol));
        self.playing = true;
        if let Some(l) = &mut self.log {
            *l = (0, Some((std::time::Instant::now(), self.t)));
        }
    }

    pub fn pause(&mut self) {
        if let (true, Some((n, Some((w, t0))))) = (self.playing, &mut self.log) {
            let (s, d) = (w.elapsed().as_secs_f64(), self.t - *t0);
            eprintln!(
                "x5desk editor: played {:.2} s of timeline in {s:.2} s, {n} frames shown ({:.1} per s), sound {}",
                d,
                *n as f64 / s.max(1e-9),
                if self.snd.as_ref().is_some_and(|s| s.live()) {
                    "on the device"
                } else {
                    "off (wall clock)"
                }
            );
            self.log = Some((0, None));
        }
        self.playing = false;
        self.snd = None;
    }

    /// Imports `p` as the music, ducked under the clips. A file whose container gives no length is decoded through on
    /// a thread to count it (a song takes about a second) and goes in once counted (`tick`).
    pub fn music(&mut self, p: &Path) -> Result<(), String> {
        self.mq.0 = None;
        let mut m = media::music::Music::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
        if m.duration > 0.0 {
            return self.song(p, m.duration);
        }
        let (tx, p) = (self.mq.1.clone(), p.to_path_buf());
        self.mq.0 = Some(p.clone());
        thread::spawn(move || {
            let (mut b, mut n) = (vec![0f32; 2 * 8192], 0usize);
            // up to the end or a read error
            while let Ok(k @ 1..) = m.read(&mut b) {
                n += k;
            }
            let _ = tx.send((p, n as f64 / media::music::RATE as f64));
        });
        Ok(())
    }

    /// Puts music file `p` of `dur` s on the timeline.
    fn song(&mut self, p: &Path, dur: f64) -> Result<(), String> {
        let f = self.pj.file(&p.to_string_lossy(), dur).map_err(|e| e.0)?;
        // a count may end mid-drag: through `ed`, which ends the drag first
        self.ed(|pj| {
            pj.edit_out(|o| {
                o.music = Some(edit::Music {
                    file: f,
                    offset: 0.0,
                    gain: 1.0,
                    duck: true,
                })
            })
        })
        .ok_or_else(|| self.err.clone().unwrap_or_default())
    }

    /// Imports `.cube` file `p` as the selected clip's look (its path is the look's id).
    pub fn cube(&mut self, p: &Path) -> Result<(), String> {
        let k = (self.sel)
            .filter(|&k| k < self.pj.tl().clips.len())
            .ok_or(t("Select a clip for the look."))?;
        let id = std::fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .to_string();
        // read again: the file may have changed since
        self.vw.cubes.remove(&id);
        Viewer::cube(&mut self.vw.cubes, &id)?;
        (self.vw.look, self.dirty) = (None, true);
        self.ed(|pj| pj.edit(k, |c| c.look = id))
            .ok_or_else(|| self.err.clone().unwrap_or_default())
    }

    pub fn save(&mut self, p: &Path) -> Result<(), String> {
        let s = doc::save(&self.pj, &self.x);
        std::fs::write(p, &s).map_err(|e| format!("{}: {e}", p.display()))?;
        (self.path, self.saved) = (Some(p.to_path_buf()), s);
        Ok(())
    }

    pub fn load(&mut self, p: &Path) -> Result<(), String> {
        let s = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let (pj, x) = doc::load(&s).map_err(|e| format!("{}: {e}", p.display()))?;
        self.take(pj, x, Some(p.to_path_buf()));
        Ok(())
    }

    /// Takes over a project: no history, the playhead at the start, no changes dropped and no Open… pick held (those
    /// were the project's it replaces).
    fn take(&mut self, pj: Project, x: Extra, path: Option<PathBuf>) {
        self.pause();
        (self.dropped, self.opening) = (false, None);
        self.saved = doc::save(&pj, &x);
        (self.pj, self.xs, self.x, self.path) = (pj, x.clone(), x, path);
        (self.hist, self.fut, self.eh, self.mq.0) = (vec![], vec![], (0, 0), None);
        (self.t, self.sel, self.key, self.free) = (0.0, None, None, None);
        self.changed();
    }

    /// A new project, with the wind filter and denoise the user set last ([`Editor::last`]).
    pub fn blank(&mut self) {
        let pj = Project::new(FPS).expect("a valid frame rate");
        let (wind, denoise) = self.last;
        let x = Extra {
            wind,
            denoise,
            ..Extra::default()
        };
        self.take(pj, x, None);
    }

    /// The project has changes not saved: it serialises the whole project (the window reads it once a pass, at the
    /// end of `App::ui`, and fresh where a project could be dropped).
    pub fn modified(&self) -> bool {
        doc::save(&self.pj, &self.x) != self.saved
    }

    /// The project's name: its file's, else Untitled.
    pub fn name(&self) -> String {
        (self.path.as_ref().and_then(|p| p.file_stem()))
            .map_or(t("Untitled").into(), |s| s.to_string_lossy().into_owned())
    }

    /// The Project popup's New or Open… (`r`): with changes not saved only asked for (`replace`: the window asks the
    /// unsaved project's question first, then goes on to it, `unsaved.rs`), else a new project or Open…'s dialog at
    /// once (refused while another is up, [`Editor::open_dialog`]). A close is the window's own (`App::logic`): nothing
    /// here.
    pub fn want(&mut self, r: crate::unsaved::Route) {
        use crate::unsaved::Route;
        match r {
            Route::Close => {}
            _ if self.modified() => self.replace = Some(r),
            Route::New => self.blank(),
            Route::Open => _ = self.open_dialog(),
        }
    }

    /// Open Project…'s dialog after the unsaved project's question; one the user opened counts (its pick asks again
    /// only about changes made after this). False, with `err` saying so, while another of the editor's dialogs is up
    /// (Linux, Windows: their dialogs leave the window usable).
    pub fn open_dialog(&mut self) -> bool {
        self.other(Dlg::Open) && {
            self.dialog(Dlg::Open);
            true
        }
    }

    /// Save As for the unsaved project's question: its dialog, its pick taken on any place ([`Editor::saved_as`] then
    /// says whether it saved); one the user opened counts. False, as [`Editor::open_dialog`], while another is up.
    pub fn save_as(&mut self) -> bool {
        self.other(Dlg::Save) && {
            self.dialog(Dlg::Save);
            self.then = Some(None);
            true
        }
    }

    /// The menus' Add Recording…: the media list's "+" dialog; refused, `err` saying so, while another of the editor's
    /// dialogs is up (as [`Editor::open_dialog`]).
    pub fn add_dialog(&mut self) {
        if self.other(Dlg::Add) {
            self.dialog(Dlg::Add)
        }
    }

    /// The menus' Save Project As… (and Save on an untitled project): the Project popup's Save as… dialog; refused
    /// as [`Editor::add_dialog`].
    pub fn save_dialog(&mut self) {
        if self.other(Dlg::Save) {
            self.dialog(Dlg::Save)
        }
    }

    /// No dialog of the editor's but `d` is up; else false, `err` saying so.
    fn other(&mut self, d: Dlg) -> bool {
        let free = self.dlg.as_ref().is_none_or(|x| x.0 == d);
        if !free {
            self.err = Some(t("Close the other file dialog first.").into());
        }
        free
    }

    /// Once [`Editor::save_as`]'s dialog picked: whether it saved (its dialog cancelled, or the save failed with
    /// `err` set: not); then none.
    pub fn saved_as(&mut self) -> Option<bool> {
        self.then.take_if(|t| t.is_some()).flatten()
    }

    /// The export job of the timeline.
    pub fn job(&self) -> Result<Tl, String> {
        let tl = self.pj.tl();
        if tl.is_empty() {
            return Err(t("The timeline is empty.").into());
        }
        if tl.clips.iter().any(|c| c.rev && c.hold == 0.0) {
            return Err(t("Reversed clips do not export yet.").into());
        }
        let music = tl.out.music.as_ref().map(|m| m.file as usize);
        let files: Vec<Vec<PathBuf>> = (tl.files.iter().enumerate())
            .map(|(i, f)| match Some(i) == music {
                true => vec![PathBuf::from(&f.path)],
                false => crate::library::pair(Path::new(&f.path)).main,
            })
            .collect();
        // a clip of a proxy or another file with no main file beside it: nothing to render it from (the export's
        // face pass reads a clip's main files)
        if let Some(c) = tl.clips.iter().find(|c| files[c.file as usize].is_empty()) {
            let p = &tl.files[c.file as usize].path;
            return Err(tr!("{file}: no full-resolution file", file = name(p)));
        }
        let mut cubes = HashMap::new();
        let looks = (tl.clips.iter())
            .filter(|c| !c.look.is_empty())
            .map(|c| Viewer::cube(&mut cubes, &c.look).map(|q| (c.look.clone(), q)))
            .collect::<Result<_, String>>()?;
        let over = (self.x.over.iter())
            .map(|o| Ok((o.image()?, o.place, o.opacity)))
            .collect::<Result<_, String>>()?;
        Ok(Tl {
            name: self
                .path
                .as_ref()
                .and_then(|p| p.file_stem())
                .map_or("timeline".into(), |s| s.to_string_lossy().into()),
            tl: tl.clone(),
            files,
            looks,
            over,
            denoise: self.x.denoise,
            wind: self.x.wind,
            stab: self.x.stab,
            smooth: self.x.smooth,
        })
    }

    /// Hands the timeline over with `tok` (`export::parse`: a preset key and options): for the Export sheet, or
    /// (`now`, the test hooks) queued at once.
    pub fn export(&mut self, tok: String, now: bool) {
        match self.job() {
            Ok(j) => self.ask = Some((j, tok, now)),
            Err(e) => self.err = Some(e),
        }
    }

    /// "Export timeline": the Export sheet with the preset the viewer frames for and the seam.
    pub fn sheet(&mut self) {
        let k = crate::export::PRESETS[self.preset].0;
        self.export(
            format!("{k}{}", if self.raft { "" } else { ":noraft" }),
            false,
        );
    }

    /// What the Effects tab works on: the selected clip's recording (seen as the viewer shows it, stabilised as the
    /// timeline is) and the clip's source span, its range; none for a freeze frame (a span of no length).
    pub fn spec(&self) -> Option<(Spec, [f64; 2])> {
        let tl = self.pj.tl();
        let c = tl.clips.get(self.sel?).filter(|c| c.hold == 0.0)?;
        let f = &tl.files[c.file as usize];
        let v = self.shown();
        // the main files as the clip's file opened (listing its folder every frame would cost)
        let files = (self.info.get(&f.path))
            .and_then(|i| i.as_ref().ok())
            .map_or(vec![], |i| i.files.clone());
        let s = Spec {
            files,
            photo: false,
            dur: f.dur,
            t: tl.to_track(On::Clip(self.sel?), self.t).unwrap_or(c.a),
            view: v,
            eye: eye_of(&v, self.eye),
            stab: self.x.stab,
            smooth: self.x.smooth,
            follow: None,
            faces: false,
            plates: false,
        };
        Some((s, [c.a, c.b]))
    }

    /// The editor's last tracking run and auto framing run, for the Effects tab (it takes those of its recording).
    pub fn runs(&self) -> [Option<Arc<ai::Track>>; 2] {
        let t = self.trk.as_ref().map(|t| t.t.clone());
        let auto = t.as_ref().is_some_and(|t| t.auto);
        [t.clone().filter(|_| !auto), t.filter(|_| auto)]
    }

    /// The Effects tab's editing preset `tl` (one clip of the selected clip's recording, views in stabilisation `st`)
    /// in place of the selected clip, as one undo step.
    pub fn replace(&mut self, tl: edit::Timeline, st: (gyro::Mode, f64)) {
        let Some(k) = self.sel.filter(|&k| k < self.pj.tl().clips.len()) else {
            return;
        };
        if st != (self.x.stab, self.x.smooth) {
            self.err =
                Some(t("These views are for another stabilization than the timeline's").into());
            return;
        }
        let file = self.pj.tl().clips[k].file;
        let v = (tl.clips.into_iter()).map(|c| Clip { file, ..c }).collect();
        self.shot(k, Ok(v));
    }

    /// A file dropped on the Edit place: music by its extension, else a recording onto the timeline's end.
    pub fn dropped(&mut self, p: &Path) {
        let e = (p.extension().and_then(|e| e.to_str())).map(str::to_ascii_lowercase);
        let r = match e.as_deref() {
            Some(e) if e != "mp4" && MUSIC.contains(&e) => self.music(p),
            _ => self.add(p, None).map(drop),
        };
        if let Err(e) = r {
            self.err = Some(e);
        }
    }

    fn pkey(&self) -> PoseKey {
        (self.x.stab, self.x.smooth.to_bits())
    }

    /// The file's info, opened on first use; asks for its poses for the stabilisation setting unless they are in or
    /// being made (a thread making another setting's asks again when it is done).
    fn info(&mut self, p: &str) -> Option<&Info> {
        if !self.info.contains_key(p) {
            let mut i = Info::open(p);
            if let Err(e) = &i {
                self.err = Some(format!("{}: {e}", name(p)));
            }
            if let (Ok(i), Some(m)) = (&mut i, &self.marks) {
                i.marks = m.clone();
            }
            self.info.insert(p.into(), i);
        }
        let key = self.pkey();
        if let (Some(lock), Some(Ok(i))) = (key.0, self.info.get(p))
            && !i.posed(key)
            && !self.asked.contains_key(p)
        {
            self.asked.insert(p.into(), key);
            let (tx, path, ctx, s, g, cx) = (
                self.pq.0.clone(),
                p.to_string(),
                self.ctx.clone(),
                self.x.smooth,
                self.g.clone(),
                self.cx.clone(),
            );
            crate::gpu::spawn("editor poses", move || {
                // the forward view: the clip's analysis first (kept for the process)
                let fwd = match lock {
                    stab::Lock::Forward => {
                        let f = [PathBuf::from(&path)];
                        let stop = std::sync::atomic::AtomicBool::new(false);
                        export::travel(&g, &cx, &f, &stop, &mut |_, _| {}).map(drop)
                    }
                    _ => Ok(()),
                };
                let r = fwd
                    .and_then(|_| effects::Clip::open(Path::new(&path)))
                    .and_then(|c| {
                        c.poses(lock, s)
                            .ok_or(crate::l10n::t("no IMU record to stabilize with").into())
                    });
                let _ = tx.send((path, key, r));
                ctx.request_repaint();
            })
            .expect("editor poses thread");
        }
        self.info.get(p)?.as_ref().ok()
    }

    /// Every frame on the editor (`shown`), else it pauses: replies, the clock, the frame due. The test hook sets up
    /// either way: the Effects tab's hooks (`lab=`) wait on the player's tracking with the editor hidden; so does the
    /// unsaved project's Save As take its pick (`unsaved.rs`).
    pub fn tick(&mut self, shown: bool) {
        if let Some(h) = self.hook.take() {
            (self.log, self.settle) = (Some((0, None)), true);
            self.apply(h);
        }
        if !shown {
            if self.playing {
                self.pause();
            }
            // the unsaved project's question waits for its Save As whatever place shows: the save needs none
            if self.then == Some(None) {
                self.pick()
            }
            return;
        }
        self.thumbs.tick();
        self.waves.tick();
        self.rows.tick();
        // the music counted, unless another import came since
        while let Ok((p, d)) = self.mq.2.try_recv() {
            if self.mq.0.as_ref() == Some(&p) {
                self.mq.0 = None;
                if let Err(e) = self.song(&p, d) {
                    self.err = Some(e);
                }
            }
        }
        // a drag whose widget went away saw no end: it ends after the button's release (the release's frame still
        // reports a widget's end to it)
        if !self
            .ctx
            .input(|i| i.pointer.any_down() || i.pointer.any_released())
        {
            if matches!(self.drag, Some(Drag::Slider(_))) {
                self.drag = None;
            }
            if self.grp {
                self.end();
            }
        }
        self.sync();
        while let Ok((p, k, r)) = self.pq.1.try_recv() {
            self.asked.remove(&p);
            if k != self.pkey() {
                // the setting changed meanwhile: its poses next
                self.info(&p);
                continue;
            }
            if let Err(e) = &r {
                self.err = Some(tr!("{file}: stabilization: {e}", file = name(&p), e));
            }
            if let Some(Ok(i)) = self.info.get_mut(&p) {
                i.poses = Some((k, r.map(Into::into)));
            }
            self.dirty = true;
        }
        while let Ok(r) = self.rr.1.try_recv() {
            self.busy = false;
            match r {
                Ok((k, t)) => {
                    self.seam = Some((k, self.cx.pano(&t.create_view(&Default::default()))));
                    self.dirty = true;
                }
                Err(e) => {
                    self.err = Some(tr!("RAFT stitch: {e}", e));
                    self.raft_off = true;
                }
            }
        }
        self.pick();
        if self.playing {
            let d = self.pj.tl().dur();
            if let Some(s) = &self.snd {
                self.t = s.now();
                if let Some(e) = s.err() {
                    self.err = Some(e);
                }
            }
            if self.t >= d {
                self.pause();
                self.t = d;
            }
            self.ctx.request_repaint();
        }
        self.schedule();
        // paused on a frame for a moment (its poses in): its RAFT stitch
        if !self.playing
            && !self.busy
            && !self.raft_off
            && self.posed()
            && let Some((i, o, k)) = self.cur()
            && self.decks[i].want.is_none()
            && self.seam.as_ref().is_none_or(|s| s.0 != k)
        {
            match self.since.elapsed() >= Duration::from_millis(150) {
                true => {
                    let d = &self.decks[i];
                    let h = d.held.expect("a frame shown");
                    let j = (d.s).job(&self.g, &h, o.rs, k, &mut self.snap, &self.rr.0, &self.ctx);
                    match self.rw.send(j) {
                        Ok(()) => self.busy = true,
                        Err(_) => self.raft_off = true,
                    }
                }
                false => self.ctx.request_repaint_after(Duration::from_millis(150)),
            }
        }
        if self.autoplay && !self.playing && self.settled() {
            self.autoplay = false;
            self.play();
        }
        // test hook: the set-up's frame shown with its RAFT stitch (the first one, burn tuning its kernels, would hold
        // a close's teardown up past its bound)
        if self.settle && self.settled() {
            self.settle = false;
            eprintln!("x5desk editor: settled")
        }
        self.rekey();
        self.place();
        // the hook's box is in the preset's frame, not in the viewer's picture: under a 360 preset that is the viewer's
        // rect, shaped by the window's size and layout
        if self.tbox.is_some() && self.settled() {
            let s = ai::subject(&self.shown(), self.aspect(), self.tbox.take().unwrap());
            let [y, x] = track::yaw_pitch(s.dir);
            eprintln!(
                "x5desk editor: box: subject at yaw {y:.2}°, pitch {x:.2}°, {:.2}° × {:.2}°",
                s.size.x, s.size.y
            );
            if let Err(e) = self.track(s) {
                eprintln!("x5desk editor: box: {e}");
                self.err = Some(e);
            }
        }
        if self.trk.as_ref().is_some_and(|t| !t.t.st().over()) || self.auto.is_some() {
            self.ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Positions the decks: the clip at the playhead, and while playing the next clip's first frame ahead of the cut.
    fn schedule(&mut self) {
        let tl = self.pj.tl();
        if tl.is_empty() {
            return;
        }
        let t = self.t.min(tl.dur() - 0.5 * tl.out.fps.t(1)).max(0.0);
        let Some(e) = tl.at(t) else { return };
        let (k, src, path) = (e.k, e.src, tl.files[e.clip.file as usize].path.clone());
        let next = (self.playing && k + 1 < tl.clips.len())
            .then(|| {
                let t1 = tl.out.fps.t(tl.frames(k + 1).start);
                (t1 - t < 1.0).then(|| {
                    (
                        k + 1,
                        src0(tl, k + 1),
                        tl.files[tl.clips[k + 1].file as usize].path.clone(),
                    )
                })
            })
            .flatten();
        let Some(i) = self.deck(k, &path, src, None) else {
            return;
        };
        let (g, ver) = (self.g.clone(), self.ver);
        let d = &mut self.decks[i];
        d.k = Some((k, ver));
        let kf = clip::frame_at(&d.s.v.times, src);
        if !self.playing || d.held.is_some_and(|h| h.k > kf) || d.pos().is_none_or(|p| p + 30 < kf)
        {
            d.seek(&g, kf);
        }
        let new = d.take(&g, src);
        // a seek target queued is shown once decoded: the media thread wakes the UI when it queues, not after
        if d.want.is_some() && d.s.v.queued() {
            self.ctx.request_repaint_after(Duration::from_millis(4));
        }
        self.fresh |= new;
        if new {
            self.since = Instant::now();
        }
        if let (true, Some(l)) = (new && self.playing, &mut self.log) {
            l.0 += 1;
        }
        if let Some((k1, s1, p1)) = next {
            let ver = self.ver;
            let cont = self.decks[i].path == p1
                && self.decks[i].near(clip::frame_at(&self.decks[i].s.v.times, s1));
            if !cont
                && !self.decks.iter().any(|d| d.k == Some((k1, ver)))
                && let Some(j) = self.deck(k1, &p1, s1, Some(i))
            {
                let d = &mut self.decks[j];
                d.k = Some((k1, ver));
                let kf = clip::frame_at(&d.s.v.times, s1);
                d.seek(&g, kf);
            }
        }
        if let Some(e) = self.decks.iter().find_map(|d| d.s.v.err()) {
            self.err = Some(e);
        }
    }

    /// A deck for clip `k` of file `path` at source time `src`, not deck `keep`: the one serving it, one of the file
    /// at that frame, a few frames before, else a free or the other deck, reopened on the file if needed.
    fn deck(&mut self, k: usize, path: &str, src: f64, keep: Option<usize>) -> Option<usize> {
        let ver = self.ver;
        let ok = |i: usize| Some(i) != keep;
        if let Some(i) = (0..self.decks.len()).find(|&i| ok(i) && self.decks[i].k == Some((k, ver)))
        {
            return Some(i);
        }
        // of the file: showing the frame at once, decoding on from a few frames before (a split clip playing on),
        // else seeking
        let mine = |i: usize, m: u8| {
            let d = &self.decks[i];
            let kf = clip::frame_at(&d.s.v.times, src);
            let held = d.want.is_none() && d.held.is_some_and(|h| h.k == kf);
            ok(i) && d.path == path && [held, d.near(kf), true][m as usize]
        };
        let n = self.decks.len();
        if let Some(i) = (0..3).find_map(|m| (0..n).find(|&i| mine(i, m))) {
            return Some(i);
        }
        // else a new deck, or one that serves nothing now
        let i = match n < DECKS {
            true => None,
            false => (0..n)
                .find(|&i| ok(i) && self.decks[i].k.is_none_or(|x| x.1 != ver))
                .or_else(|| (0..n).find(|&i| ok(i))),
        };
        // the old deck goes off the UI thread: joining its media thread and freeing its rings (which waits for the
        // GPU's queue) took ≈ 50 ms there, frames lost at a cut. Its frame goes unreleased: the ring goes with it, and
        // a release staged now could ride another thread's submit past the ring's end.
        if let Some(i) = i {
            let mut d = self.decks.remove(i);
            d.held = None;
            crate::gpu::spawn("deck drop", move || drop(d)).expect("deck drop thread");
        }
        self.info(path)?;
        let inf = self.info.get(path)?.as_ref().ok()?;
        match Deck::open(&self.g, &self.cx, path, inf, &self.ctx) {
            Ok(d) => {
                self.decks.push(d);
                Some(self.decks.len() - 1)
            }
            Err(e) => {
                self.err = Some(format!("{}: {e}", name(path)));
                None
            }
        }
    }

    /// The deck showing the playhead's clip, its frame's pose and RAFT key.
    fn cur(&self) -> Option<(usize, Pose, player::Key)> {
        let tl = self.pj.tl();
        let e = tl.at(self.t.min(tl.dur() - 0.5 * tl.out.fps.t(1)).max(0.0))?;
        let i = (self.decks.iter()).position(|d| d.k == Some((e.k, self.ver)))?;
        let (d, key) = (&self.decks[i], self.pkey());
        let h = d.held?;
        let o = self.info.get(&d.path)?.as_ref().ok()?.pose(h.k, key);
        Some((i, o, (d.s.id, h.k, o.rs[0] != glam::Vec3::ZERO)))
    }

    /// Nothing pending: not playing, the frame at the playhead shown (with its RAFT stitch), thumbnails and poses in,
    /// no export to hand over.
    pub fn idle(&self) -> bool {
        !self.autoplay
            && !self.playing
            && self.settled()
            && self.auto.is_none()
            && self.tbox.is_none()
            && self.trk.as_ref().is_none_or(|t| t.keyed)
    }

    fn settled(&self) -> bool {
        let tl = self.pj.tl();
        let shown = tl.is_empty()
            || self.decks.iter().any(|d| {
                d.k.is_some_and(|x| x.1 == self.ver) && d.held.is_some() && d.want.is_none()
            });
        let raft = self.raft_off
            || (self.cur()).is_none_or(|c| self.seam.as_ref().is_some_and(|s| s.0 == c.2));
        self.hook.is_none()
            && shown
            && self.posed()
            && raft
            && !self.thumbs.busy()
            && !self.waves.busy()
            && !self.rows.busy()
            && self.ask.is_none()
            && self.mq.0.is_none()
            && !self.fresh
    }

    /// Every clip's file has its poses for the stabilisation setting (or they failed, or it has no info).
    fn posed(&self) -> bool {
        let (tl, key) = (self.pj.tl(), self.pkey());
        tl.clips.iter().all(|c| {
            (self.info.get(&tl.files[c.file as usize].path))
                .is_none_or(|i| i.as_ref().map_or(true, |i| i.posed(key)))
        })
    }

    fn apply(&mut self, h: Hook) {
        self.marks = (!h.marks.is_empty()).then(|| h.marks.clone());
        let mut r = Ok(());
        if let Some(p) = &h.project {
            r = self.load(p);
        }
        for p in &h.add {
            if r.is_ok() {
                r = self.add(p, None).map(|_| ());
            }
        }
        for _ in 0..h.undo {
            self.undo();
        }
        for _ in 0..h.redo {
            self.redo();
        }
        if let Some(t) = h.at {
            self.seek(t);
        }
        if let Some(k) = h.sel {
            self.sel = Some(k);
        }
        if let Some((t, o)) = h.tab {
            (self.tab, self.over) = (t, o);
        }
        self.pano |= h.pano;
        self.tbox = h.tbox;
        if let Some(k) = &h.preset {
            match crate::export::PRESETS.iter().position(|p| p.0 == k) {
                Some(i) => self.preset = i,
                None => r = r.and(Err(format!("no preset {k}"))),
            }
        }
        if let (Some(p), true) = (&h.save, r.is_ok()) {
            r = self.save(p);
        }
        match r {
            Err(e) => {
                eprintln!("x5desk editor: {e}");
                self.err = Some(e);
            }
            Ok(()) => {
                self.sync();
                let (u, d) = self.history();
                let tl = self.pj.tl();
                let spans: Vec<_> = (0..tl.clips.len()).map(|k| tl.frames(k)).collect();
                eprintln!(
                    "x5desk editor: {} clips, {} frames ({:.3} s) at {}/{}, undo {u} redo {d}; clip frames {spans:?}",
                    tl.clips.len(),
                    tl.len(),
                    tl.dur(),
                    tl.out.fps.num,
                    tl.out.fps.den
                );
            }
        }
        if let Some(tok) = h.export {
            self.export(tok, true);
            if let Some(e) = &self.err {
                eprintln!("x5desk editor: export: {e}");
            }
        }
        self.autoplay = h.play;
    }

    fn dialog(&mut self, d: Dlg) {
        // Open…'s pick asks first about changes made from here on ([`Editor::pick`])
        if d == Dlg::Open && self.dlg.as_ref().is_none_or(|x| x.0 == d) {
            self.open_at = Some(doc::save(&self.pj, &self.x))
        }
        if self.dlg.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let dir = self
            .path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        // the portal dialog blocks: off the UI thread
        thread::spawn(move || {
            let mut f = rfd::FileDialog::new();
            if let Some(d) = dir {
                f = f.set_directory(d);
            }
            let p = match d {
                Dlg::Add => f.add_filter(t("X5 video"), &["insv", "mp4"]).pick_file(),
                Dlg::Open => f
                    .add_filter(t("X5Desk project"), &["xoedit", "x5edit"])
                    .pick_file(),
                Dlg::Save => f
                    .add_filter(t("X5Desk project"), &["xoedit"])
                    .set_file_name("project.xoedit")
                    .save_file(),
                Dlg::Music | Dlg::Beat => f.add_filter(t("Music"), &MUSIC).pick_file(),
                Dlg::Png | Dlg::Nadir => f.add_filter(t("PNG"), &["png"]).pick_file(),
                Dlg::Cube => f.add_filter(t("Cube LUT"), &["cube"]).pick_file(),
            };
            let _ = tx.send(p);
            ctx.request_repaint();
        });
        self.dlg = Some((d, rx));
    }

    /// The editor's dialog's pick once it came: what it does done; for the unsaved project's Save As whether it saved
    /// ([`Editor::saved_as`]). Open…'s, while the project has changes not saved made since its dialog opened (Linux
    /// and Windows leave the window usable under it), is held (`opening`) for the unsaved project's question
    /// (`replace`), loaded once that goes on (`unsaved.rs`).
    fn pick(&mut self) {
        if let Some((d, r)) = &self.dlg
            && let Ok(p) = r.try_recv()
        {
            let d = *d;
            self.dlg = None;
            let at = self.open_at.take();
            let ok = match p {
                Some(p) if d == Dlg::Open && self.since(at) => {
                    (self.opening, self.replace) = (Some(p), Some(crate::unsaved::Route::Open));
                    false
                }
                Some(p) => self.picked(d, &p),
                None => false,
            };
            if d == Dlg::Save && self.then == Some(None) {
                self.then = Some(Some(ok))
            }
        }
    }

    /// The project has changes not saved other than those it had as `at` (as Open…'s dialog found it: none, or those
    /// the unsaved project's Don't Save let go).
    fn since(&self, at: Option<String>) -> bool {
        let now = doc::save(&self.pj, &self.x);
        now != self.saved && Some(now) != at
    }

    /// Dialog `d` picked `p`: whether what it does went through (else `err` says why).
    fn picked(&mut self, d: Dlg, p: &Path) -> bool {
        let r = match d {
            Dlg::Add => self.add(p, None).map(|_| ()),
            Dlg::Open => self.load(p),
            Dlg::Save => self.save(p),
            Dlg::Music => self.music(p),
            Dlg::Beat => media::music::Music::open(p)
                .map(|_| self.beat = Some(p.to_path_buf()))
                .map_err(|e| format!("{}: {e}", p.display())),
            Dlg::Cube => self.cube(p),
            Dlg::Png | Dlg::Nadir => {
                let s = p.to_string_lossy().to_string();
                self.x.over.push(Over {
                    pic: Pic::Png(s),
                    place: match d {
                        Dlg::Nadir => fx::Place::Sphere {
                            yaw: 0.0,
                            pitch: -90.0,
                            fov: 40.0,
                            roll: 0.0,
                        },
                        _ => fx::Place::Flat {
                            at: [0.88, 0.1],
                            w: 0.15,
                            rot: 0.0,
                        },
                    },
                    opacity: 0.9,
                });
                self.dirty = true;
                Ok(())
            }
        };
        let ok = r.is_ok();
        if let Err(e) = r {
            self.err = Some(e);
        }
        ok
    }

    /// The Edit place; `media`: the library's videos (drag them onto the timeline); `lab`: the Effects tab's effects,
    /// `set`: the Export sheet's settings they export with.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        rs: &RenderState,
        media: &[PathBuf],
        lab: &mut Lab,
        set: crate::export::Set,
    ) {
        // the plain keys (Undo and Redo are the menus', `menu.rs`)
        let busy = crate::menu::busy(ui.ctx());
        let p = ui.input(|i| keys(i, busy));
        if p.play {
            if self.playing {
                self.pause()
            } else {
                self.play()
            }
        }
        if p.split {
            self.split();
        }
        if let (true, Some(k)) = (p.delete, self.sel) {
            self.delete(k);
        }
        if p.key {
            self.key_here();
        }
        if let Some((d, second)) = p.step {
            self.nudge(d, second);
        }
        // the preview quality changed (here or in a player): the decks open again at the new size
        if self.decks.iter().any(|d| d.div != deck::preview_div()) {
            self.decks.clear();
            (self.seam, self.fresh, self.dirty) = (None, true, true);
        }
        // a low window (a laptop's at zoom 1, the 1440 × 900 design's at 0.6 would not be): less room around
        self.low = ui.available_height() < 600.0;
        let m = if self.low { 8 } else { 12 };
        egui::Panel::top("ed bar")
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(20, m)))
            .show(ui, |ui| self.bar(ui));
        egui::Panel::bottom("ed timeline")
            .resizable(false)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin {
                left: 16,
                right: 16,
                top: m - 4,
                bottom: m + 2,
            }))
            .show(ui, |ui| self.timeline(ui));
        let wide = ui.available_width() >= 1200.0;
        egui::Panel::left("ed media")
            .resizable(false)
            .exact_size(if wide { 220.0 } else { 200.0 })
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 14)))
            .show(ui, |ui| self.media(ui, media));
        egui::Panel::right("ed inspector")
            .resizable(false)
            .exact_size(if wide { 320.0 } else { 280.0 })
            .frame(egui::Frame::new().fill(PANEL))
            .show(ui, |ui| self.inspector(ui, lab, set));
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::Panel::bottom("ed transport")
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(VIDEO).inner_margin(egui::Margin {
                    left: 16,
                    right: 16,
                    top: 4 - 2 * self.low as i8,
                    bottom: 10 - 4 * self.low as i8,
                }))
                .show(ui, |ui| self.transport(ui));
            egui::CentralPanel::no_frame().show(ui, |ui| self.viewer(ui, rs, lab));
        });
    }

    /// The bar: the project (a click opens New, Open…, Save, Save as…), undo and redo; Flat | 360, the export preset
    /// the viewer frames for (and the export's RAFT seam), Export….
    fn bar(&mut self, ui: &mut Ui) {
        let tl = self.pj.tl();
        let (n, fps) = (
            tl.clips.len(),
            tl.out.fps.num as f64 / tl.out.fps.den as f64,
        );
        let title = self.name();
        let sub = trn!(
            n,
            "{n} clip · {len} · {state}",
            "{n} clips · {len} · {state}",
            n,
            len = mmss(tl.dur()),
            state = t(if self.modified() {
                "not saved"
            } else {
                "saved"
            })
        );
        let ((u, r), cmd) = (
            self.history(),
            if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Ctrl"
            },
        );
        ui.horizontal(|ui| {
            let a = ui.painter().layout_no_wrap(title, semibold(15.0), TEXT);
            let b = ui.painter().layout_no_wrap(sub, FontId::proportional(12.0), QUIET);
            let w = a.size().x.max(b.size().x) + 12.0;
            let (pr, res) = ui.allocate_exact_size(vec2(w, 38.0), Sense::click());
            res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t("Project")));
            let p = ui.painter();
            if res.hovered() || res.has_focus() {
                p.rect_filled(pr, 7.0, SURFACE);
            }
            let (ah, y) = (a.size().y, pr.center().y - (a.size().y + b.size().y + 1.0) / 2.0);
            p.galley(pos2(pr.left() + 6.0, y), a, TEXT);
            p.galley(pos2(pr.left() + 6.0, y + ah + 1.0), b, QUIET);
            let at = self.path.as_ref().map_or(t("Not saved yet").into(), |p| p.display().to_string());
            let fps = format_args!("{fps:.2}");
            let res = (res.on_hover_text(tr!("{at} · {fps} fps\nNew, Open…, Save, Save as…", at, fps)))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            // the test hook's presses by name (`press=`): `project` opens the popup, `project-new` its New,
            // `project-open` its Open…
            if press::hit("project") {
                egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&res))
            }
            egui::Popup::menu(&res).show(|ui| {
                // with changes not saved the window asks first ([`Editor::want`]); neither while it asks
                use crate::unsaved::Route;
                let free = !self.asking;
                if ui.add_enabled(free, egui::Button::new(t("New"))).clicked()
                    || (free && press::hit("project-new"))
                {
                    ui.close();
                    self.want(Route::New)
                }
                if ui.add_enabled(free, egui::Button::new(t("Open…"))).clicked()
                    || (free && press::hit("project-open"))
                {
                    ui.close();
                    self.want(Route::Open)
                }
                if ui.add_enabled(self.path.is_some(), egui::Button::new(t("Save"))).clicked()
                    && let Some(p) = self.path.clone()
                    && let Err(e) = self.save(&p)
                {
                    self.err = Some(e);
                }
                if ui.button(t("Save as…")).clicked() {
                    self.dialog(Dlg::Save);
                }
            });
            ui.add_space(6.0);
            if square(ui, UNDO, 34.0, &tr!("Undo ({cmd}+Z), {u} steps", cmd, u), u > 0).clicked() {
                self.undo();
            }
            if square(ui, REDO, 34.0, &tr!("Redo ({cmd}+Shift+Z), {r} steps", cmd, r), r > 0).clicked() {
                self.redo();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let some = !self.pj.tl().is_empty();
                if btn(ui, Some(viewer::EXPORT), "Export…", true, false, None, some)
                    .on_hover_text(t("The Export sheet for the timeline, with the preset the viewer frames for"))
                    .on_disabled_hover_text(t("The timeline is empty"))
                    .clicked()
                {
                    self.sheet();
                }
                egui::ComboBox::from_id_salt("ed preset")
                    .selected_text(t(PRESETS[self.preset].1))
                    .height(400.0)
                    .show_ui(ui, |ui| {
                        for (i, p) in PRESETS.iter().enumerate() {
                            ui.selectable_value(&mut self.preset, i, t(p.1));
                        }
                        ui.separator();
                        let tip = "Optical-flow seams on every exported frame (slower); off: the template seam";
                        if viewer::row(ui, "RAFT seam", self.raft, tip) {
                            self.raft = !self.raft;
                        }
                    })
                    .response
                    .on_hover_text(t("The export preset the viewer frames for"));
                ui.allocate_ui(vec2(112.0, 36.0), |ui| {
                    ui.set_width(112.0);
                    let tips = ["The export preset's flat frame", "The whole sphere, as a 360 export renders it"];
                    let cur = Some(self.pano as usize);
                    if let Some(i) = viewer::seg(ui, "ed frame", &["Flat", "360"], cur, 2, 13.0, &tips)
                        && self.pano != (i == 1)
                    {
                        (self.pano, self.dirty) = (i == 1, true);
                    }
                });
            });
        });
    }

    /// Media: the timeline's recordings, then the library's (`media`), with the camera's thumbnail, the time each
    /// started recording and its length; drag one onto the timeline, double-click to append it, right-click for Auto
    /// edit. Under them the music auto edits cut to.
    fn media(&mut self, ui: &mut Ui, media: &[PathBuf]) {
        let tl = self.pj.tl();
        let on = (self.sel.and_then(|k| tl.clips.get(k)))
            .map(|c| PathBuf::from(&tl.files[c.file as usize].path));
        let mut list: Vec<PathBuf> = self.clip_files().into_iter().map(PathBuf::from).collect();
        for p in media {
            if !list.iter().any(|q| q.file_name() == p.file_name()) {
                list.push(p.clone());
            }
        }
        let (mut add, mut auto, mut pick) = (None, None, false);
        egui::ScrollArea::vertical()
            .id_salt("ed media")
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    caps(ui, "Media");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        pick = square(ui, PLUS, 28.0, "Add a recording to the timeline…", true).clicked();
                    });
                });
                for p in &list {
                    let w = ui.available_width();
                    let picked = on.as_ref() == Some(p);
                    let rows = &mut self.rows;
                    let r = ui.dnd_drag_source(egui::Id::unique(("ed media", p)), p.clone(), |ui| {
                        let (r, res) = ui.allocate_exact_size(vec2(w, 54.0), Sense::click());
                        let pt = ui.painter();
                        if picked || res.hovered() {
                            pt.rect_filled(r, 8.0, if picked { RAISED } else { SURFACE });
                        }
                        let th = Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(84.0, 42.0));
                        let row = rows.get(p);
                        match row.and_then(|x| x.0.as_ref()) {
                            // the picture cut to the row's 2:1
                            Some(t) => {
                                let a = t.aspect_ratio() / 2.0;
                                let (x, y) = match a > 1.0 {
                                    true => ((1.0 - 1.0 / a) / 2.0, 0.0),
                                    false => (0.0, (1.0 - a) / 2.0),
                                };
                                egui::Image::new((t.id(), th.size()))
                                    .uv(Rect::from_min_max(pos2(x, y), pos2(1.0 - x, 1.0 - y)))
                                    .corner_radius(5)
                                    .paint_at(ui, th);
                            }
                            None => {
                                pt.rect_filled(th, 5.0, VIDEO);
                            }
                        }
                        let x = th.right() + 10.0;
                        let tw = r.right() - x - 4.0;
                        let g = pt.layout(row_name(p), medium(13.0), TEXT, tw);
                        // a name on two lines (a 12-hour clock's time, a long stem) moves up and the length down
                        let n = g.rows.len().max(1) as f32;
                        let dy = g.size().y * (n - 1.0) / n;
                        let y = r.top() + 9.0 - dy / 2.0;
                        pt.with_clip_rect(r).galley(pos2(x, y), g, TEXT);
                        let len = row.map_or(String::new(), |x| mmss(x.1));
                        pt.text(pos2(x, y + 19.0 + dy), Align2::LEFT_TOP, len, FontId::monospace(12.0), QUIET);
                        res
                    });
                    let res = r.inner.on_hover_text(tr!(
                        "{file}\nDrag onto the timeline, or double-click to append it; right-click for Auto edit",
                        file = p.display()
                    ));
                    if res.double_clicked() {
                        add = Some(p.clone());
                    }
                    res.context_menu(|ui| {
                        if ui
                            .button(t("Auto edit"))
                            .on_hover_text(t("Its highlights, framed automatically, onto the timeline"))
                            .clicked()
                        {
                            auto = Some(p.clone());
                        }
                    });
                }
                let s = match list.is_empty() {
                    true => "No recordings yet: open some in the Library, or press + .",
                    false => "Drag a recording onto the timeline, or press + .",
                };
                ui.add_space(2.0);
                viewer::text(ui, s, 12.0, QUIET);
                ui.add_space(6.0);
                let y = ui.cursor().top();
                ui.painter().hline(ui.max_rect().x_range(), y, (1.0, DIVIDER));
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                caps(ui, "Auto edit music");
                ui.horizontal(|ui| {
                    let s = (self.beat.as_ref()).map_or(t("No music").into(), |p| name(&p.to_string_lossy()).to_string());
                    ui.add(egui::Label::new(egui::RichText::new(s).color(SECOND)).truncate());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.beat.is_some() && square(ui, CLOSE, 28.0, "No music for auto edits", true).clicked() {
                            self.beat = None;
                        }
                        if tool(ui, None, "Choose…", true)
                            .on_hover_text(
                                t("MP3, FLAC, WAV, Ogg Vorbis, M4A: it plays under an auto edit's highlights, ducked \
                                 under their audio, the cuts on its beats"),
                            )
                            .clicked()
                        {
                            self.dialog(Dlg::Beat);
                        }
                    });
                });
                let s = "Right-click a recording for Auto edit: its highlights onto the timeline, every highlight mark \
                         among them, cut to this music's beats.";
                viewer::text(ui, s, 12.0, QUIET);
                if let Some(a) = &self.auto {
                    ui.horizontal_wrapped(|ui| {
                        viewer::text(ui, &a.st().line("Auto edit"), 12.0, SECOND);
                        if viewer::quiet(ui, None, "Cancel", false).clicked() {
                            a.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    });
                }
            });
        if pick {
            self.dialog(Dlg::Add);
        }
        if let Some(p) = add
            && let Err(e) = self.add(&p, None)
        {
            self.err = Some(e);
        }
        if let Some(p) = auto {
            self.auto(&p, (self.x.stab, self.x.smooth));
        }
    }

    /// The viewer: the frame as the export preset frames it (or the 360 frame; or the Effects tab's preview, large,
    /// as `lab` asks), the timecode over it, the view's chip at the right (what the tab open sets), what is going on
    /// under the timecode, the errors at the bottom.
    fn viewer(&mut self, ui: &mut Ui, rs: &RenderState, lab: &mut Lab) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let large = lab.large().filter(|_| self.tab == Tab::Fx && !self.over);
        let mut v = self.shown();
        let look = if self.pano {
            Look::Equirect
        } else {
            look_of(&v)
        };
        // the picture under the timecode's row, a margin at the sides
        let top = if self.low { 36.0 } else { 40.0 };
        let area = Rect::from_min_max(rect.min + vec2(16.0, top), rect.max - vec2(16.0, 6.0));
        let area = if area.is_positive() { area } else { rect };
        // a flat export's frame: what the keys show in it
        let (_, _, p360, [w, h], ..) = PRESETS[self.preset];
        let r = match (self.pano, p360) {
            (false, false) => {
                let a = w as f32 / h as f32;
                let x = area.width().min(area.height() * a);
                Rect::from_center_size(area.center(), vec2(x, x / a))
            }
            _ => look.fit(area),
        };
        let mut live = None;
        if large.is_some() {
            // a click puts the frame back
            lab.big &= !resp.clicked();
        } else if self.arm && !self.pano && look == Look::Perspective {
            let (l, b) = ai::drag_box(ui, &resp, r, &mut self.from);
            live = l;
            if let Some(b) = b
                && let Err(e) = self.track(ai::subject(&v, r.aspect_ratio(), b))
            {
                self.err = Some(e);
            }
        } else if !self.pano && look.steer(ui, &resp, r, &mut v) {
            if resp.double_clicked() {
                v = Look::Perspective.view();
            }
            (self.free, self.dirty) = (Some(v), true);
        }
        let ppp = ui.ctx().pixels_per_point();
        let size = [r.width(), r.height()].map(|x| ((x * ppp).round() as u32).max(1));
        if self.fresh || self.dirty || size != self.size {
            // decks as of this edit: a change unbinds them (`changed`), and drawn unbound the frame went black for good
            // when it stayed the same (no new frame to set `fresh` once bound again)
            self.schedule();
            let tl = self.pj.tl();
            let e = tl.at(self.t.min(tl.dur() - 0.5 * tl.out.fps.t(1)).max(0.0));
            let c = self.cur();
            // the playhead's frame on its way (a seek, a cut): the picture shown stays until it comes
            let wait = c.is_none()
                && e.is_some_and(|e| {
                    (self.decks.iter()).any(|d| d.k == Some((e.k, self.ver)) && d.want.is_some())
                });
            if !wait {
                let (look, amt, adj) = e.map_or((String::new(), 1.0, fx::Params::default()), |e| {
                    (e.clip.look.clone(), e.clip.amt, e.clip.adj)
                });
                let seam = (c.as_ref())
                    .and_then(|c| self.seam.as_ref().filter(|s| !self.playing && s.0 == c.2))
                    .map(|s| &s.1);
                let vv = if self.pano {
                    View {
                        mode: Mode::Equirect,
                        ..View::default()
                    }
                } else {
                    v
                };
                let d = c.map(|(i, o, _)| (&mut self.decks[i], o));
                self.vw.render(
                    rs,
                    size,
                    d,
                    seam,
                    &vv,
                    self.pano,
                    &adj,
                    (&look, amt),
                    &self.x.over,
                    self.t,
                );
                (self.fresh, self.dirty, self.size) = (false, false, size);
            }
        }
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, VIDEO);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        match (large, &self.vw.tgt) {
            (Some((id, sz)), _) => {
                let a = sz.x / sz.y;
                let x = area.width().min(area.height() * a);
                p.image(
                    id,
                    Rect::from_center_size(area.center(), vec2(x, x / a)),
                    uv,
                    egui::Color32::WHITE,
                );
            }
            (_, Some(t)) => {
                p.image(t.id, r, uv, egui::Color32::WHITE);
            }
            _ => {}
        }
        if let Some(b) = live {
            ai::paint_box(&p, b);
        }
        // the tracked box on the frame shown, in the viewer's view
        if let (Some(t), Some((i, ..)), false) = (&self.trk, self.cur(), self.pano)
            && look_of(&v) == Look::Perspective
            && let Some(h) = self.decks[i].held
            && self.decks[i].path == t.path
            && let Some(s) = t.t.at(h.k)
        {
            for l in ai::outline(&v, r, s.raw, s.size) {
                ai::edge(&p, l, s.state);
            }
        }
        let tl = self.pj.tl();
        let g = p.layout_no_wrap(
            format!("{} / {}", mmss(self.t), mmss(tl.dur())),
            mono(12.0),
            TEXT,
        );
        let tc = Rect::from_min_size(rect.min + vec2(16.0, 12.0), g.size() + vec2(16.0, 6.0));
        p.rect_filled(tc, 6.0, SCRIM);
        p.galley(tc.min + vec2(8.0, 3.0), g, TEXT);
        if let Some(s) = large
            .map(|_| t("Effect preview · click to close").into())
            .or_else(|| self.chip())
        {
            let g = p.layout_no_wrap(s, medium(12.0), TEXT);
            let c = Align2::RIGHT_TOP.anchor_size(
                rect.right_top() + vec2(-16.0, 12.0),
                g.size() + vec2(16.0, 6.0),
            );
            p.rect_filled(c, 6.0, SCRIM);
            p.galley(c.min + vec2(8.0, 3.0), g, TEXT);
        }
        let mut lines = vec![];
        if self.arm {
            lines.push(t("Tracking: drag a box around the subject").into());
        }
        if let Some(k) = self.trk.as_ref().filter(|k| !k.keyed) {
            lines.push(
                k.t.st()
                    .line(["Tracking", "Auto framing"][k.t.auto as usize]),
            );
        }
        if let Some(a) = &self.auto {
            lines.push(a.st().line("Auto edit"));
        }
        if tl.is_empty() {
            lines.push(t("Drag recordings from Media onto the timeline.").into());
        }
        if self.decks.iter().any(|d| d.want.is_some()) {
            lines.push(t("Decoding…").into());
        }
        if self.free.is_some() && !self.pano {
            lines.push(tr!(
                "View not keyed: press K for a key at {at} ({track})",
                at = mmss(self.t),
                track = t(if self.whole {
                    "timeline track"
                } else {
                    "clip track"
                })
            ));
        }
        if !self.posed() {
            lines.push(t("Stabilizing…").into());
        }
        if let Some(p) = &self.mq.0 {
            lines.push(tr!("Reading {file}…", file = name(&p.to_string_lossy())));
        }
        if let (false, false, Some(c)) = (self.playing, self.raft_off, self.cur()) {
            lines.push(
                t(match &self.seam {
                    Some(s) if s.0 == c.2 => "RAFT stitch",
                    _ if self.busy => "RAFT stitching…",
                    _ => "Template seam",
                })
                .into(),
            );
        }
        let mut y = tc.bottom() + 6.0;
        for l in lines {
            let g = p.layout(l, FontId::proportional(12.0), TEXT, rect.width() - 48.0);
            let c = Rect::from_min_size(pos2(rect.left() + 16.0, y), g.size() + vec2(16.0, 6.0));
            p.rect_filled(c, 6.0, SCRIM);
            p.galley(c.min + vec2(8.0, 3.0), g, TEXT);
            y = c.bottom() + 4.0;
        }
        // the errors from the bottom up
        let errs = [
            self.err.clone(),
            self.vw.err.as_ref().map(|e| tr!("Overlay: {e}", e)),
            self.vw.bad.as_ref().map(|e| tr!("Look: {e}", e)),
        ];
        let mut y = rect.bottom() - 10.0;
        for e in errs.into_iter().flatten() {
            let g = p.layout(e, FontId::proportional(12.0), DANGER, rect.width() - 48.0);
            let c = Rect::from_min_size(
                pos2(rect.left() + 16.0, y - g.size().y - 6.0),
                g.size() + vec2(16.0, 6.0),
            );
            p.rect_filled(c, 6.0, SCRIM);
            p.galley(c.min + vec2(8.0, 3.0), g, DANGER);
            y = c.top() - 4.0;
        }
    }

    /// The view's chip over the viewer: what the tab open is about at the playhead.
    fn chip(&self) -> Option<String> {
        let tl = self.pj.tl();
        let e = tl.at(self.t.min(tl.dur() - 1e-6).max(0.0));
        match self.tab {
            Tab::View if self.pano => Some(t("360 frame").into()),
            Tab::View => {
                let i = eye_of(&self.shown(), self.eye);
                Some(match (i.sphere, i.lens.bends()) {
                    (true, _) => t("Whole sphere").into(),
                    (_, true) => match i.dewarp {
                        true => tr!("{lens} · Dewarp on", lens = t(i.name())),
                        false => tr!("{lens} · Dewarp off", lens = t(i.name())),
                    },
                    _ => t(i.name()).into(),
                })
            }
            Tab::Colour => e.map(|e| match e.clip.look.as_str() {
                "" => t("No look").into(),
                l => format!("{} · {:.0} %", t(name(l)), 100.0 * e.clip.amt),
            }),
            Tab::Audio => match (self.x.wind, self.x.denoise) {
                (Some(_), Some(_)) => Some(t("Wind filter and denoise on").into()),
                (Some(_), None) => Some(t("Wind filter on").into()),
                (None, Some(_)) => Some(t("Voice denoise on").into()),
                _ => None,
            },
            _ => None,
        }
    }

    /// The transport under the viewer: a second back, play, a second on; on the Audio tab the preview's volume.
    fn transport(&mut self, ui: &mut Ui) {
        let vol = self.tab == Tab::Audio;
        let w = 2.0 * 34.0 + 40.0 + 16.0 + if vol { 24.0 + 114.0 } else { 0.0 };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            if viewer::ghost(ui, viewer::PREV, "Back 1 s (Shift+←)", false).clicked() {
                self.seek(self.t - 1.0);
            }
            if viewer::play(ui, self.playing) {
                if self.playing {
                    self.pause()
                } else {
                    self.play()
                }
            }
            if viewer::ghost(ui, viewer::NEXT, "Forward 1 s (Shift+→)", false).clicked() {
                self.seek(self.t + 1.0);
            }
            if vol {
                ui.add_space(16.0);
                let sound = self.snd.as_ref().is_none_or(|s| s.live());
                if viewer::volume(ui, &mut self.vol, sound)
                    && let Some(s) = &self.snd
                {
                    s.vol(self.vol);
                }
            }
            // the preview quality, as the players'
            viewer::right(ui, 70.0);
            let mut scale = crate::settings::preview_scale();
            let stages = crate::settings::PREVIEW_STAGES;
            let shown = stages.iter().find(|s| s.0 == scale).map_or("Full", |s| s.1);
            egui::ComboBox::from_id_salt("ed preview quality")
                .width(62.0)
                .selected_text(t(shown))
                .show_ui(ui, |ui| {
                    for (stage, label) in stages {
                        if ui.selectable_value(&mut scale, stage, t(label)).changed() {
                            crate::settings::save_preview_scale(stage);
                            ui.ctx().request_repaint();
                        }
                    }
                })
                .response
                .on_hover_text(t("Preview resolution"));
        });
    }

    fn timeline(&mut self, ui: &mut Ui) {
        let full = ui.available_width();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if tool(ui, Some(SPLIT), "Split", true)
                .on_hover_text(t("Split at the playhead (S)"))
                .clicked()
            {
                self.split();
            }
            let f = tool(
                ui,
                None,
                &tr!("Freeze {n} s", n = format_args!("{:.2}", self.hold)),
                true,
            )
            .on_hover_text(t(
                "Hold the frame at the playhead; right-click for how long",
            ));
            if f.clicked() {
                self.freeze();
            }
            f.context_menu(|ui| {
                ui.add(
                    egui::DragValue::new(&mut self.hold)
                        .range(0.1..=10.0)
                        .speed(0.05)
                        .prefix(t("for "))
                        .suffix(t(" s")),
                );
            });
            if tool(ui, None, "Delete", self.sel.is_some())
                .on_hover_text(t("Delete the selected clip (Del)"))
                .clicked()
                && let Some(k) = self.sel
            {
                self.delete(k);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if tool(ui, None, "Fit", true)
                    .on_hover_text(t("The whole timeline in view"))
                    .clicked()
                {
                    let d = self.pj.tl().dur().max(1.0) as f32;
                    self.zoom = ((full - NAMES - 40.0).max(100.0) / d).clamp(4.0, 400.0);
                }
                // on a log scale, 4 to 400 px a second
                let mut z = self.zoom.ln();
                let (r, _) = ui.allocate_exact_size(vec2(110.0, 30.0), Sense::hover());
                let id = ui.make_persistent_id("ed zoom");
                if viewer::slide(ui, r, id, &mut z, 4f32.ln(), 400f32.ln(), true).changed() {
                    self.zoom = z.exp();
                }
                ui.label(egui::RichText::new(t("Zoom")).size(12.0).color(SECOND));
            });
        });
        ui.add_space(2.0);
        let mut acts = vec![];
        let (rows, rg) = self.rows();
        let h: f32 = rows.iter().sum::<f32>() + rg * (rows.len() - 1) as f32;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (nr, _) = ui.allocate_exact_size(vec2(NAMES, h), Sense::hover());
            let mut y = nr.top();
            for (s, hh) in ["", "V1", "A1", "Music"].into_iter().zip(rows) {
                let at = pos2(nr.left(), y + hh / 2.0);
                ui.painter()
                    .text(at, Align2::LEFT_CENTER, t(s), semibold(11.0), QUIET);
                y += hh + rg;
            }
            // following the playhead jumps: an animated scroll asked for again before it ends overshoots
            egui::ScrollArea::horizontal()
                .id_salt("ed tl")
                .animated(false)
                .show(ui, |ui| {
                    let tl = self.pj.tl();
                    let w = (tl.dur() as f32 * self.zoom + 240.0).max(ui.available_width());
                    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                    // a playhead that moved (or a view resized: the first frames' window is not the final one)
                    // scrolls into view, over frames until it is; a timeline scrolled by hand stays where it is
                    let seen = (self.t, ui.clip_rect().width());
                    if seen != self.seen {
                        let x = rect.left() + 8.0 + self.t as f32 * self.zoom;
                        match ui.clip_rect().x_range().contains(x) {
                            true => self.seen = seen,
                            false => ui.scroll_to_rect(
                                Rect::from_min_max(
                                    pos2(x - 30.0, rect.top()),
                                    pos2(x + 30.0, rect.bottom()),
                                ),
                                None,
                            ),
                        }
                    }
                    self.paint(ui, rect, &mut acts);
                });
        });
        for a in acts {
            self.act(a);
        }
    }

    /// The timeline's rows and the space between them: compact in a low window.
    fn rows(&self) -> ([f32; 4], f32) {
        if self.low { LOW } else { (ROWS, RG) }
    }

    /// Does what a timeline widget asked for.
    fn act(&mut self, a: Act) {
        match a {
            Act::Seek(t) => self.seek(t),
            // scrubbing plays nothing: restarting the sound for every position would rebuild its stream
            Act::Scrub(true) if self.playing => {
                self.resume = true;
                self.pause();
            }
            Act::Scrub(false) if self.resume => {
                self.resume = false;
                self.play();
            }
            Act::Scrub(_) => {}
            Act::Sel(k) => self.sel = Some(k),
            Act::Mv(a, b) => self.mv(a, b),
            Act::Trim(k, a, b) => {
                self.own(|e| e.ed(|p| p.trim(k, a, b)));
            }
            Act::Hold(k, h) => {
                self.own(|e| e.ed(|p| p.edit(k, |c| c.hold = h)));
            }
            Act::Begin => self.own(Editor::begin),
            Act::End => self.end(),
            Act::MvKey(on, i, t) => {
                if let Some(j) = self.own(|e| e.ed(|p| p.mv_key(on, i, t))) {
                    self.key = Some((on, j));
                    if let Some(Drag::Key(_, n, _)) = &mut self.drag {
                        *n = j;
                    }
                }
            }
            Act::KeySel(on, i) => {
                self.key = Some((on, i));
                if let Some(t) = self
                    .pj
                    .tl()
                    .track(on)
                    .and_then(|ks| ks.get(i))
                    .and_then(|k| self.pj.tl().from_track(on, k.t))
                {
                    self.seek(t);
                }
            }
            Act::Add(p, k) => {
                if let Err(e) = self.add(&p, Some(k)) {
                    self.err = Some(e);
                }
            }
            Act::Speed(k, v) => {
                self.own(|e| e.ed(|p| p.speed(k, v)));
            }
            Act::Vol(k, v) => {
                self.own(|e| e.ed(|p| p.edit(k, |c| c.vol = v)));
            }
            Act::Menu(k, m) => match m {
                Menu::Split => self.split(),
                Menu::Dup => {
                    self.ed(|p| p.dup(k));
                }
                Menu::Mv(to) => self.mv(k, to),
                Menu::Del => self.delete(k),
            },
        }
    }

    /// Draws the timeline into `rect` and collects what its widgets ask for.
    fn paint(&mut self, ui: &mut egui::Ui, rect: egui::Rect, acts: &mut Vec<Act>) {
        let tl = self.pj.tl();
        let (z, x0) = (self.zoom, rect.left() + 8.0);
        let xt = |t: f64| x0 + t as f32 * z;
        let tx = |x: f32| ((x - x0) / z) as f64;
        let mut y = rect.top();
        let (rows, rg) = self.rows();
        let row: Vec<egui::Rect> = rows
            .iter()
            .map(|&hh| {
                let r = Rect::from_min_max(pos2(rect.left(), y), pos2(rect.right(), y + hh));
                y += hh + rg;
                r
            })
            .collect();
        let p = ui.painter_at(rect);
        let (fg, weak, sel) = (TEXT, QUIET, AMBER);
        // ruler: times at a spacing ≥ 80 px
        let step = [0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0]
            .into_iter()
            .find(|s| *s as f32 * z >= 80.0)
            .unwrap_or(120.0);
        let mut s = 0.0;
        while xt(s) < rect.right() {
            let x = xt(s);
            p.text(
                pos2(x, row[0].center().y),
                Align2::LEFT_CENTER,
                tick_label(s, step),
                FontId::monospace(11.0),
                weak,
            );
            s += step;
        }
        let ruler = ui.interact(
            row[0],
            ui.make_persistent_id("ed ruler"),
            egui::Sense::click_and_drag(),
        );
        if ruler.drag_started() {
            acts.push(Act::Scrub(true));
        }
        if (ruler.clicked() || ruler.dragged())
            && let Some(q) = ruler.interact_pointer_pos()
        {
            acts.push(Act::Seek(tx(q.x).max(0.0)));
        }
        if ruler.drag_stopped() {
            acts.push(Act::Scrub(false));
        }
        let ptr = ui.ctx().pointer_interact_pos();
        let font = egui::FontId::proportional(11.0);
        // clips
        let vr = row[1];
        // clip centres; a clip dropped after a move: index, pointer x
        let (mut mid, mut drop) = (vec![], None);
        for (k, c) in tl.clips.iter().enumerate() {
            let n = tl.frames(k);
            let (a, b) = (tl.out.fps.t(n.start), tl.out.fps.t(n.end));
            let r = Rect::from_min_max(pos2(xt(a), vr.top()), pos2(xt(b), vr.bottom()));
            mid.push(r.center().x);
            let path = &tl.files[c.file as usize].path;
            let cp = p.with_clip_rect(r.shrink(1.0));
            cp.rect_filled(r, 6.0, RAISED);
            // thumbnails, each from the source time at its middle
            let tw = vr.height() * thumbs::W as f32 / thumbs::H as f32;
            let mut x = r.left();
            while x < r.right() {
                let s = match c.hold > 0.0 {
                    true => c.a,
                    false => tl.content(k, (tx(x + tw / 2.0) - a).clamp(0.0, b - a)),
                };
                if let Some(t) = self.thumbs.at(path, s) {
                    let tr = Rect::from_min_size(pos2(x, r.top()), vec2(tw, r.height()));
                    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    cp.image(t.id(), tr, uv, egui::Color32::WHITE);
                }
                x += tw;
            }
            // a tracking run on this clip's file: its states along the clip's bottom
            if let Some(t) = self
                .trk
                .as_ref()
                .filter(|t| &t.path == path && c.hold == 0.0)
                && let Some(ts) = t.t.times.get()
            {
                let y = (r.bottom() - 5.0)..=(r.bottom() - 1.0);
                // the finer state under the pointer, a few points above the band too
                let band = Rect::from_x_y_ranges(r.x_range(), (r.bottom() - 9.0)..=r.bottom());
                let at = ptr.filter(|q| band.contains(*q)).map(|q| q.x);
                let x = |f: usize| {
                    let s = ts.get(f).copied()?;
                    tl.from_track(On::Clip(k), s.clamp(c.a, c.b)).map(xt)
                };
                if let Some((s, a, b)) = ai::strip(&cp, &t.t, y.into(), x, at) {
                    let tm = |f: usize| mmss(ts.get(f).copied().unwrap_or(0.0));
                    ui.interact(
                        band,
                        ui.make_persistent_id(("ed band", k)),
                        egui::Sense::hover(),
                    )
                    .show_tooltip_text(format!(
                        "{}, {}–{}",
                        ai::named(s),
                        tm(a),
                        tm(b - 1)
                    ));
                }
            }
            // highlight marks in the clip's source span: white ticks on a dark halo up from its bottom
            if c.hold == 0.0
                && let Some(Ok(i)) = self.info.get(path.as_str())
            {
                for &m in &i.marks {
                    if let Some(t) = tl.from_track(On::Clip(k), m) {
                        let s = [pos2(xt(t), r.bottom()), pos2(xt(t), r.bottom() - 16.0)];
                        cp.line_segment(s, (4.0, SCRIM));
                        cp.line_segment(s, (2.0, player::MARK));
                    }
                }
            }
            // the speed curve on a log scale (slowest bottom, fastest top) with its keys: quiet on a halo, amber being
            // the selection's
            let (lo, hi) = (edit::MIN_SPEED.ln(), edit::MAX_SPEED.ln());
            let ys =
                |v: f64| r.bottom() - 4.0 - ((v.ln() - lo) / (hi - lo)) as f32 * (r.height() - 8.0);
            if !c.speed.is_empty() && c.hold == 0.0 {
                let pts: Vec<egui::Pos2> = (0..=((r.width() / 3.0) as usize))
                    .map(|i| {
                        let x = r.left() + i as f32 * 3.0;
                        pos2(x, ys(c.rate(tl.content(k, (tx(x) - a).clamp(0.0, b - a)))))
                    })
                    .collect();
                cp.add(egui::Shape::line(
                    pts.clone(),
                    egui::Stroke::new(4.0, SCRIM),
                ));
                cp.add(egui::Shape::line(pts, egui::Stroke::new(1.5, SECOND)));
                for &(s, v) in &c.speed {
                    if let Some(t) = tl.from_track(On::Clip(k), s) {
                        cp.circle(pos2(xt(t), ys(v)), 3.5, TEXT, (1.5, SCRIM));
                    }
                }
            }
            let mut tag = short(path);
            if c.hold > 0.0 {
                tag = tr!(
                    "Freeze {n} s · {tag}",
                    n = format_args!("{:.2}", c.hold),
                    tag
                );
            } else if let (Some(lo), Some(hi)) = (
                c.speed.iter().map(|s| s.1).reduce(f64::min),
                c.speed.iter().map(|s| s.1).reduce(f64::max),
            ) {
                tag += &match lo == hi {
                    true => format!(" · {lo:.2}×"),
                    false => format!(" · {lo:.2}–{hi:.2}×"),
                };
            }
            if !c.view.is_empty() {
                tag += crate::l10n::t(" · reframed");
            }
            if !c.look.is_empty() {
                tag += &format!(" · {}", name(&c.look));
            }
            let g = cp.layout_no_wrap(tag, medium(11.0), TEXT);
            let at = r.left_top() + vec2(8.0, 5.0);
            cp.rect_filled(
                Rect::from_min_size(at, g.size()).expand2(vec2(6.0, 1.0)),
                4.0,
                SCRIM,
            );
            cp.galley(at, g, TEXT);
            let st = match self.sel == Some(k) {
                true => egui::Stroke::new(2.0, sel),
                false => egui::Stroke::new(1.0, LINE),
            };
            p.rect_stroke(r, 6.0, st, egui::StrokeKind::Inside);
            let body = ui.interact(
                r,
                ui.make_persistent_id(("ed clip", k)),
                egui::Sense::click_and_drag(),
            );
            if body.clicked() {
                acts.push(Act::Sel(k));
                if let Some(q) = body.interact_pointer_pos() {
                    acts.push(Act::Seek(tx(q.x)));
                }
            }
            if body.drag_started() {
                self.drag = Some(Drag::Move(k));
                acts.push(Act::Sel(k));
            }
            if body.secondary_clicked() {
                acts.push(Act::Sel(k));
            }
            // the clip's menu: what the Clip tab's design leaves out (moves), and its buttons near at hand
            body.context_menu(|ui| {
                let n = tl.clips.len();
                for (s, on, m) in [
                    ("Split at the playhead", true, Menu::Split),
                    ("Duplicate", true, Menu::Dup),
                    ("Move earlier", k > 0, Menu::Mv(k.wrapping_sub(1))),
                    ("Move later", k + 1 < n, Menu::Mv(k + 1)),
                    ("Delete", true, Menu::Del),
                ] {
                    if ui.add_enabled(on, egui::Button::new(t(s))).clicked() {
                        acts.push(Act::Menu(k, m));
                    }
                }
            });
            // a drop is a release: egui also ends a drag on Escape, the button still down, which cancels the move
            if body.drag_stopped()
                && let Some(Drag::Move(from)) = self.drag.take()
                && ui.input(|i| i.pointer.any_released())
            {
                drop = body.interact_pointer_pos().map(|q| (from, q.x));
            }
            // trim handles on the edges
            for right in [false, true] {
                let hr = match right {
                    false => egui::Rect::from_min_max(
                        r.left_top(),
                        egui::pos2(r.left() + 6.0, r.bottom()),
                    ),
                    true => egui::Rect::from_min_max(
                        egui::pos2(r.right() - 6.0, r.top()),
                        r.right_bottom(),
                    ),
                };
                if !right && c.hold > 0.0 {
                    continue;
                }
                let h = ui
                    .interact(
                        hr,
                        ui.make_persistent_id(("ed trim", k, right)),
                        egui::Sense::drag(),
                    )
                    .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                if h.hovered() || h.dragged() {
                    p.rect_filled(hr, 2.0, sel);
                }
                if h.drag_started()
                    && let Some(q) = h.interact_pointer_pos()
                {
                    acts.push(Act::Begin);
                    self.drag = Some(Drag::Trim(k, right, c.clone(), q.x));
                }
                if h.dragged()
                    && let (Some(Drag::Trim(j, rt, c0, x1)), Some(q)) =
                        (&self.drag, h.interact_pointer_pos())
                    && *j == k
                    && *rt == right
                {
                    let (dt, fd, f) = (
                        (q.x - x1) as f64 / z as f64,
                        tl.out.fps.t(1),
                        tl.files[c0.file as usize].dur,
                    );
                    if c0.hold > 0.0 {
                        acts.push(Act::Hold(k, (c0.hold + dt).clamp(fd, edit::MAX_HOLD)));
                    } else if right {
                        let b = c0.src((c0.dur() + dt).max(fd)).min(f);
                        acts.push(Act::Trim(k, c0.a, b.max(c0.a + fd * c0.rate(c0.a))));
                    } else {
                        let a = match dt >= 0.0 {
                            true => c0.src(dt),
                            false => c0.a + dt * c0.rate(c0.a),
                        };
                        acts.push(Act::Trim(k, a.clamp(0.0, c0.b - fd * c0.rate(c0.b)), c0.b));
                    }
                }
                if h.drag_stopped() {
                    acts.push(Act::End);
                    self.drag = None;
                }
            }
            // speed keys: sideways in time (the clip's timing at the drag's start), up and down in speed
            for (i, &(s, v)) in c.speed.iter().enumerate().filter(|_| c.hold == 0.0) {
                let Some(t) = tl.from_track(On::Clip(k), s) else {
                    continue;
                };
                let kh = ui
                    .interact(
                        egui::Rect::from_center_size(
                            egui::pos2(xt(t), ys(v)),
                            egui::vec2(10.0, 10.0),
                        ),
                        ui.make_persistent_id(("ed speed", k, i)),
                        egui::Sense::drag(),
                    )
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_ui(|ui| {
                        ui.label(tr!(
                            "{v}× at source {at}",
                            v = format_args!("{v:.2}"),
                            at = mmss(s)
                        ));
                    });
                // from where the button went down: the key keeps under the pointer through the drag threshold
                if kh.drag_started()
                    && let Some(q) = ui.input(|i| i.pointer.press_origin())
                {
                    acts.push(Act::Begin);
                    self.drag = Some(Drag::Speed(k, i, c.clone(), q.x));
                }
                if kh.dragged()
                    && let (Some(Drag::Speed(j, ii, c0, x1)), Some(q)) =
                        (&self.drag, kh.interact_pointer_pos())
                    && (*j, *ii) == (k, i)
                {
                    let dt = (q.x - x1) as f64 / z as f64;
                    let u = c0.out(c0.speed[i].0) + if c0.rev { -dt } else { dt };
                    let a = i.checked_sub(1).map_or(c0.a, |h| c0.speed[h].0 + edit::GAP);
                    let b = c0.speed.get(i + 1).map_or(c0.b, |n| n.0 - edit::GAP);
                    let f = ((r.bottom() - 4.0 - q.y) / (r.height() - 8.0)) as f64;
                    let mut keys = c0.speed.clone();
                    keys[i] = (
                        c0.src(u.max(0.0)).max(a).min(b),
                        (lo + f * (hi - lo))
                            .exp()
                            .clamp(edit::MIN_SPEED, edit::MAX_SPEED),
                    );
                    acts.push(Act::Speed(k, keys));
                }
                if kh.drag_stopped() {
                    acts.push(Act::End);
                    self.drag = None;
                }
            }
        }
        if let Some((from, x)) = drop {
            let to = (0..mid.len()).filter(|&j| j != from && mid[j] < x).count();
            if to != from {
                acts.push(Act::Mv(from, to));
            }
        }
        // where a dragged clip or recording would go
        let moving = matches!(self.drag, Some(Drag::Move(_)));
        let media = egui::DragAndDrop::has_payload_of_type::<PathBuf>(ui.ctx());
        if let Some(q) = ptr.filter(|q| (moving || media) && rect.contains(*q)) {
            let i = mid.iter().filter(|&&m| m < q.x).count();
            let x = match (i, tl.clips.len()) {
                (0, _) => xt(0.0),
                (i, _) => xt(tl.out.fps.t(tl.frames(i - 1).end)),
            };
            p.line_segment(
                [
                    egui::pos2(x, vr.top() - 2.0),
                    egui::pos2(x, vr.bottom() + 2.0),
                ],
                egui::Stroke::new(3.0, sel),
            );
            if media
                && ui.input(|i| i.pointer.any_released())
                && let Some(f) = egui::DragAndDrop::take_payload::<PathBuf>(ui.ctx())
            {
                acts.push(Act::Add((*f).clone(), i));
            }
        }
        // view keys of the track keys go on, along V1's bottom
        let ky = vr.bottom() - 10.5;
        let tracks: Vec<On> = match self.whole {
            true => vec![On::Out],
            false => (0..tl.clips.len()).map(On::Clip).collect(),
        };
        for on in tracks {
            for (i, key) in tl.track(on).unwrap_or_default().iter().enumerate() {
                let Some(t) = tl.from_track(on, key.t) else {
                    continue;
                };
                let c = pos2(xt(t), ky);
                let d = 6.4;
                let picked = self.key == Some((on, i));
                p.add(egui::Shape::convex_polygon(
                    vec![
                        c + vec2(0.0, -d),
                        c + vec2(d, 0.0),
                        c + vec2(0.0, d),
                        c + vec2(-d, 0.0),
                    ],
                    if picked { fg } else { sel },
                    egui::Stroke::new(1.0, SCRIM),
                ));
                // the dragged key keeps its widget id while passing others (it swaps with the key now at its start
                // index): egui ends a drag whose widget's id goes
                let id = match self.drag {
                    Some(Drag::Key(o, j, i0)) if o == on && i == j => i0,
                    Some(Drag::Key(o, j, i0)) if o == on && i == i0 => j,
                    _ => i,
                };
                let kh = ui.interact(
                    Rect::from_center_size(c, vec2(2.0 * d, 2.0 * d)),
                    ui.make_persistent_id((
                        "ed key",
                        on == On::Out,
                        if let On::Clip(k) = on { k } else { 0 },
                        id,
                    )),
                    egui::Sense::click_and_drag(),
                );
                if kh.clicked() {
                    acts.push(Act::KeySel(on, i));
                }
                if kh.drag_started() {
                    acts.push(Act::Begin);
                    self.drag = Some(Drag::Key(on, i, i));
                }
                if kh.dragged()
                    && let (Some(Drag::Key(o, j, _)), Some(q)) =
                        (&self.drag, kh.interact_pointer_pos())
                    && *o == on
                {
                    acts.push(Act::MvKey(on, *j, tx(q.x)));
                }
                if kh.drag_stopped() {
                    acts.push(Act::End);
                    self.drag = None;
                }
            }
        }
        // audio: each clip's waveform under its gain, its gain envelope (0..2) where it has points; muted and frozen
        // clips grey
        let ar = row[2];
        for (k, c) in tl.clips.iter().enumerate() {
            let n = tl.frames(k);
            let (a, b) = (tl.out.fps.t(n.start), tl.out.fps.t(n.end));
            let r = Rect::from_min_max(pos2(xt(a), ar.top()), pos2(xt(b), ar.bottom()));
            p.rect_filled(
                r.shrink2(vec2(1.0, 0.0)),
                5.0,
                egui::Color32::from_rgb(0x1A, 0x2A, 0x24),
            );
            let quiet = c.mute || c.hold > 0.0;
            let col = if quiet { OFF } else { GREEN };
            let wave = self.waves.get(&tl.files[c.file as usize].path);
            let at = |x: f32| tl.at(tx(x).min(b - 1e-6)).filter(|e| e.k == k);
            // a column of 2 points: the loudest peak of the source it covers, times the gain there, on a square root
            // scale (the quiet stretches of a camera's sound show)
            let (cy, hh) = (r.center().y, r.height() / 2.0 - 2.0);
            let cw = p.with_clip_rect(r.shrink(1.0));
            let mut x = r.left() + 1.0;
            while x < r.right() - 1.0 && !wave.is_empty() {
                if let (Some(e0), Some(e1)) = (at(x), at(x + 2.0)) {
                    let [j0, j1] = [e0.src, e1.src].map(|s| (s * sound::WAVE).max(0.0) as usize);
                    let pk = (j0.min(j1)..=j0.max(j1).min(j0.min(j1) + 400))
                        .filter_map(|j| wave.get(j))
                        .fold(0f32, |m, v| m.max(*v));
                    let h = (pk * if quiet { 1.0 } else { e0.gain }).min(1.0).sqrt() * hh;
                    if h > 0.5 {
                        cw.line_segment(
                            [pos2(x, cy - h), pos2(x, cy + h)],
                            (2.0, col.gamma_multiply(0.7)),
                        );
                    }
                }
                x += 2.0;
            }
            let gy = |g: f32| r.bottom() - 2.0 - (g / 2.0).clamp(0.0, 1.0) * (r.height() - 4.0);
            if !c.vol.is_empty() && c.hold == 0.0 {
                let pts: Vec<egui::Pos2> = (0..=((r.width() / 3.0) as usize))
                    .map(|i| {
                        let x = (r.left() + i as f32 * 3.0).min(r.right());
                        pos2(x, gy(at(x).map_or(0.0, |e| e.gain)))
                    })
                    .collect();
                p.add(egui::Shape::line(
                    pts,
                    egui::Stroke::new(1.0, TEXT.gamma_multiply(0.6)),
                ));
            }
            // volume points: sideways in content time, up and down in gain (0..2)
            for (i, &(x, g)) in c.vol.iter().enumerate().filter(|_| c.hold == 0.0) {
                let Some(t) = tl.from_track(On::Clip(k), x) else {
                    continue;
                };
                let at = pos2(xt(t), gy(g));
                p.circle(at, 3.0, TEXT, (1.0, SCRIM));
                let vh = ui
                    .interact(
                        Rect::from_center_size(at, vec2(10.0, 10.0)),
                        ui.make_persistent_id(("ed vol", k, i)),
                        egui::Sense::drag(),
                    )
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_ui(|ui| {
                        ui.label(tr!(
                            "gain {g} at source {at}",
                            g = format_args!("{g:.2}"),
                            at = mmss(x)
                        ));
                    });
                if vh.drag_started() {
                    acts.push(Act::Begin);
                    self.drag = Some(Drag::Vol(k, i));
                }
                if vh.dragged()
                    && let (Some(Drag::Vol(j, ii)), Some(q)) =
                        (&self.drag, vh.interact_pointer_pos())
                    && (*j, *ii) == (k, i)
                {
                    let lo = i.checked_sub(1).map_or(c.a, |h| c.vol[h].0 + edit::GAP);
                    let hi = c.vol.get(i + 1).map_or(c.b, |n| n.0 - edit::GAP);
                    let s = (tl.to_track(On::Clip(k), tx(q.x).clamp(a, b))).unwrap_or(x);
                    let mut v = c.vol.clone();
                    v[i] = (
                        s.max(lo).min(hi),
                        (2.0 * (r.bottom() - 2.0 - q.y) / (r.height() - 4.0)).clamp(0.0, 2.0),
                    );
                    acts.push(Act::Vol(k, v));
                }
                if vh.drag_stopped() {
                    acts.push(Act::End);
                    self.drag = None;
                }
            }
            if c.mute {
                p.text(
                    r.left_top() + vec2(6.0, 2.0),
                    Align2::LEFT_TOP,
                    "muted",
                    font.clone(),
                    weak,
                );
            }
            if self.tab == Tab::Audio && self.sel == Some(k) {
                p.rect_stroke(
                    r.shrink2(vec2(1.0, 0.0)),
                    5.0,
                    (1.5, sel),
                    egui::StrokeKind::Inside,
                );
            }
        }
        // music: its stretch of the timeline, else where it would go
        let mr = row[3];
        match &tl.out.music {
            Some(m) => {
                let f = &tl.files[m.file as usize];
                let (a, b) = ((-m.offset).max(0.0), (f.dur - m.offset).min(tl.dur()));
                if b > a {
                    let r = Rect::from_min_max(pos2(xt(a), mr.top()), pos2(xt(b), mr.bottom()));
                    p.rect(r, 5.0, RAISED, (1.0, LINE), egui::StrokeKind::Inside);
                    let i = Rect::from_center_size(
                        pos2(r.left() + 15.0, r.center().y),
                        vec2(14.0, 14.0),
                    );
                    icon(&p.with_clip_rect(r), i, NOTE, 1.75, SECOND);
                    let mut s = name(&f.path).to_string();
                    if m.gain != 1.0 {
                        s += &tr!(" · gain {g}", g = format_args!("{:.2}", m.gain));
                    }
                    if m.duck {
                        s += t(" · ducked");
                    }
                    let g = p.layout_no_wrap(s, FontId::proportional(12.0), SECOND);
                    p.with_clip_rect(r.shrink(1.0)).galley(
                        pos2(r.left() + 28.0, r.center().y - g.size().y / 2.0),
                        g,
                        SECOND,
                    );
                }
            }
            None => {
                let r =
                    Rect::from_x_y_ranges(xt(0.0)..=(ui.clip_rect().right() - 2.0), mr.y_range());
                dashed(&p, r, 5.0, egui::Stroke::new(1.0, LINE));
                // in the middle of what shows of it
                let c = r.intersect(ui.clip_rect()).center();
                let s = t("Drop music here, or Audio › Import…");
                p.text(
                    c,
                    Align2::CENTER_CENTER,
                    s,
                    FontId::proportional(12.0),
                    weak,
                );
            }
        }
        // the playhead, its handle over the ruler
        let x = xt(self.t);
        p.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            egui::Stroke::new(2.0, sel),
        );
        p.rect_filled(
            Rect::from_min_size(pos2(x - 6.0, rect.top()), vec2(12.0, 12.0)),
            3.0,
            sel,
        );
    }

    /// One undo step per drag of the widget whose response is `r`; `f` edits when it changed.
    fn step(&mut self, r: &egui::Response, f: impl FnOnce(&mut Project) -> edit::Result<()>) {
        self.slide(r, r.changed(), |e| {
            let x = f(&mut e.pj);
            e.did(x);
        });
    }

    /// A drag of the slider (or sliders) whose response is `r` as one undo step and a drag of the editor's: `f` edits
    /// when `ch`, as the drag's own work. A drag that another edit ended (`halt`: Delete or S mid-drag) edits no more,
    /// also not in the frame egui reports its end: the clip it names by index may be another's now.
    fn slide(&mut self, r: &egui::Response, ch: bool, f: impl FnOnce(&mut Self)) {
        if r.drag_started() {
            self.begin();
            self.drag = Some(Drag::Slider(r.id));
        }
        let mine = matches!(self.drag, Some(Drag::Slider(id)) if id == r.id);
        if ch && (mine || !(r.dragged() || r.drag_stopped())) {
            self.own(f);
        }
        if mine && r.drag_stopped() {
            self.drag = None;
            self.end();
        }
    }

    /// The inspector: its five tabs, the open one under them, scrolling.
    fn inspector(&mut self, ui: &mut Ui, lab: &mut Lab, set: crate::export::Set) {
        // the tabs spread over the width (closer where it is narrow), the open one underlined in amber
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        ui.painter()
            .hline(r.x_range(), r.bottom() - 0.5, (1.0, DIVIDER));
        let gs: Vec<_> = (TABS.iter())
            .map(|(t, n)| {
                let f = if *t == self.tab {
                    semibold(13.0)
                } else {
                    medium(13.0)
                };
                ui.painter().layout_no_wrap(
                    crate::l10n::t(n).to_string(),
                    f,
                    egui::Color32::PLACEHOLDER,
                )
            })
            .collect();
        let tw: f32 = gs.iter().map(|g| g.size().x).sum();
        let pad = ((r.width() - 24.0 - tw - 8.0) / 10.0).clamp(3.0, 10.0);
        let mut x = r.left() + 12.0;
        for ((k, n), g) in TABS.iter().zip(gs) {
            let tr =
                Rect::from_min_size(pos2(x, r.top() + 10.0), vec2(g.size().x + 2.0 * pad, 34.0));
            let on = *k == self.tab;
            let res = ui.interact(tr, ui.make_persistent_id(("ed tab", *n)), Sense::click());
            res.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, t(n)));
            let c = if on || res.hovered() { TEXT } else { SECOND };
            let p = ui.painter();
            p.galley(
                pos2(tr.left() + pad, tr.center().y - g.size().y / 2.0),
                g,
                c,
            );
            if on {
                p.rect_filled(
                    Rect::from_min_max(pos2(tr.left(), tr.bottom() - 2.0), tr.max),
                    0.0,
                    AMBER,
                );
            }
            if res.clicked() {
                self.tab = *k;
            }
            x = tr.right() + 2.0;
        }
        egui::ScrollArea::vertical()
            .id_salt("ed inspect")
            .auto_shrink(false)
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 12.0;
                        match self.tab {
                            Tab::Clip => self.clip_ui(ui),
                            Tab::View => self.view_ui(ui),
                            Tab::Colour => self.colour_ui(ui),
                            Tab::Audio => self.audio_ui(ui),
                            Tab::Fx => self.fx_ui(ui, lab, set),
                        }
                    });
            });
    }

    /// The selected clip's head: `Clip 2 of 3 · …605`, and `sub`; none selected: what to do.
    fn clip_head(&self, ui: &mut Ui, sub: &str, none: &str) -> Option<usize> {
        let tl = self.pj.tl();
        let Some(k) = self.sel.filter(|&k| k < tl.clips.len()) else {
            head(ui, "No clip selected", none);
            return None;
        };
        let f = &tl.files[tl.clips[k].file as usize].path;
        head(
            ui,
            &tr!(
                "Clip {k} of {n} · {file}",
                k = k + 1,
                n = tl.clips.len(),
                file = short(f)
            ),
            sub,
        );
        Some(k)
    }

    /// The Clip tab: in and out, speed and its ramps, a freeze frame, reverse, duplicate, delete.
    fn clip_ui(&mut self, ui: &mut Ui) {
        let tl = self.pj.tl();
        let Some(k) = self.sel.filter(|&k| k < tl.clips.len()) else {
            head(ui, "No clip selected", "Select a clip on the timeline.");
            return;
        };
        let (c, f, n) = (
            tl.clips[k].clone(),
            tl.files[tl.clips[k].file as usize].clone(),
            tl.frames(k),
        );
        let (fd, total) = (tl.out.fps.t(1), tl.clips.len());
        let stem = Path::new(&f.path)
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into());
        let sub = tr!(
            "{stem} · on the timeline from {at}, {n} frames",
            stem,
            at = mmss(tl.out.fps.t(n.start)),
            n = n.end - n.start
        );
        head(ui, &tr!("Clip {k} of {total}", k = k + 1, total), &sub);
        if c.hold > 0.0 {
            viewer::text(
                ui,
                &tr!("A freeze frame of source {at}", at = mmss(c.a)),
                13.0,
                SECOND,
            );
            let mut h = c.hold as f32;
            let r = viewer::slider(
                ui,
                "Hold",
                &tr!("{n} s", n = format_args!("{:.2}", c.hold)),
                &mut h,
                fd as f32,
                10.0,
                true,
            );
            let h = h as f64;
            self.step(&r, |pj| pj.edit(k, |c| c.hold = h));
        } else {
            let w = (ui.available_width() - 10.0) / 2.0;
            let (mut a, mut b) = (c.a, c.b);
            let (ra, rb) = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let fld = |ui: &mut Ui, s: &str, v: &mut f64| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let l = above(ui, s);
                            tc(ui, w, v, 0.0, f.dur)
                                .labelled_by(l.id)
                                .on_hover_text(match s {
                                    "In" => t("In point in the recording: drag, or click to type"),
                                    _ => t("Out point in the recording: drag, or click to type"),
                                })
                        })
                        .inner
                    };
                    (fld(ui, "In", &mut a), fld(ui, "Out", &mut b))
                })
                .inner;
            let (a, b) = (a.min(c.b - fd), b.max(c.a + fd));
            self.step(&ra, |pj| pj.trim(k, a, c.b));
            self.step(&rb, |pj| pj.trim(k, c.a, b));
            let (lo, hi) = (edit::MIN_SPEED.ln() as f32, edit::MAX_SPEED.ln() as f32);
            let ramp = c.speed.len() > 1;
            if !ramp {
                let s = c.speed.first().map_or(1.0, |s| s.1);
                let mut u = s.ln() as f32;
                let r = viewer::slider(ui, "Speed", &format!("{s:.2}×"), &mut u, lo, hi, true)
                    .on_hover_text(t("Its speed throughout (a ramp: keys below)"));
                let (s, a) = (((u as f64).exp() * 100.0).round() / 100.0, c.a);
                self.step(&r, |pj| {
                    pj.speed(k, if s == 1.0 { vec![] } else { vec![(a, s)] })
                });
            }
            above(ui, "Speed ramp");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                if chip(ui, "1× – 2× – 1×", false)
                    .on_hover_text(t("Up to twice the speed over the clip's middle half, and back"))
                    .clicked()
                {
                    let (a, b) = (c.a, c.b);
                    let m = 0.25 * (b - a);
                    self.ed(|p| p.speed(k, vec![(a, 1.0), (a + m, 2.0), (b - m, 2.0), (b, 1.0)]));
                }
                if chip(ui, "Key at playhead", false)
                    .on_hover_text(t("A speed key at the playhead: keys sit on source time; the speed runs straight between them"))
                    .clicked()
                {
                    let tl = self.pj.tl();
                    match tl
                        .to_track(On::Clip(k), self.t)
                        .filter(|x| *x > c.a && *x < c.b)
                    {
                        Some(x) => {
                            let mut v = tl.clips[k].speed.clone();
                            let s = tl.clips[k].rate(x);
                            if v.is_empty() {
                                v.push((c.a, 1.0));
                            }
                            let i = v.partition_point(|p| p.0 < x);
                            v.insert(i, (x, s));
                            v.dedup_by(|q, p| q.0 - p.0 < edit::GAP);
                            self.ed(|p| p.speed(k, v));
                        }
                        None => self.err = Some(t("The playhead is not inside this clip.").into()),
                    }
                }
                if chip(ui, "Freeze frame", false)
                    .on_hover_text(t("Hold the frame at the playhead (how long: right-click Freeze on the timeline)"))
                    .clicked()
                {
                    self.freeze();
                }
                if !c.speed.is_empty()
                    && chip(ui, "1×", false)
                        .on_hover_text(t("Remove the speed keys"))
                        .clicked()
                {
                    self.ed(|p| p.speed(k, vec![]));
                }
            });
            // the ramp's keys: where (from the clip's start), how fast
            let mut keys = self
                .pj
                .tl()
                .clips
                .get(k)
                .map_or(vec![], |c| c.speed.clone());
            let mut ch = None;
            for i in 0..keys.len().min(64) {
                let (r, del) = ui
                    .horizontal(|ui| {
                        let t = mmss(keys[i].0 - c.a);
                        ui.label(
                            egui::RichText::new(t)
                                .font(FontId::monospace(12.0))
                                .color(QUIET),
                        );
                        let w = (ui.available_width() - 90.0).max(40.0);
                        let (rr, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
                        let mut u = keys[i].1.ln() as f32;
                        let r = viewer::slide(
                            ui,
                            rr,
                            ui.make_persistent_id(("ed speed key", i)),
                            &mut u,
                            lo,
                            hi,
                            true,
                        );
                        if r.changed() {
                            keys[i].1 = ((u as f64).exp() * 100.0).round() / 100.0;
                        }
                        r.widget_info(|| egui::WidgetInfo::slider(true, keys[i].1, ""));
                        let s = format!("{:.2}×", keys[i].1);
                        ui.label(egui::RichText::new(s).font(mono(12.0)).color(TEXT));
                        (
                            r,
                            square(ui, CLOSE, 24.0, "Delete this speed key", true).clicked(),
                        )
                    })
                    .inner;
                if del {
                    keys.remove(i);
                    ch = None;
                    let v = keys.clone();
                    self.ed(|p| p.speed(k, v));
                    break;
                }
                if r.changed() || r.drag_started() || r.drag_stopped() {
                    ch = Some(r);
                }
            }
            if let Some(r) = ch {
                let v = keys.clone();
                self.step(&r, |pj| pj.speed(k, v));
            }
            let tip = "Plays the clip backwards (the export does not do reversed clips yet)";
            if toggle(ui, "Reverse", None, c.rev, tip) {
                let rev = !c.rev;
                self.ed(|p| p.edit(k, |c| c.rev = rev));
            }
        }
        let w = (ui.available_width() - 8.0) / 2.0;
        ui.horizontal(|ui| {
            if btn(ui, None, "Duplicate", false, false, Some(w), true)
                .on_hover_text(t("A copy right after it"))
                .clicked()
            {
                self.ed(|p| p.dup(k));
            }
            if btn(ui, None, "Delete", false, true, Some(w), true)
                .on_hover_text(t("Del"))
                .clicked()
            {
                self.delete(k);
            }
        });
    }

    /// Replaces clip `k` with `r`'s clips as one undo step.
    fn shot(&mut self, k: usize, r: edit::Result<Vec<Clip>>) {
        // checked before the first edit, so none fails halfway: edit's undo could take such a step back only by
        // leaving it to redo
        let tl = self.pj.tl();
        let r = r.and_then(|v| {
            tl.clips
                .get(k)
                .ok_or_else(|| edit::Error(format!("no clip {k}")))?;
            v.iter().try_for_each(|c| tl.ok(c))?;
            Ok(v)
        });
        let Some(v) = self.did(r) else { return };
        self.begin();
        let mut r = self.pj.delete(k);
        for (i, c) in v.into_iter().enumerate() {
            if r.is_ok() {
                r = self.pj.insert(k + i, c);
            }
        }
        self.end();
        self.did(r);
    }

    /// The Reframe tab: the Viewer's lens presets and Dewarp, yaw, pitch, roll and zoom for the view at the playhead
    /// (a key keeps it, as the editor's views always went: per key, on the clip's track or the timeline's), the keys,
    /// their easing, following a subject, auto framing; under them what the design leaves out: the track keys go on,
    /// the whole sphere, the projection's fine tuning, camera movements, the timeline's stabilisation.
    fn view_ui(&mut self, ui: &mut Ui) {
        let tl = self.pj.tl();
        let on = self.on();
        let keys = on.and_then(|o| tl.track(o)).unwrap_or_default().to_vec();
        let title = match on {
            Some(On::Out) => t("The timeline's keys").to_string(),
            Some(On::Clip(k)) => tr!(
                "Clip {k} of {n} · {file}",
                k = k + 1,
                n = tl.clips.len(),
                file = short(&tl.files[tl.clips[k].file as usize].path)
            ),
            None => t("No clip at the playhead").into(),
        };
        let at = on.and_then(|o| tl.to_track(o, self.t));
        let place = match (keys.len(), at) {
            (0, _) => t(", no keys yet").to_string(),
            (_, None) => String::new(),
            (n, Some(x)) => match keys.iter().position(|k| (k.t - x).abs() < 1e-3) {
                Some(j) => tr!(", on key {k}", k = j + 1),
                None => match keys.partition_point(|k| k.t < x) {
                    0 => t(", before key 1").into(),
                    i if i == n => tr!(", after key {n}", n),
                    i => tr!(", between keys {i} and {j}", i, j = i + 1),
                },
            },
        };
        head(
            ui,
            &title,
            &tr!("Playhead at {at}{place}", at = mmss(self.t), place),
        );
        let mut v = self.shown();
        let v0 = v;
        let e = eye_of(&v, self.eye);
        let mut to = e;
        above(ui, "Lens");
        let names = Lens::ALL.map(Lens::name);
        if let Some(i) = viewer::seg(
            ui,
            "ed lens",
            &names,
            (!e.sphere).then_some(e.lens as usize),
            2,
            13.0,
            &[],
        ) {
            (to.lens, to.sphere) = (Lens::ALL[i], false);
        }
        let ok = !e.sphere && e.lens.bends();
        let sub = match (e.sphere, e.lens) {
            (true, _) => "The whole sphere has nothing to straighten",
            (_, Lens::Narrow) => "Narrow is always straight",
            (_, Lens::Planet) => "Tiny Planet keeps its curve",
            _ if e.dewarp => "On for this view · Wide and Linear",
            _ => "Off for this view · Wide and Linear",
        };
        let tip = "Straightens the lines that bend at the edges of Wide and Linear; a key keeps it";
        if ui
            .add_enabled_ui(ok, |ui| {
                toggle(ui, "Dewarp", Some(sub), e.dewarp && ok, tip)
            })
            .inner
        {
            to.dewarp = !e.dewarp;
        }
        let w3 = (ui.available_width() - 20.0) / 3.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (x, n, lo, hi) in [
                (&mut v.yaw, "Yaw", -180.0, 360.0),
                (&mut v.pitch, "Pitch", -90.0, 90.0),
                (&mut v.roll, "Roll", -180.0, 180.0),
            ] {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let l = above(ui, n);
                    let dv = egui::DragValue::new(x)
                        .range(lo..=hi)
                        .speed(0.5)
                        .max_decimals(1)
                        .suffix("°");
                    field(ui, w3, dv).labelled_by(l.id);
                });
            }
        });
        let ([a, b], mut z) = (e.fov(), if e.sphere { 360.0 } else { v.fov });
        let (a, b) = (a.min(z), b.max(z));
        if viewer::slider(ui, "Zoom", &format!("{z:.0}°"), &mut z, a, b, !e.sphere).changed() {
            v.fov = z;
        }
        ui.horizontal(|ui| {
            above(ui, "Keys");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if tool(ui, None, "Add key at playhead", on.is_some())
                    .on_hover_text(t("K: the viewer's view as a key"))
                    .on_disabled_hover_text(t("Move the playhead onto a clip"))
                    .clicked()
                {
                    self.key_here();
                }
            });
        });
        // the keys: select one (the playhead goes to it), delete one
        let mut act = None;
        let tl = self.pj.tl();
        for (i, key) in keys.iter().enumerate() {
            let Some(on) = on else { break };
            let at = tl.from_track(on, key.t);
            let picked = self.key == Some((on, i));
            let w = ui.available_width();
            let (r, res) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
            let p = ui.painter();
            let fill = match (picked, res.hovered()) {
                (true, _) => LINE,
                (_, true) => RAISED,
                _ => SURFACE,
            };
            p.rect_filled(r, 6.0, fill);
            let c = pos2(r.left() + 14.0, r.center().y);
            let d = 4.5;
            let dia = vec![
                c + vec2(0.0, -d),
                c + vec2(d, 0.0),
                c + vec2(0.0, d),
                c + vec2(-d, 0.0),
            ];
            p.add(egui::Shape::convex_polygon(dia, AMBER, egui::Stroke::NONE));
            let tc = at.map_or("–".into(), mmss);
            p.text(
                pos2(r.left() + 28.0, r.center().y),
                Align2::LEFT_CENTER,
                tc,
                mono(12.0),
                TEXT,
            );
            let [y, ..] = key.v.ypr();
            let s = tr!(
                "{lens} · yaw {y}°",
                lens = t(eye_of(&export::view(&key.v), self.eye).name()),
                y = format_args!("{y:.0}")
            );
            p.text(
                pos2(r.left() + 100.0, r.center().y),
                Align2::LEFT_CENTER,
                s,
                FontId::proportional(12.0),
                SECOND,
            );
            let x = Rect::from_center_size(pos2(r.right() - 15.0, r.center().y), vec2(22.0, 22.0));
            let xr = ui.interact(x, ui.make_persistent_id(("ed key del", i)), Sense::click());
            let hot = xr.hovered();
            icon(
                ui.painter(),
                x.shrink(5.0),
                CLOSE,
                2.0,
                if hot { TEXT } else { QUIET },
            );
            if xr.on_hover_text(t("Delete this key")).clicked() {
                act = Some((i, false));
            } else if res.on_hover_text(t("The playhead to this key")).clicked() {
                act = Some((i, true));
            }
        }
        let ease_of = |e: Ease| t(EASES.iter().find(|x| x.0 == e).map_or("", |x| x.1));
        // the picked key's easing, which new keys take too
        let pk = (self.key)
            .filter(|k| Some(k.0) == on)
            .and_then(|(_, i)| keys.get(i).map(|k| (i, k.e)));
        let mut ease = pk.map_or(self.ease, |k| k.1);
        let half = (ui.available_width() - 8.0) / 2.0;
        let run = self.trk.as_ref().map(|t| t.t.st());
        let straight = !self.pano && look_of(&v) == Look::Perspective;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("ed ease")
                .width(half - 8.0)
                .selected_text(ease_of(ease))
                .show_ui(ui, |ui| {
                    for (x, n) in EASES {
                        ui.selectable_value(&mut ease, x, t(n));
                    }
                })
                .response
                .on_hover_text(t("The easing into the picked key, and new keys'"));
            match &run {
                Some(st) if !st.over() => {
                    if btn(ui, None, "Stop", false, true, Some(half), true)
                        .on_hover_text(st.line("Tracking"))
                        .clicked()
                    {
                        (self.trk.as_ref().unwrap().t.stop).store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                _ => {
                    let tip = "Drag a box around a subject in the viewer: it is followed from the playhead to the clip's \
                               end, and the clip gets keys that keep it in view";
                    if btn(ui, Some(viewer::PICK), "Follow a subject", self.arm, false, Some(half), straight)
                        .on_hover_text(t(tip))
                        .on_disabled_hover_text(t("Tracking needs a straight view: Narrow, or Linear with Dewarp"))
                        .clicked()
                    {
                        self.arm = !self.arm;
                    }
                }
            }
        });
        if ease != pk.map_or(self.ease, |k| k.1) {
            self.ease = ease;
            if let (Some((i, _)), Some(on)) = (pk, on) {
                let r = match on {
                    On::Out => self.pj.edit_out(|o| o.view[i].e = ease),
                    On::Clip(k) => self.pj.edit(k, |c| c.view[i].e = ease),
                };
                self.did(r);
            }
        }
        let fits = !self.pano && matches!(look_of(&v), Look::Perspective | Look::Panini);
        if btn(ui, Some(viewer::WAND), "Key the clip by auto framing", false, false, Some(ui.available_width()), fits)
            .on_hover_text(
                t("The clip at the playhead gets keys over all of it that follow its main subject, else the direction of \
                 travel (its whole recording is analyzed first)"),
            )
            .on_disabled_hover_text(t("Auto framing keys a straight or Wide view, not the 360 frame"))
            .clicked()
            && let Err(e) = self.frame()
        {
            self.err = Some(e);
        }
        viewer::text(
            ui,
            "Keys along the clip's main subject, else the way it travels.",
            12.0,
            QUIET,
        );
        if let Some(st) = &run {
            let w =
                ["Tracking", "Auto framing"][self.trk.as_ref().is_some_and(|t| t.t.auto) as usize];
            ui.horizontal_wrapped(|ui| {
                viewer::text(
                    ui,
                    &st.line(if st.over() { "Last run" } else { w }),
                    12.0,
                    SECOND,
                );
                if !st.over() && viewer::quiet(ui, None, "Cancel", false).clicked() {
                    (self.trk.as_ref().unwrap().t.stop)
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
        rule(ui);
        caps(ui, "Keys on");
        let tips = [
            "Keys on the clip's own track move with its picture through trims and speed changes",
            "Keys on the output's time, for clips without keys of their own",
        ];
        if let Some(i) = viewer::seg(
            ui,
            "ed whole",
            &["The clip", "The timeline"],
            Some(self.whole as usize),
            2,
            13.0,
            &tips,
        ) {
            self.whole = i == 1;
        }
        if viewer::quiet(ui, None, "Show the whole sphere (equirect)", e.sphere)
            .on_hover_text(t(
                "The whole frame flat as the view, 360° across and 180° high",
            ))
            .clicked()
        {
            to.sphere = !e.sphere;
        }
        if v.mode == Mode::Planet {
            viewer::slider(ui, "Planet distance", &format!("{:.2}", v.planet), &mut v.planet, 0.0, 1.0, true)
                .on_hover_text(t("1 stereographic (tiny planet), 0 rectilinear: between them Wide and Linear without Dewarp"));
        }
        if look_of(&v) == Look::Panini {
            viewer::slider(
                ui,
                "Panini",
                &format!("{:.2}", v.panini),
                &mut v.panini,
                0.01,
                1.0,
                true,
            )
            .on_hover_text(t("How far Wide with Dewarp keeps verticals straight"));
        }
        if to != e {
            (v, self.eye) = (e.turn(to, &v), to);
        }
        if v.yaw != v0.yaw
            || v.pitch != v0.pitch
            || v.roll != v0.roll
            || v.fov != v0.fov
            || v.mode != v0.mode
            || v.planet != v0.planet
            || v.panini != v0.panini
        {
            (self.free, self.dirty) = (Some(v), true);
        }
        match act {
            Some((i, true)) => {
                if let Some(on) = on {
                    self.key = Some((on, i));
                    if let Some(t) = self.pj.tl().from_track(on, keys[i].t) {
                        self.seek(t);
                        self.free = None;
                    }
                }
            }
            Some((i, false)) => {
                if let Some(on) = on {
                    self.ed(|p| p.unkey(on, i));
                    self.key = None;
                }
            }
            None => {}
        }
        rule(ui);
        caps(ui, "Camera movements");
        viewer::text(ui, "From the viewer's view, at the playhead.", 12.0, QUIET);
        let mut l = self.pdur.ln() as f32;
        if inline(
            ui,
            "ed pdur",
            "Length",
            64.0,
            &mut l,
            0.2f32.ln(),
            20f32.ln(),
            true,
            &format!("{:.1} s", self.pdur),
        )
        .changed()
        {
            self.pdur = ((l as f64).exp() * 10.0).round() / 10.0;
        }
        let s = format!("{:.2}", self.turns);
        inline(
            ui,
            "ed turns",
            "Turns",
            64.0,
            &mut self.turns,
            -8.0,
            8.0,
            true,
            &s,
        )
        .on_hover_text(t("Orbit's turns"));
        let (v, d) = (to_edit(&self.shown()), self.pdur);
        let right = edit::View {
            q: (glam::Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2) * v.q).normalize(),
            ..v
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            if chip(ui, "Orbit", false)
                .on_hover_text(t("Turns about the vertical"))
                .clicked()
            {
                self.preset(edit::view::preset::orbit(v, d, self.turns));
            }
            if chip(ui, "Whip pan", false)
                .on_hover_text(t("A fast pan 90° to the right"))
                .clicked()
            {
                self.preset(edit::view::preset::whip(v, right, d, 20.0));
            }
            if chip(ui, "Zoom in", false).clicked() {
                self.preset(edit::view::preset::zoom(v, (v.fov * 0.5).max(10.0), d));
            }
            if chip(ui, "Push in", false).clicked() {
                self.preset(edit::view::preset::push(v, d, 0.7));
            }
            if chip(ui, "Planet unfold", false).clicked() {
                self.preset(edit::view::preset::planet(v, d, false));
            }
            if chip(ui, "Planet fold", false).clicked() {
                self.preset(edit::view::preset::planet(v, d, true));
            }
        });
        rule(ui);
        const LOCKS: [stab::Lock; 4] = [
            stab::Lock::Free,
            stab::Lock::Horizon,
            stab::Lock::Direction,
            stab::Lock::Forward,
        ];
        let (mut lock, mut smooth) = (self.x.stab, self.x.smooth);
        ui.horizontal(|ui| {
            caps(ui, "Stabilization · the whole edit");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if viewer::switch(ui, lock.is_some(), true, "Stabilization")
                    .on_hover_text(t("Stabilization from the camera's gyro, for every clip"))
                    .clicked()
                {
                    lock = lock.xor(Some(stab::Lock::Horizon));
                }
            });
        });
        let cur = lock.and_then(|m| LOCKS.iter().position(|&l| l == m));
        let tips = [
            "",
            "",
            "",
            "Looks along the direction of travel, not where the camera points; reads each clip's motion first",
        ];
        let names = ["Free", "Horizon", "Direction", "Forward"];
        if let Some(i) = viewer::seg(ui, "ed lock", &names, cur, 4, 12.0, &tips) {
            lock = Some(LOCKS[i]);
        }
        let mut sm = smooth as f32;
        let s = tr!("{n} s", n = format_args!("{smooth:.2}"));
        if viewer::slider(
            ui,
            "Smoothing",
            &s,
            &mut sm,
            0.0,
            gyro::SMOOTH_MAX as f32,
            lock.is_some(),
        )
        .on_hover_text(t(
            "σ of the smoothed camera path (0: follow the camera; a lock still levels)",
        ))
        .changed()
        {
            smooth = (sm as f64 / 0.05).round() * 0.05;
        }
        self.stab(lock, smooth);
    }

    /// An empty timeline takes stabilisation `st` with the clips that come with it: no undo step of its own.
    fn adopt(&mut self, st: (gyro::Mode, f64)) {
        self.stab(st.0, st.1);
        (self.xs.stab, self.xs.smooth) = st;
    }

    /// Sets the stabilisation (whole timeline) and asks for its poses.
    pub fn stab(&mut self, lock: gyro::Mode, smooth: f64) {
        if (lock, smooth) != (self.x.stab, self.x.smooth) {
            (self.x.stab, self.x.smooth, self.dirty) = (lock, smooth, true);
            for p in self.clip_files() {
                self.info(&p);
            }
        }
    }

    /// The Colour tab: the selected clip's look and its intensity, its colour adjustments.
    fn colour_ui(&mut self, ui: &mut Ui) {
        let Some(k) = self.clip_head(
            ui,
            "Its look and color adjustments",
            "Select a clip for its look and adjustments.",
        ) else {
            return;
        };
        let c = self.pj.tl().clips[k].clone();
        above(ui, "Look");
        let mut id = c.look.clone();
        egui::ComboBox::from_id_salt("ed look")
            .width(ui.available_width())
            .selected_text(if id.is_empty() {
                t("None")
            } else {
                t(name(&id))
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut id, String::new(), t("None"));
                for l in fx::Look::ALL {
                    ui.selectable_value(&mut id, l.name().to_string(), t(l.name()));
                }
                // the .cube files imported
                let mut own: Vec<&String> = (self.vw.cubes.keys())
                    .filter(|c| fx::Look::ALL.iter().all(|l| l.name() != *c))
                    .collect();
                own.sort();
                for c in own {
                    ui.selectable_value(&mut id, c.clone(), name(c))
                        .on_hover_text(c);
                }
            });
        if id != c.look {
            self.ed(|p| p.edit(k, |c| c.look = id.clone()));
        }
        let mut amt = c.amt;
        let s = format!("{:.0} %", 100.0 * amt);
        let r = viewer::slider(ui, "Intensity", &s, &mut amt, 0.0, 1.0, !c.look.is_empty());
        self.step(&r, |pj| pj.edit(k, |c| c.amt = amt));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            if tool(ui, None, "Import .cube…", true)
                .on_hover_text(t(
                    "A 1D or 3D LUT (Adobe / Resolve .cube) as this clip's look",
                ))
                .clicked()
            {
                self.dialog(Dlg::Cube);
            }
            if tool(ui, None, "Look on every clip", true).clicked() {
                self.begin();
                for j in 0..self.pj.tl().clips.len() {
                    let id = c.look.clone();
                    let _ = self.pj.edit(j, |x| (x.look, x.amt) = (id, c.amt));
                }
                self.end();
                self.changed();
            }
        });
        rule(ui);
        let mut a = c.adj;
        ui.horizontal(|ui| {
            caps(ui, "Adjustments");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if viewer::quiet(ui, None, "Reset", false)
                    .on_hover_text(t("All back to none"))
                    .clicked()
                {
                    a = fx::Params::default();
                }
            });
        });
        let r = (doc::ADJ.iter().zip(doc::adj(&mut a)))
            .map(|((key, n, lo, hi), v)| {
                let s = format!("{:.2}", *v);
                inline(ui, key, n, 104.0, v, *lo, *hi, true, &s)
            })
            .reduce(|p, q| p | q)
            .expect("adjustments");
        // the picture changes, the clips stay: no `changed` (playback goes on)
        self.slide(&r, a != c.adj, |e| {
            let x = e.pj.edit(k, |c| c.adj = a);
            e.err = x.err().map(|e| e.0);
            e.dirty = true;
        });
        if tool(ui, None, "Adjustments on every clip", true).clicked() {
            self.begin();
            for j in 0..self.pj.tl().clips.len() {
                let _ = self.pj.edit(j, |x| x.adj = a);
            }
            self.end();
            self.dirty = true;
        }
    }

    /// The Audio tab: the selected clip's mute, volume and its points; the music under the whole edit, its gain and
    /// ducking; the clean up of every clip's sound.
    fn audio_ui(&mut self, ui: &mut Ui) {
        let tl = self.pj.tl();
        match self.sel.filter(|&k| k < tl.clips.len()) {
            Some(k) if tl.clips[k].hold == 0.0 => {
                let c = tl.clips[k].clone();
                let title = tr!(
                    "Clip {k} of {n} · {file}",
                    k = k + 1,
                    n = tl.clips.len(),
                    file = short(&tl.files[c.file as usize].path)
                );
                let mut mute = c.mute;
                ui.horizontal_top(|ui| {
                    let w = (ui.available_width() - 92.0).max(80.0);
                    ui.allocate_ui(vec2(w, 0.0), |ui| {
                        ui.set_width(w);
                        head(ui, &title, "Its own sound, under the edit's music");
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ui.add_space(0.0);
                        if viewer::switch(ui, mute, true, "Mute")
                            .on_hover_text(t("No sound from this clip"))
                            .clicked()
                        {
                            mute = !mute;
                        }
                        ui.label(egui::RichText::new(t("Mute")).color(SECOND));
                    });
                });
                if mute != c.mute {
                    self.ed(|p| p.edit(k, |c| c.mute = mute));
                }
                if c.vol.len() <= 1 {
                    let mut g = c.vol.first().map_or(1.0, |v| v.1);
                    let r =
                        viewer::slider(ui, "Volume", &format!("{g:.2}×"), &mut g, 0.0, 4.0, true);
                    let (g, a) = ((g * 100.0).round() / 100.0, c.a);
                    self.step(&r, |pj| {
                        pj.edit(k, |c| c.vol = if g == 1.0 { vec![] } else { vec![(a, g)] })
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    if chip(ui, "Point at playhead", false)
                        .on_hover_text(t("A volume point at the playhead, at the volume there: drag it on the timeline"))
                        .clicked()
                    {
                        let tl = self.pj.tl();
                        match tl
                            .to_track(On::Clip(k), self.t)
                            .filter(|x| *x >= c.a && *x <= c.b)
                        {
                            Some(x) => {
                                let g = tl.at(self.t).map_or(1.0, |e| e.gain.max(0.0));
                                let mut v = c.vol.clone();
                                v.retain(|p| (p.0 - x).abs() >= edit::GAP);
                                let i = v.partition_point(|p| p.0 < x);
                                v.insert(i, (x, if c.mute { 1.0 } else { g }));
                                self.ed(|p| p.edit(k, |c| c.vol = v));
                            }
                            None => self.err = Some(t("The playhead is not inside this clip.").into()),
                        }
                    }
                    let fade = (0.5f64).min(0.5 * (c.b - c.a));
                    if chip(ui, "Fade in", false).on_hover_text(t("From silence over half a second")).clicked() {
                        let mut v = c.vol.clone();
                        v.retain(|p| p.0 > c.a + fade);
                        let g = c.vol.first().map_or(1.0, |p| p.1);
                        v.splice(0..0, [(c.a, 0.0), (c.a + fade, g)]);
                        self.ed(|p| p.edit(k, |c| c.vol = v));
                    }
                    if chip(ui, "Fade out", false).on_hover_text(t("To silence over half a second")).clicked() {
                        let mut v = c.vol.clone();
                        v.retain(|p| p.0 < c.b - fade);
                        let g = c.vol.last().map_or(1.0, |p| p.1);
                        v.extend([(c.b - fade, g), (c.b, 0.0)]);
                        self.ed(|p| p.edit(k, |c| c.vol = v));
                    }
                    if chip(ui, "Flat", false).on_hover_text(t("No points: the volume above throughout")).clicked() {
                        self.ed(|p| p.edit(k, |c| c.vol.clear()));
                    }
                });
                // the points: where (from the clip's start), how loud
                let mut pts = c.vol.clone();
                let mut ch = None;
                for i in 0..pts.len().min(64) {
                    let (r, del) = ui
                        .horizontal(|ui| {
                            let t = mmss(pts[i].0 - c.a);
                            ui.label(
                                egui::RichText::new(t)
                                    .font(FontId::monospace(12.0))
                                    .color(QUIET),
                            );
                            let w = (ui.available_width() - 82.0).max(40.0);
                            let (rr, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
                            let r = viewer::slide(
                                ui,
                                rr,
                                ui.make_persistent_id(("ed vol point", i)),
                                &mut pts[i].1,
                                0.0,
                                4.0,
                                true,
                            );
                            let s = format!("{:.2}", pts[i].1);
                            ui.label(egui::RichText::new(s).font(mono(12.0)).color(TEXT));
                            (
                                r,
                                square(ui, CLOSE, 24.0, "Delete this point", true).clicked(),
                            )
                        })
                        .inner;
                    if del {
                        pts.remove(i);
                        let v = pts.clone();
                        self.ed(|p| p.edit(k, |c| c.vol = v));
                        ch = None;
                        break;
                    }
                    if r.changed() || r.drag_started() || r.drag_stopped() {
                        ch = Some(r);
                    }
                }
                if let Some(r) = ch {
                    let v = pts.clone();
                    self.step(&r, |pj| pj.edit(k, |c| c.vol = v));
                }
            }
            Some(_) => head(ui, "A freeze frame", "Freeze frames are silent."),
            None => head(ui, "No clip selected", "Select a clip for its volume."),
        }
        rule(ui);
        caps(ui, "Music · the whole edit");
        match self.pj.tl().out.music.clone() {
            Some(mut m) => {
                let f = self.pj.tl().files[m.file as usize].clone();
                let mut o = m.offset;
                let (ro, gone) = ui
                    .horizontal(|ui| {
                        let w = (ui.available_width() - 122.0).max(60.0);
                        let ro = ui
                            .allocate_ui(vec2(w, 0.0), |ui| {
                                ui.set_width(w);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    let s = egui::RichText::new(name(&f.path)).font(medium(13.0)).color(TEXT);
                                    ui.add(egui::Label::new(s).wrap());
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        let s = tr!("{len} · from ", len = mmss(f.dur));
                                        ui.label(egui::RichText::new(s).font(FontId::monospace(12.0)).color(QUIET));
                                        ui.scope(|ui| {
                                            let s = ui.style_mut();
                                            s.override_font_id = Some(FontId::monospace(12.0));
                                            s.spacing.button_padding = vec2(2.0, 0.0);
                                            s.spacing.interact_size.y = 18.0;
                                            let v = &mut s.visuals.widgets.inactive;
                                            v.weak_bg_fill = egui::Color32::TRANSPARENT;
                                            v.bg_stroke = egui::Stroke::NONE;
                                            v.fg_stroke.color = QUIET;
                                            ui.add(
                                                egui::DragValue::new(&mut o)
                                                    .range(-600.0..=f.dur)
                                                    .speed(0.05)
                                                    .custom_formatter(|t, _| match t < 0.0 {
                                                        true => format!("−{}", mmss(-t)),
                                                        false => mmss(t),
                                                    }),
                                            )
                                            .on_hover_text(t("Where in the music the edit starts: drag, or click to type seconds"))
                                        })
                                        .inner
                                    })
                                    .inner
                                })
                                .inner
                            })
                            .inner;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let gone = square(ui, CLOSE, 28.0, "Remove the music", true).clicked();
                            if tool(ui, None, "Replace…", true)
                                .on_hover_text(t("MP3, FLAC, WAV, Ogg Vorbis, M4A"))
                                .clicked()
                            {
                                self.dialog(Dlg::Music);
                            }
                            (ro, gone)
                        })
                        .inner
                    })
                    .inner;
                self.step(&ro, |pj| {
                    pj.edit_out(|x| x.music.as_mut().unwrap().offset = o)
                });
                if gone {
                    let r = self.pj.edit_out(|o| o.music = None);
                    self.did(r);
                    return self.clean(ui);
                }
                let s = format!("{:.2}×", m.gain);
                let r = inline(ui, "ed gain", "Gain", 44.0, &mut m.gain, 0.0, 2.0, true, &s);
                let g = m.gain;
                self.step(&r, |pj| pj.edit_out(|o| o.music.as_mut().unwrap().gain = g));
                let tip = "The music dips while the clips have sound";
                if toggle(ui, "Duck under clip audio", None, m.duck, tip) {
                    let d = !m.duck;
                    let r = self.pj.edit_out(|o| o.music.as_mut().unwrap().duck = d);
                    self.did(r);
                }
            }
            None => {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(t("No music")).color(SECOND));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if tool(ui, None, "Import…", true)
                            .on_hover_text(t(
                                "MP3, FLAC, WAV, Ogg Vorbis, M4A, ducked under the clips",
                            ))
                            .clicked()
                        {
                            self.dialog(Dlg::Music);
                        }
                    });
                });
                viewer::text(ui, "Or drop a music file on the window.", 12.0, QUIET);
            }
        }
        self.clean(ui);
    }

    /// The Audio tab's clean up of every clip's sound: the wind filter and voice denoise with their strengths.
    fn clean(&mut self, ui: &mut Ui) {
        rule(ui);
        caps(ui, "Clean up · the whole edit");
        let was = (self.x.wind, self.x.denoise);
        for (i, (n, sub, tip)) in [
            (
                "Wind filter",
                "Wind rumble down, everything else kept",
                "On the clips' audio (preview and export), before Voice denoise",
            ),
            (
                "Voice denoise",
                "RNNoise: keeps speech, turns everything else down",
                "RNNoise on the clips' audio (preview and export)",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let v = if i == 0 {
                &mut self.x.wind
            } else {
                &mut self.x.denoise
            };
            let (mut on, mut s) = (v.is_some(), v.unwrap_or(1.0));
            if toggle(ui, n, Some(sub), on, tip) {
                on = !on;
            }
            let t = format!("{s:.2}");
            inline(
                ui,
                ["ed wind", "ed denoise"][i],
                "Strength",
                64.0,
                &mut s,
                0.0,
                1.0,
                on,
                &t,
            );
            *v = on.then_some(s);
        }
        let now = (self.x.wind, self.x.denoise);
        if now != was {
            self.last = now;
            if self.playing {
                self.pause();
                self.play();
            }
        }
        let s = "The wind filter runs first. Both play in the preview and go into the export.";
        viewer::text(ui, s, 12.0, QUIET);
        if let Some(s) = &self.snd
            && !s.live()
        {
            viewer::text(ui, "No audio output: the preview runs silent.", 12.0, QUIET);
        }
    }

    /// The Effects tab: the effects of the Effects screen on the selected clip's recording, its span the range (`lab`;
    /// `set`: the Export sheet's settings they export with), or the overlays over the whole edit.
    fn fx_ui(&mut self, ui: &mut Ui, lab: &mut Lab, set: crate::export::Set) {
        let tips = [
            "Effects on the selected clip's recording",
            "Text, stickers and nadir patches over the whole edit",
        ];
        if let Some(i) = viewer::seg(
            ui,
            "ed fx",
            &["Effect", "Overlays"],
            Some(self.over as usize),
            2,
            13.0,
            &tips,
        ) {
            self.over = i == 1;
        }
        if self.over {
            return self.over_ui(ui);
        }
        let Some(k) = self.clip_head(
            ui,
            "Its recording, the clip's span the effect's range",
            "Select a clip: the effects work on its recording, its span the range.",
        ) else {
            return;
        };
        if self.pj.tl().clips[k].hold > 0.0 {
            viewer::text(
                ui,
                "A freeze frame has no span for an effect.",
                13.0,
                SECOND,
            );
            return;
        }
        if lab.tab(ui, set) {
            match lab.timeline() {
                Ok((tl, st)) => self.replace(tl, st),
                Err(e) => lab.err = Some(e),
            }
        }
    }

    /// The overlays, drawn on every frame after the colour: text, stickers, nadir patches.
    fn over_ui(&mut self, ui: &mut Ui) {
        viewer::text(
            ui,
            "Drawn on every frame after the color; sphere placements belong to a 360 export.",
            12.0,
            QUIET,
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            if tool(ui, None, "Text", true).clicked() {
                self.x.over.push(Over {
                    pic: Pic::Text {
                        s: "X5Desk".into(),
                        px: 64.0,
                        rgba: [255; 4],
                    },
                    place: fx::Place::Flat {
                        at: [0.5, 0.88],
                        w: 0.3,
                        rot: 0.0,
                    },
                    opacity: 1.0,
                });
            }
            if tool(ui, None, "Sticker…", true)
                .on_hover_text(t("A PNG, as a sticker or watermark"))
                .clicked()
            {
                self.dialog(Dlg::Png);
            }
            if tool(ui, None, "Nadir patch", true)
                .on_hover_text(t("A disc over the tripod at the bottom of the sphere"))
                .clicked()
            {
                self.x.over.push(Over {
                    pic: Pic::Disc([24, 24, 24, 255]),
                    place: fx::Place::Sphere {
                        yaw: 0.0,
                        pitch: -90.0,
                        fov: 40.0,
                        roll: 0.0,
                    },
                    opacity: 1.0,
                });
            }
            if tool(ui, None, "Nadir logo…", true)
                .on_hover_text(t("A PNG over the tripod"))
                .clicked()
            {
                self.dialog(Dlg::Nadir);
            }
        });
        let o0 = self.x.over.clone();
        let mut del = None;
        for (i, o) in self.x.over.iter_mut().enumerate() {
            ui.push_id(("ed over", i), |ui| {
                rule(ui);
                ui.horizontal(|ui| {
                    let s = match &o.pic {
                        Pic::Text { .. } => t("Text").to_string(),
                        Pic::Png(p) => name(p).to_string(),
                        Pic::Disc(_) => t("Nadir disc").to_string(),
                    };
                    caps(ui, &s);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if square(ui, CLOSE, 24.0, "Remove it", true).clicked() {
                            del = Some(i);
                        }
                    });
                });
                match &mut o.pic {
                    Pic::Text { s, px, rgba } => {
                        ui.add(egui::TextEdit::singleline(s).desired_width(f32::INFINITY));
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(px).range(8.0..=400.0).suffix(t(" px")));
                            ui.color_edit_button_srgba_unmultiplied(rgba);
                        });
                    }
                    Pic::Disc(c) => {
                        ui.color_edit_button_srgba_unmultiplied(c);
                    }
                    Pic::Png(_) => {}
                }
                let flat = matches!(o.place, fx::Place::Flat { .. });
                match viewer::seg(
                    ui,
                    "place",
                    &["Flat", "Sphere"],
                    Some(!flat as usize),
                    2,
                    13.0,
                    &[],
                ) {
                    Some(0) if !flat => {
                        o.place = fx::Place::Flat {
                            at: [0.5, 0.5],
                            w: 0.3,
                            rot: 0.0,
                        }
                    }
                    Some(1) if flat => {
                        o.place = fx::Place::Sphere {
                            yaw: 0.0,
                            pitch: 0.0,
                            fov: 30.0,
                            roll: 0.0,
                        }
                    }
                    _ => {}
                }
                let sl = |ui: &mut Ui, id: &str, n: &str, v: &mut f32, lo: f32, hi: f32| {
                    let s = format!("{:.2}", *v);
                    inline(ui, id, n, 64.0, v, lo, hi, true, &s);
                };
                match &mut o.place {
                    fx::Place::Flat { at, w, rot } => {
                        sl(ui, "x", "x", &mut at[0], 0.0, 1.0);
                        sl(ui, "y", "y", &mut at[1], 0.0, 1.0);
                        sl(ui, "w", "Width", w, 0.01, 1.0);
                        sl(ui, "rot", "Rotation", rot, -180.0, 180.0);
                    }
                    fx::Place::Sphere {
                        yaw,
                        pitch,
                        fov,
                        roll,
                    } => {
                        sl(ui, "yaw", "Yaw", yaw, -180.0, 180.0);
                        sl(ui, "pitch", "Pitch", pitch, -90.0, 90.0);
                        sl(ui, "fov", "Size (°)", fov, 1.0, 170.0);
                        sl(ui, "roll", "Roll", roll, -180.0, 180.0);
                    }
                }
                sl(ui, "op", "Opacity", &mut o.opacity, 0.0, 1.0);
            });
        }
        if let Some(i) = del {
            self.x.over.remove(i);
        }
        if self.x.over != o0 {
            self.dirty = true;
        }
    }
}

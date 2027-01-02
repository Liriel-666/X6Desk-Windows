//! The Export sheet, over the screen an "Export…" came from (the Viewer, the Library, the editor, Effects): the source
//! line; the presets with their size and rate, the default marked, and Custom… (output, size, codec, depth, bitrate
//! or QP, frame rate); the range; the look and its adjustments; processing (RAFT seam, colour matching, stabilisation,
//! face and plate blur); audio (wind filter, voice denoise); stills of the frame shown (JPEG quality, noise reduction,
//! a 360 or a view grab); save as (name, folder); the estimate; Cancel and Export, which queues the job for Activity.
//! A photo gets its output, JPEG quality, look and blur; a timeline or an effect what it does not bring itself. Export
//! keeps what the user set ([`Exp::kept`], which persists); Cancel, the close button and Escape put every setting back
//! as it was when the sheet opened.

use super::*;
use crate::{theme::*, viewer};
use egui::{
    Align, Align2, Color32, FontId, Layout, Rect, Response, Role, Sense, Ui, WidgetInfo, pos2, vec2,
};

/// What the sheet exports.
#[derive(Default)]
pub(super) enum Of {
    /// the source ([`Exp::src`]) over [`Exp::range`]
    #[default]
    Clip,
    /// an editor timeline: the editor's, or an Effects editing preset's
    Tl(Box<Tl>),
    /// an Effects pass over a span of its source
    Lab(Spec, [f64; 2], Lab),
}

#[derive(Default)]
pub struct Sheet {
    pub(super) of: Of,
    /// the settings before a timeline's or an effect's own went in: back on close, but for what the user set
    back: Option<Set>,
    /// what was kept when it opened, and the settings, range, folder and folder picked then: what Cancel puts back
    kept: Option<Set>,
    was: (Set, [f64; 2], PathBuf, Option<PathBuf>),
    /// only 360 (true) or only flat presets (an effect's kind)
    only: Option<bool>,
    /// Custom… open
    custom: bool,
    /// the Save as name, and whether the user wrote it (else the one the settings make, [`named`])
    pub(super) name: String,
    pub(super) own: bool,
    /// the source's frame rate: its frames, the estimate's
    rate: Option<edit::Rate>,
    /// the audio's bit rate as the export writes it: a file's or an effect's source AAC ([`written`]: copied unless
    /// the wind filter or denoise mix it, 360° audio always mixed), a timeline's [`soundtrack`]; None: no audio
    aac: Option<f64>,
    /// "In to out" picked
    part: bool,
    /// the free space of a folder's disk, looked up once per folder
    free: Option<(PathBuf, Option<u64>)>,
    /// a still queued from here
    grabbed: Option<String>,
    /// test hook: scrolled to the end; to the Background row, its colour picker open
    end: bool,
    row: bool,
    /// when it was first drawn (egui's time): it fades in from then ([`Exp::fading`])
    at: Option<f64>,
}

impl Sheet {
    /// The audio's bit rate in an export with `x`: a file's or an effect's AAC copied, or mixed at [`ABR`] for the
    /// wind filter or denoise, or as 360° audio; a timeline's soundtrack.
    pub(super) fn abr(&self, x: &Set) -> Option<f64> {
        match &self.of {
            Of::Tl(_) => self.aac,
            _ => (self.aac).map(|r| match x.wind.or(x.denoise) {
                Some(_) => ABR as f64,
                None => r,
            }),
        }
    }
}

/// The sheet's widths: at most this wide, this far from the window's edges; header and footer heights.
const W: f32 = 820.0;
const EDGE: f32 = 24.0;
const HEAD: f32 = 78.0;
const FOOT: f32 = 70.0;

/// A preset card's title and its line: `5760 × 2880 · 120 Mbit/s`, or with the size in the name its codec first.
pub(crate) fn card_text(i: usize) -> (String, String) {
    let (_, n, _, [w, h], c, _, mbps) = PRESETS[i];
    let (c, n, mbps) = (
        if c == Codec::H264 { "H.264" } else { "HEVC" },
        t(n),
        format_args!("{mbps:.0}"),
    );
    match n.rsplit_once(' ') {
        Some((s, _)) if n.contains('×') => {
            (s.into(), tr!("{codec} · {mbps} Mbit/s", codec = c, mbps))
        }
        _ => (n.into(), tr!("{w} × {h} · {mbps} Mbit/s", w, h, mbps)),
    }
}

/// The size of a video at a constant rate over `len` s with its audio at `abr` bit/s, in bytes (the container left
/// out); None at a constant quality, whose size depends on the picture.
pub(crate) fn bytes(x: &Set, len: f64, abr: f64) -> Option<u64> {
    x.qp.is_none()
        .then(|| ((x.mbps as f64 * 1e6 + abr) * len / 8.0).round() as u64)
}

/// The bit rate of the first AAC track of `files`, the one crate export takes (its samples' bytes over their length),
/// and whether a plain cut copies it (`export::copied`: not 360° audio, which is mixed to stereo); None without one.
pub(crate) fn aac(files: &[PathBuf]) -> Option<(f64, bool)> {
    files.iter().find_map(|f| {
        let m = Mp4::open(f).ok()?;
        let t = (m.tracks.iter()).find(|t| matches!(t.codec, mp4::Codec::Aac { .. }))?;
        let (b, d) =
            (t.samples.iter()).fold((0, 0), |(b, d), s| (b + s.size as u64, d + s.dur as u64));
        (d > 0).then(|| {
            let r = b as f64 * 8.0 * t.timescale as f64 / d as f64;
            (r, ::export::copied(t))
        })
    })
}

/// The bit rate at which a plain cut of `files` writes their audio: [`aac`]'s, or the mix's [`ABR`].
fn written(files: &[PathBuf]) -> Option<f64> {
    aac(files).map(|(r, copied)| if copied { r } else { ABR as f64 })
}

/// A timeline's soundtrack as crate export writes it, bit/s over the timeline: its clips' AAC copied at their own rates
/// when it plays them as cut (`export::plain`) and all can be copied, else the mix at [`ABR`] once a clip sounds or
/// music plays; None without either.
pub(crate) fn soundtrack(e: &Tl) -> Option<f64> {
    let tl = &e.tl;
    let r: Vec<_> = (0..tl.files.len())
        .map(|i| match e.files.get(i) {
            Some(f) if !f.is_empty() => aac(f),
            _ => aac(&[PathBuf::from(&tl.files[i].path)]),
        })
        .collect();
    let of = |k: usize| r.get(tl.clips[k].file as usize).copied().flatten();
    let n = tl.clips.len();
    let copied = |k: usize| of(k).is_some_and(|x| x.1);
    if ::export::plain(tl, e.denoise, e.wind) && (0..n).all(copied) {
        let len = |k: usize| tl.frames(k).end - tl.frames(k).start;
        let b: f64 = (0..n)
            .map(|k| of(k).unwrap().0 * tl.out.fps.t(len(k)))
            .sum();
        return (tl.dur() > 0.0).then(|| b / tl.dur());
    }
    let sounds = |k: usize| tl.clips[k].hold == 0.0 && !tl.clips[k].mute && of(k).is_some();
    (tl.out.music.is_some() || (0..n).any(sounds)).then_some(ABR as f64)
}

/// `328 MB`, `1.6 TB`: a size estimated or free.
pub(crate) fn about(b: u64) -> String {
    match b {
        0..999_500_000 => tr!(
            "{n} MB",
            n = format_args!("{:.0}", (b as f64 / 1e6).max(1.0))
        ),
        999_500_000..999_500_000_000 => tr!("{n} GB", n = format_args!("{:.1}", b as f64 / 1e9)),
        _ => tr!("{n} TB", n = format_args!("{:.1}", b as f64 / 1e12)),
    }
}

/// The footer's size: `About 5 MB`, and the audio's part of it when there is audio: `About 5 MB, 0.7 MB of it audio`.
pub(crate) fn size_text(b: u64, audio: u64) -> String {
    let size = about(b);
    match audio {
        0 => tr!("About {size}", size),
        a @ ..9_950_000 => {
            let mb = format_args!("{:.1}", (a as f64 / 1e6).max(0.1));
            tr!("About {size}, {mb} MB of it audio", size, mb)
        }
        a => tr!("About {size}, {audio} of it audio", size, audio = about(a)),
    }
}

/// `under a minute`, `about 1:12`: how long `frames` take at `fps`.
pub(crate) fn takes(frames: f64, fps: f64) -> String {
    match (frames / fps).round() as u64 {
        0..60 => t("under a minute").into(),
        s @ 60..3600 => tr!("about {t}", t = format_args!("{}:{:02}", s / 60, s % 60)),
        s => tr!(
            "about {t}",
            t = format_args!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        ),
    }
}

/// The free space of the disk `d` is on (its nearest folder there: an export folder is made at the first export).
pub(super) fn free_at(d: &Path) -> Option<u64> {
    let a = d.ancestors().find(|a| a.is_dir())?;
    media::part::avail(a).ok().map(|s| s.free)
}

/// `p` with the home folder as `~`.
pub(crate) fn tilde(p: &Path) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(h) if !h.as_os_str().is_empty() && p.starts_with(&h) => Path::new("~")
            .join(p.strip_prefix(&h).unwrap())
            .display()
            .to_string(),
        _ => p.display().to_string(),
    }
}

/// Why `n` cannot name a file, if it cannot.
fn bad_name(n: &str) -> Option<&'static str> {
    match n.trim() {
        "" => Some(t("Give the file a name.")),
        "." | ".." => Some(t("That name is no file's.")),
        n if n.contains(['/', '\0']) || cfg!(windows) && n.contains(['\\', ':']) => {
            Some(t("A name holds no folders: pick the folder with Change…."))
        }
        _ => None,
    }
}

/// `k` with what changed from `a` to `b`, the output format (preset, size, codec, depth, rate) as one: what the user
/// set in a timeline's or an effect's sheet, over what was kept.
pub(crate) fn merge(mut k: Set, a: &Set, b: &Set) -> Set {
    let f = |x: &Set| (x.preset, x.pano, x.w, x.h, x.codec, x.deep, x.mbps, x.qp);
    if f(a) != f(b) {
        (k.preset, k.pano, k.w, k.h, k.codec, k.deep, k.mbps, k.qp) = f(b)
    }
    macro_rules! m {
        ($($f:ident),*) => { $(if a.$f != b.$f { k.$f = b.$f })* };
    }
    m!(
        fps, raft, colour, stab, smooth, look, amt, adj, faces, plates, denoise, wind, jq, nr, bg,
        bgc, bgr, bgi
    );
    k
}

/// Text of `size` points in `c`, wrapped at `w`.
fn galley(ui: &Ui, s: &str, f: FontId, c: Color32, w: f32) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout(t(s).into(), f, c, w)
}

/// Small, wrapped, quiet: a group's note.
fn note(ui: &mut Ui, s: &str) {
    viewer::text(ui, s, 12.0, QUIET);
}

/// A row: `s`, `sub` under it if any, and the switch at the right; true when switched.
pub(crate) fn row(ui: &mut Ui, s: &str, sub: Option<&str>, on: bool, tip: &str) -> bool {
    let w = ui.available_width();
    let a = galley(ui, s, FontId::proportional(13.0), TEXT, w - 48.0);
    let b = sub.map(|s| galley(ui, s, FontId::proportional(12.0), QUIET, w - 48.0));
    let h = (a.size().y + b.as_ref().map_or(0.0, |b| b.size().y + 1.0)).max(20.0);
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter();
    let (ah, y) = (a.size().y, (r.center().y - h / 2.0).max(r.top()));
    p.galley(pos2(r.left(), y), a, TEXT);
    if let Some(b) = b {
        p.galley(pos2(r.left(), y + ah + 1.0), b, QUIET);
    }
    let sr = Rect::from_center_size(pos2(r.right() - 18.0, r.center().y), vec2(36.0, 20.0));
    let res = ui.scope_builder(egui::UiBuilder::new().max_rect(sr), |ui| {
        viewer::switch(ui, on, true, s)
    });
    res.inner.on_hover_text(t(tip)).clicked()
}

/// A labelled slider row: `s` (`lw` wide), the rail, `shown` at the right; `ok`: usable.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bar(
    ui: &mut Ui,
    id: &str,
    s: &str,
    lw: f32,
    v: &mut f32,
    lo: f32,
    hi: f32,
    ok: bool,
    shown: &str,
) -> Response {
    let (w, s) = (ui.available_width(), t(s));
    let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    let p = ui.painter();
    let c = if ok { SECOND } else { OFF };
    p.text(
        pos2(r.left(), r.center().y),
        Align2::LEFT_CENTER,
        s,
        FontId::proportional(12.0),
        c,
    );
    let vc = if ok { TEXT } else { OFF };
    p.text(
        pos2(r.right(), r.center().y),
        Align2::RIGHT_CENTER,
        shown,
        FontId::monospace(12.0),
        vc,
    );
    let rail = Rect::from_x_y_ranges((r.left() + lw)..=(r.right() - 52.0), r.y_range());
    let r = viewer::slide(ui, rail, ui.make_persistent_id(id), v, lo, hi, ok);
    // named by its label, which is painted
    r.widget_info(|| WidgetInfo::slider(ok, *v as f64, s));
    r
}

/// A bordered button of `s`, 30 tall (Change…, Activity's actions).
pub(crate) fn small(ui: &mut Ui, s: &str, on: bool) -> Response {
    let s = t(s);
    let g = galley(
        ui,
        s,
        medium(12.0),
        if on { TEXT } else { OFF },
        f32::INFINITY,
    );
    let (r, res) = ui.allocate_exact_size(
        vec2(g.size().x + 22.0, 30.0),
        if on { Sense::click() } else { Sense::hover() },
    );
    res.widget_info(|| WidgetInfo::labeled(Role::Button, on, s));
    let hot = on && (res.hovered() || res.has_focus());
    ui.painter().rect(
        r,
        7.0,
        if hot { LINE } else { RAISED },
        (1.0, LINE),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT);
    if on {
        res.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        res
    }
}

/// The rounded rectangle `r` (corner radius `c`) dashed.
pub(crate) fn dashed(p: &egui::Painter, r: Rect, c: f32, s: egui::Stroke) {
    let mut v = vec![];
    for (k, m) in [
        (3.0, pos2(r.right() - c, r.top() + c)),
        (0.0, pos2(r.right() - c, r.bottom() - c)),
        (1.0, pos2(r.left() + c, r.bottom() - c)),
        (2.0, pos2(r.left() + c, r.top() + c)),
    ] {
        for j in 0..=4 {
            let a = (k + j as f32 / 4.0) * std::f32::consts::FRAC_PI_2;
            v.push(m + vec2(a.cos(), a.sin()) * c);
        }
    }
    v.push(v[0]);
    p.extend(egui::Shape::dashed_line(&v, s, 5.0, 4.0));
}

impl Exp {
    /// Opens the sheet on `s`, the Viewer's or the Library's file ([`Exp::source`]).
    pub fn open(&mut self, s: Spec) {
        self.close(false);
        let rate = (!s.photo).then(|| probe(&s.files[0]).ok()).flatten();
        let aac = (!s.photo).then(|| written(&s.files)).flatten();
        self.source(s);
        self.put(Sheet {
            rate: rate.map(|r| r.0),
            aac,
            ..Default::default()
        });
    }

    /// Opens the sheet on timeline `e` with settings `x` (the editor's preset and seam, or an editing preset's) over
    /// the settings; `only`: the presets of one kind.
    pub fn open_tl(&mut self, e: Tl, x: Set, only: Option<bool>) {
        self.close(false);
        let (back, rate, aac) = (Some(self.set), Some(e.tl.out.fps), soundtrack(&e));
        self.set = x;
        self.put(Sheet {
            of: Of::Tl(Box::new(e)),
            back,
            only,
            rate,
            aac,
            ..Default::default()
        });
    }

    /// Opens the sheet on effect `l` over span `r` of `s` with settings `x` (its preset, stabilisation, the source's
    /// frame rate): 360 presets.
    pub fn open_lab(&mut self, s: Spec, x: Set, r: [f64; 2], l: Lab) {
        self.close(false);
        let (back, rate, aac) = (
            Some(self.set),
            probe(&s.files[0]).ok().map(|r| r.0),
            written(&s.files),
        );
        self.set = x;
        self.put(Sheet {
            of: Of::Lab(s, r, l),
            back,
            only: Some(true),
            rate,
            aac,
            ..Default::default()
        });
    }

    /// Opens sheet `sh` on the settings as they are: Custom… open for custom ones.
    fn put(&mut self, sh: Sheet) {
        let x = &self.set;
        let custom = x.preset.is_none() || x.fps.is_some();
        let was = (
            sh.back.unwrap_or(*x),
            self.range,
            self.dest.clone(),
            self.picked.clone(),
        );
        (self.err, self.sheet) = (
            None,
            Some(Sheet {
                kept: self.kept,
                was,
                custom,
                ..sh
            }),
        );
    }

    /// The sheet is open.
    pub fn sheet_open(&self) -> bool {
        self.sheet.is_some()
    }

    /// The sheet is open and not shown in full yet: egui fades a new area in over the style's animation time from its
    /// first frame (test hook: the screenshot waits for it).
    pub fn fading(&self, ctx: &egui::Context) -> bool {
        let (now, fade) = (ctx.input(|i| i.time), ctx.global_style().animation_time);
        (self.sheet.as_ref()).is_some_and(|s| s.at.is_none_or(|t| now - t < fade as f64))
    }

    /// Test hook: `custom` opens Custom…, `end` shows the sheet's end, `bg` its Background row (the colour picker
    /// open); over a file, `cancel:<tokens>` and `export:<tokens>` set [`parse`]'s tokens in it as the user would, then
    /// Cancel or Export, and open it again.
    pub fn hook(&mut self, v: &str) {
        let Some(s) = &mut self.sheet else { return };
        (s.custom, s.end, s.row) = (s.custom || v == "custom", v == "end", v == "bg");
        let Some((k @ ("cancel" | "export"), t)) = v.split_once(':') else {
            return;
        };
        let (Of::Clip, Some(src)) = (&s.of, self.src.clone()) else {
            return eprintln!("x5desk export: xsheet={v}: a file's sheet only");
        };
        let x0 = self.set;
        match parse(x0, t) {
            Ok(x) => self.set = x,
            Err(e) => return eprintln!("x5desk export: xsheet={v}: {e}"),
        }
        self.keep(None, x0);
        let keep = k == "export";
        if keep && let Err(e) = self.push(src.clone(), self.set, self.range, false, None, None) {
            eprintln!("x5desk export: xsheet={v}: {e}")
        }
        self.close(keep);
        self.open(src);
        println!("x5desk export: the sheet: {t} set, then {k}; open again");
    }

    /// Closes the sheet. Export (`keep`) keeps what the user set, a timeline's or an effect's settings giving way to
    /// those before with it; else every setting goes back as it was when the sheet opened, the remembered ones too, and
    /// a folder dialog's answer still to come is dropped.
    fn close(&mut self, keep: bool) {
        let Some(sh) = self.sheet.take() else { return };
        self.idlg = None;
        match (keep, sh.back) {
            (false, _) => {
                let (x, r, d, p) = sh.was;
                (self.set, self.kept, self.range) = (x, sh.kept, r);
                (self.dest, self.picked, self.dlg, self.idlg) = (d, p, None, None);
            }
            (true, Some(b)) => {
                self.set = match self.kept {
                    Some(k) if self.kept != sh.kept => Set {
                        stab: b.stab,
                        smooth: b.smooth,
                        ..k
                    },
                    _ => b,
                }
            }
            _ => {}
        }
    }

    /// The settings changed from `x0` by the user are kept: in a timeline's or an effect's sheet (`back`) only what
    /// changed, over what was kept; else these settings, but for the blur a source brought (the player previewing
    /// it), which stays that clip's: the user's own is set here.
    fn keep(&mut self, back: Option<Set>, x0: Set) {
        let (x, k) = (&self.set, self.kept.unwrap_or_default());
        self.kept = Some(match back {
            Some(b) => merge(self.kept.unwrap_or(b), &x0, x),
            None => {
                let own = |now: bool, was: bool, k: bool| if now != was { now } else { k };
                Set {
                    faces: own(x.faces, x0.faces, k.faces),
                    plates: own(x.plates, x0.plates, k.plates),
                    ..*x
                }
            }
        });
    }

    /// The folder dialog, off the UI thread (the portal's blocks); [`Exp::tick`] takes its answer.
    fn pick(&mut self) {
        if self.dlg.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (ctx, d) = (self.ctx.clone(), self.dest.clone());
        thread::spawn(move || {
            let _ = tx.send(rfd::FileDialog::new().set_directory(d).pick_folder());
            ctx.request_repaint();
        });
        self.dlg = Some(rx);
    }

    /// The background still's file dialog (PNG, JPEG), off the UI thread; the sheet takes its answer.
    fn choose(&mut self) {
        if self.idlg.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let d = (self.set.bgi.and_then(Path::parent)).map(Path::to_path_buf);
        thread::spawn(move || {
            let mut f = rfd::FileDialog::new().add_filter(t("Pictures"), &["png", "jpg", "jpeg"]);
            if let Some(d) = d {
                f = f.set_directory(d)
            }
            let _ = tx.send(f.pick_file());
            ctx.request_repaint();
        });
        self.idlg = Some(rx);
    }

    /// What the sheet's Export queues is named before its number (the settings' own name).
    fn auto_name(&self, of: &Of) -> String {
        match (of, &self.src) {
            (Of::Clip, Some(s)) => named(s, &self.set, false, None),
            (Of::Tl(e), _) => stem_tag(&e.name, &self.set, None, ""),
            (Of::Lab(s, _, l), _) => named(s, &self.set, false, Some(l.key)),
            _ => String::new(),
        }
    }

    /// The sheet over everything, while open: Escape, the close button and Cancel close it and put back what was
    /// changed, Export queues its job and closes it, keeping the changes. A click on the backdrop does nothing.
    pub fn sheet(&mut self, ctx: &egui::Context) {
        let Some(mut sh) = self.sheet.take() else {
            return;
        };
        sh.at.get_or_insert(ctx.input(|i| i.time));
        let scr = ctx.content_rect();
        let w = (scr.width() - 2.0 * EDGE).clamp(320.0, W);
        let body = (scr.height() - 2.0 * EDGE - HEAD - FOOT).max(120.0);
        let frame = egui::Frame::new()
            .fill(SURFACE)
            .stroke((1.0, LINE))
            .corner_radius(14)
            .shadow(egui::Shadow {
                offset: [0, 24],
                blur: 64,
                spread: 0,
                color: Color32::from_black_alpha(128),
            });
        let (mut out, mut keep) = (None, false);
        let m = egui::Modal::new(egui::Id::unique("export sheet"))
            .backdrop_color(Color32::from_rgba_unmultiplied(8, 9, 10, 199))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 0.0;
                if self.head(ui, &sh, w) {
                    out = Some(false)
                }
                // its own height from the first frame: by the room under it, it grew a step a frame as it centred
                let sa = egui::ScrollArea::vertical()
                    .max_height(body)
                    .min_scrolled_height(body)
                    .auto_shrink([false, true]);
                sa.show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(24, 18))
                        .show(ui, |ui| {
                            ui.set_width(w - 48.0);
                            self.body(ui, &mut sh, w - 48.0)
                        })
                });
                if let Some(o) = self.foot(ui, &mut sh, w) {
                    out = Some(o)
                }
            });
        let esc = m.is_top_modal
            && !m.any_popup_open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if esc {
            out = Some(false)
        }
        // Export: the job, the sheet closed; a failure keeps it open with the reason
        if out == Some(true) {
            let ext = match (&sh.of, &self.src) {
                (Of::Clip, Some(s)) if s.photo => ".jpg",
                _ => ".mp4",
            };
            let n = sh.name.trim();
            let name = sh.own.then(|| n.strip_suffix(ext).unwrap_or(n).to_string());
            let r = match std::mem::take(&mut sh.of) {
                Of::Clip => match self.src.clone() {
                    Some(s) => self.push(s, self.set, self.range, false, None, name),
                    None => Err(t("Open a file in the library first.").into()),
                },
                Of::Tl(e) => {
                    let r = self.timeline((*e).clone(), self.set, name);
                    sh.of = Of::Tl(e);
                    r
                }
                Of::Lab(s, r, l) => {
                    // made first: push takes the effect whatever it returns
                    match std::fs::create_dir_all(&self.dest) {
                        Ok(()) => self.push(s, self.set, r, false, Some(l), name),
                        Err(e) => {
                            let m = format!("{}: {e}", self.dest.display());
                            sh.of = Of::Lab(s, r, l);
                            Err(m)
                        }
                    }
                }
            };
            match r {
                Ok(()) => (out, keep) = (Some(false), true),
                Err(e) => (out, self.err) = (None, Some(e)),
            }
        }
        self.sheet = Some(sh);
        if out == Some(false) {
            self.close(keep);
            self.err = None;
        }
    }

    /// The title, the source line and the close button, a divider under them; true when closed.
    fn head(&self, ui: &mut Ui, sh: &Sheet, w: f32) -> bool {
        let stem = |p: &Path| {
            p.file_stem()
                .map_or(String::new(), |n| n.to_string_lossy().into())
        };
        let frames = |d: f64| {
            sh.rate.map_or(String::new(), |r| {
                tr!(" · {n} frames", n = (d / r.t(1)).round())
            })
        };
        let x = &self.set;
        let line = match (&sh.of, &self.src) {
            (Of::Clip, Some(s)) if s.photo => tr!("{name} · photo", name = stem(&s.files[0])),
            (Of::Clip, Some(s)) => {
                let mut l = format!(
                    "{} · {}{}",
                    stem(&s.files[0]),
                    viewer::mmss(s.dur),
                    frames(s.dur)
                );
                // a flat output takes the view
                if !x.pano {
                    let (v, e) = (&s.view, s.eye);
                    let dw = if !e.sphere && e.lens.bends() && e.dewarp {
                        t(", Dewarp")
                    } else {
                        ""
                    };
                    l += &tr!(
                        " · {lens}{dw}, yaw {yaw}° pitch {pitch}° fov {fov}°",
                        lens = t(e.name()),
                        dw,
                        yaw = format_args!("{:.0}", v.yaw),
                        pitch = format_args!("{:.0}", v.pitch),
                        fov = format_args!("{:.0}", v.fov)
                    );
                    if let Some(f) = &s.follow {
                        l += t(if f.auto {
                            ", framed automatically"
                        } else {
                            ", following the tracked subject"
                        })
                    }
                }
                l
            }
            (Of::Tl(e), _) => {
                let (d, n) = (e.tl.dur(), e.tl.clips.len());
                let c = trn!(n, "{n} clip", "{n} clips", n);
                format!("{} · {} · {c}{}", e.name, viewer::mmss(d), frames(d))
            }
            (Of::Lab(s, [a, b], l), _) => {
                format!(
                    "{} · {} · {}{}",
                    t(&l.name),
                    stem(&s.files[0]),
                    viewer::mmss(b - a),
                    frames(b - a)
                )
            }
            _ => String::new(),
        };
        let mut shut = false;
        let r = egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 24,
                right: 16,
                top: 18,
                bottom: 14,
            })
            .show(ui, |ui| {
                ui.set_width(w - 40.0);
                ui.horizontal_top(|ui| {
                    let tw = ui.available_width() - 44.0;
                    ui.allocate_ui_with_layout(vec2(tw, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(tw);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            egui::RichText::new(t("Export"))
                                .font(semibold(18.0))
                                .color(TEXT),
                        );
                        viewer::text(ui, &line, 12.0, SECOND);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        shut = viewer::ghost(ui, "M6 6l12 12 M18 6L6 18", "Close", false).clicked();
                    });
                });
            })
            .response
            .rect;
        ui.painter().hline(r.x_range(), r.bottom(), (1.0, DIVIDER));
        shut
    }

    /// The groups; what the user sets is kept until Cancel.
    fn body(&mut self, ui: &mut Ui, sh: &mut Sheet, bw: f32) {
        ui.spacing_mut().item_spacing.y = 18.0;
        let x0 = self.set;
        // a still picked: the background shows it (kept below as the user's)
        if let Some(r) = &self.idlg
            && let Ok(p) = r.try_recv()
        {
            self.idlg = None;
            if let Some(p) = p {
                (self.set.bg, self.set.bgi) = (Bg::Image, Some(still(&p)));
            }
        }
        let photo = matches!(sh.of, Of::Clip) && self.src.as_ref().is_some_and(|s| s.photo);
        let cw = (bw - 28.0) / 2.0;
        // a photo: its output and look, then the blur
        if photo {
            cols(ui, cw, |ui, i| match i {
                0 => self.output(ui),
                _ => self.look(ui, sh),
            });
            cols(ui, cw, |ui, i| {
                if i == 0 {
                    self.processing(ui, sh, true)
                }
            });
        } else {
            self.presets(ui, sh, bw);
            if sh.custom {
                self.customs(ui, sh);
            }
            cols(ui, cw, |ui, i| match i {
                0 => self.range(ui, sh),
                _ => self.look(ui, sh),
            });
            cols(ui, cw, |ui, i| match i {
                0 => self.processing(ui, sh, false),
                _ => self.audio(ui, sh),
            });
            if matches!(sh.of, Of::Clip) {
                self.stills(ui, sh, cw);
            }
        }
        self.save(ui, sh, bw);
        if sh.end {
            ui.scroll_to_cursor(Some(Align::Max))
        }
        // an output setting changed by hand: no preset any more
        let x = &mut self.set;
        let f = |x: &Set| (x.pano, x.w, x.h, x.codec, x.deep, x.mbps, x.qp);
        if x.preset.is_some() && f(x) != f(&x0) && x.preset == x0.preset {
            x.preset = None;
        }
        if *x != x0 {
            self.keep(sh.back, x0)
        }
    }

    /// The presets as cards, four to a row, the default marked; Custom… last.
    fn presets(&mut self, ui: &mut Ui, sh: &mut Sheet, bw: f32) {
        group(ui, "Preset", 10.0, |ui| {
            let n = if bw >= 560.0 { 4 } else { 2 };
            let cw = (bw - 8.0 * (n - 1) as f32) / n as f32;
            let tw = cw - 28.0;
            // each card's lines (an effect's kind alone, Custom… last), a row as tall as its tallest card
            let cards: Vec<_> = (0..PRESETS.len())
                .filter(|&i| sh.only.is_none_or(|o| PRESETS[i].2 == o))
                .map(Some)
                .chain([None])
                .map(|i| {
                    let (t, s) = i.map_or(
                        (t("Custom…").into(), t("Size, codec, rate").into()),
                        card_text,
                    );
                    let t = galley(ui, &t, semibold(13.0), TEXT, tw);
                    let s = galley(ui, &s, FontId::proportional(12.0), SECOND, tw);
                    let d = (i == Some(self.dflt))
                        .then(|| galley(ui, "Default", medium(12.0), AMBER, tw));
                    let h = 24.0
                        + t.size().y
                        + 4.0
                        + s.size().y
                        + d.as_ref().map_or(0.0, |d| 4.0 + d.size().y);
                    (i, t, s, d, h)
                })
                .collect();
            let rows: Vec<f32> = cards
                .chunks(n)
                .map(|c| c.iter().map(|c| c.4).fold(0.0, f32::max))
                .collect();
            let th = rows.iter().sum::<f32>() + 8.0 * (rows.len() - 1) as f32;
            let (r, _) = ui.allocate_exact_size(vec2(bw, th), Sense::hover());
            let mut y = r.top();
            for (k, row) in cards.chunks(n).enumerate() {
                for (j, (i, t, s, d, _)) in row.iter().enumerate() {
                    let c = Rect::from_min_size(
                        pos2(r.left() + j as f32 * (cw + 8.0), y),
                        vec2(cw, rows[k]),
                    );
                    let on = match i {
                        Some(i) => self.set.preset == Some(*i),
                        None => self.set.preset.is_none(),
                    };
                    let res = ui.interact(c, ui.make_persistent_id(("preset", *i)), Sense::click());
                    let name = t.text().to_string();
                    res.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, &name));
                    let hot = res.hovered() || res.has_focus();
                    let p = ui.painter();
                    let line = match (on, hot) {
                        (true, _) => AMBER,
                        (_, true) => QUIET,
                        _ => LINE,
                    };
                    let fill = match (on, i) {
                        (true, _) => AMBER.gamma_multiply(0.10),
                        (_, Some(_)) => RAISED,
                        _ => Color32::TRANSPARENT,
                    };
                    match i {
                        Some(_) => _ = p.rect(c, 10.0, fill, (2.0, line), egui::StrokeKind::Inside),
                        None => {
                            p.rect_filled(c, 10.0, fill);
                            dashed(p, c.shrink(1.0), 9.0, egui::Stroke::new(2.0, line));
                        }
                    }
                    let mut q = c.min + vec2(14.0, 12.0);
                    for g in [Some(t), Some(s), d.as_ref()].into_iter().flatten() {
                        p.galley(q, g.clone(), TEXT);
                        q.y += g.size().y + 4.0;
                    }
                    let res = res.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if res.clicked() {
                        match i {
                            Some(i) => self.set.apply(*i),
                            None => sh.custom = !sh.custom,
                        }
                    }
                }
                y += rows[k] + 8.0;
            }
        });
    }

    /// Custom…: output and size, codec and 10-bit, bitrate or constant quality, frame rate (a clip's: a timeline and
    /// an effect bring their own).
    fn customs(&mut self, ui: &mut Ui, sh: &Sheet) {
        let fps = matches!(sh.of, Of::Clip);
        let x = &mut self.set;
        egui::Frame::new()
            .stroke((1.0, LINE))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::Grid::new("export custom")
                    .num_columns(2)
                    .spacing([16.0, 8.0])
                    .show(ui, |ui| {
                        if sh.only.is_none() {
                            lab(ui, "Output");
                            pano(ui, x, false);
                            ui.end_row();
                        }
                        lab(ui, "Size");
                        size(ui, x, false);
                        ui.end_row();
                        lab(ui, "Codec");
                        ui.horizontal(|ui| {
                            let c = [Codec::H265, Codec::H264];
                            if let Some(i) = seg(
                                ui,
                                "xcodec",
                                &["H.265", "H.264"],
                                c.iter().position(|&k| k == x.codec),
                                160.0,
                            ) {
                                x.codec = c[i]
                            }
                            let h265 = x.codec == Codec::H265;
                            x.deep &= h265;
                            ui.add_space(8.0);
                            if viewer::switch(ui, x.deep, h265, "10-bit")
                                .on_hover_text(t("H.265 Main 10 (H.264 is 8-bit)"))
                                .clicked()
                            {
                                x.deep = !x.deep
                            }
                            ui.label(egui::RichText::new(t("10-bit")).color(if h265 {
                                TEXT
                            } else {
                                OFF
                            }));
                        });
                        ui.end_row();
                        lab(ui, "Rate");
                        ui.horizontal(|ui| {
                            let q = x.qp.is_some() as usize;
                            match seg(
                                ui,
                                "xrate",
                                &["Bitrate", "Constant quality"],
                                Some(q),
                                240.0,
                            ) {
                                Some(0) => x.qp = None,
                                Some(_) => _ = x.qp.get_or_insert(24),
                                None => {}
                            }
                            ui.add_space(8.0);
                            match &mut x.qp {
                                None => {
                                    _ = ui.add(
                                        egui::DragValue::new(&mut x.mbps)
                                            .range(1.0..=400.0)
                                            .suffix(t(" Mbit/s")),
                                    )
                                }
                                Some(v) => {
                                    _ = ui
                                        .add(
                                            egui::DragValue::new(v).range(10..=45).prefix(t("QP ")),
                                        )
                                        .on_hover_text(t("Lower is better and bigger"))
                                }
                            }
                        });
                        ui.end_row();
                        if fps {
                            lab(ui, "Frame rate");
                            egui::ComboBox::from_id_salt("fps")
                                .selected_text(t(FPS
                                    .iter()
                                    .find(|f| f.0 == x.fps)
                                    .map_or("", |f| f.1)))
                                .show_ui(ui, |ui| {
                                    for (f, n) in FPS {
                                        ui.selectable_value(&mut x.fps, f, t(n));
                                    }
                                });
                            ui.end_row();
                        }
                    });
            });
    }

    /// A photo's output: 360 or the view, its size, the JPEG's quality.
    fn output(&mut self, ui: &mut Ui) {
        let x = &mut self.set;
        group(ui, "Output", 10.0, |ui| {
            ui.horizontal(|ui| {
                pano(ui, x, true);
                ui.add_space(8.0);
                size(ui, x, true);
            });
            let mut q = x.jq as f32;
            if bar(
                ui,
                "xjq",
                "JPEG quality",
                96.0,
                &mut q,
                50.0,
                100.0,
                true,
                &x.jq.to_string(),
            )
            .changed()
            {
                x.jq = q.round() as u8
            }
        });
    }

    /// The range: the whole clip or in to out; a timeline's and an effect's own.
    fn range(&mut self, ui: &mut Ui, sh: &mut Sheet) {
        group(ui, "Range", 8.0, |ui| {
            let fixed = match &sh.of {
                Of::Clip => None,
                Of::Tl(e) => Some(("The whole timeline", [0.0, e.tl.dur()])),
                Of::Lab(_, r, _) => Some(("The effect's range", *r)),
            };
            let [a, b] = match fixed {
                Some((s, r)) => {
                    ui.label(egui::RichText::new(t(s)).color(SECOND));
                    r
                }
                None => {
                    let dur = self.src.as_ref().map_or(0.0, |s| s.dur);
                    let whole = !sh.part && self.range == [0.0, dur];
                    let w = ui.available_width();
                    if let Some(i) = seg(
                        ui,
                        "xrange",
                        &["Whole clip", "In to out"],
                        Some(!whole as usize),
                        w,
                    ) {
                        sh.part = i == 1;
                        if i == 0 {
                            self.range = [0.0, dur];
                        }
                    }
                    if !whole || sh.part {
                        let [a, b] = &mut self.range;
                        ui.horizontal(|ui| {
                            let dv = |v| {
                                egui::DragValue::new(v)
                                    .range(0.0..=dur)
                                    .speed(0.05)
                                    .max_decimals(2)
                                    .suffix(t(" s"))
                            };
                            ui.add(dv(a)).on_hover_text(t("In"));
                            ui.label(t("to"));
                            ui.add(dv(b)).on_hover_text(t("Out"));
                        });
                        *a = a.min(*b);
                    }
                    self.range
                }
            };
            ui.label(
                egui::RichText::new(tr!("{a} to {b}", a = viewer::mmss(a), b = viewer::mmss(b)))
                    .font(FontId::monospace(12.0))
                    .color(QUIET),
            );
        });
    }

    /// The look and its intensity, the colour adjustments; a timeline's clips bring their own.
    fn look(&mut self, ui: &mut Ui, sh: &Sheet) {
        let x = &mut self.set;
        group(ui, "Look", 8.0, |ui| {
            if matches!(sh.of, Of::Tl(_)) {
                note(
                    ui,
                    "Each clip's own look and adjustments, as set in the editor.",
                );
                return;
            }
            egui::ComboBox::from_id_salt("look")
                .selected_text(t(x.look.map_or("None", |l| l.name())))
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut x.look, None, t("None"));
                    for l in fx::Look::ALL {
                        ui.selectable_value(&mut x.look, Some(l), t(l.name()));
                    }
                });
            match x.look {
                None => {
                    let all: Vec<&str> = fx::Look::ALL.iter().map(|l| t(l.name())).collect();
                    note(ui, &all.join(", "));
                }
                Some(_) => {
                    let s = format!("{:.2}", x.amt);
                    bar(
                        ui,
                        "xamt",
                        "Intensity",
                        72.0,
                        &mut x.amt,
                        0.0,
                        1.0,
                        true,
                        &s,
                    );
                }
            }
            egui::CollapsingHeader::new(
                egui::RichText::new(t("Color adjustments"))
                    .size(12.0)
                    .color(SECOND),
            )
            .id_salt("xadj")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let a = &mut x.adj;
                for (v, n, r) in [
                    (&mut a.exposure, "Exposure (EV)", 3.0),
                    (&mut a.temperature, "Temperature", 1.0),
                    (&mut a.tint, "Tint", 1.0),
                    (&mut a.contrast, "Contrast", 1.0),
                    (&mut a.highlights, "Highlights", 1.0),
                    (&mut a.shadows, "Shadows", 1.0),
                    (&mut a.brightness, "Brightness", 1.0),
                    (&mut a.saturation, "Saturation", 1.0),
                    (&mut a.vibrance, "Vibrance", 1.0),
                    (&mut a.clarity, "Clarity", 1.0),
                    (&mut a.brilliance, "Brilliance", 1.0),
                    (&mut a.sharpen, "Sharpen", 0.0),
                    (&mut a.purple, "Purple fringe", 0.0),
                    (&mut a.auto, "Auto color", 0.0),
                    (&mut a.water, "Underwater", 0.0),
                ] {
                    // 0: a strength, 0 to 1
                    let (lo, hi) = if r > 0.0 { (-r, r) } else { (0.0, 1.0) };
                    let s = format!("{:+.2}", *v);
                    bar(ui, n, n, 104.0, v, lo, hi, true, &s);
                }
                if small(ui, "Reset", true).clicked() {
                    *a = fx::Params::default();
                }
            });
        });
    }

    /// The seam, colour matching and stabilisation (a clip's: a timeline and an effect bring their own), the face and
    /// plate blur.
    fn processing(&mut self, ui: &mut Ui, sh: &Sheet, photo: bool) {
        let x = &mut self.set;
        let mut choose = false;
        group(ui, "Processing", 10.0, |ui| {
            if !photo {
                if row(
                    ui,
                    "Optical-flow seams",
                    None,
                    x.raft,
                    "Optical flow at the seam on every frame (slower); off: the template seam",
                ) {
                    x.raft = !x.raft
                }
                if row(
                    ui,
                    "Color matching",
                    None,
                    x.colour,
                    "Match the two lenses' color at the seam",
                ) {
                    x.colour = !x.colour
                }
            }
            if !photo && matches!(sh.of, Of::Clip) {
                ui.horizontal(|ui| {
                    ui.label(t("Stabilization"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("xstab")
                            .selected_text(t(gyro::MODES
                                .iter()
                                .find(|m| m.0 == x.stab)
                                .map_or("", |m| m.1)))
                            .show_ui(ui, |ui| {
                                for (m, n) in gyro::MODES {
                                    ui.selectable_value(&mut x.stab, m, t(n));
                                }
                            });
                    });
                });
                if x.stab.is_some() {
                    let (mut v, s) = (
                        x.smooth as f32,
                        tr!("{n} s", n = format_args!("{:.2}", x.smooth)),
                    );
                    let hi = gyro::SMOOTH_MAX as f32;
                    if bar(ui, "xsmooth", "Smoothing", 72.0, &mut v, 0.0, hi, true, &s).changed() {
                        x.smooth = ((v as f64) / 0.05).round() * 0.05
                    }
                }
            }
            if row(
                ui,
                "Blur faces",
                None,
                x.faces,
                "Find faces first (YuNet), then blur them in every frame",
            ) {
                x.faces = !x.faces
            }
            if row(
                ui,
                "Blur license plates",
                None,
                x.plates,
                "Find license plates first (a plate detector on the vehicles YOLOX finds), then blur them in \
                 every frame",
            ) {
                x.plates = !x.plates
            }
            note(
                ui,
                "Plates are found on vehicles. A face that stays close all shot long, the camera holder's, \
                 stays sharp.",
            );
            if let (Of::Clip, Some(s)) = (&sh.of, &self.src)
                && let Some(ok) = offer(x, s)
            {
                choose = background(ui, x, ok, self.idlg.is_some(), sh.row);
            }
        });
        if choose {
            self.choose()
        }
    }

    /// The wind filter and voice denoise with their strengths (a timeline brings the editor's).
    fn audio(&mut self, ui: &mut Ui, sh: &Sheet) {
        let x = &mut self.set;
        group(ui, "Audio", 10.0, |ui| {
            if matches!(sh.of, Of::Tl(_)) {
                note(
                    ui,
                    "The editor's wind filter and voice denoise, as set in its Audio tab.",
                );
                return;
            }
            for (v, n, sub, tip, id) in [
                (
                    &mut x.wind,
                    "Wind filter",
                    "Wind rumble down, everything else kept",
                    "A low cut under 80 Hz, and the bands under 600 Hz taken back down while a gust blows; runs \
                     before Voice denoise; off: the source's audio copied (360° audio: mixed to stereo)",
                    "xwind",
                ),
                (
                    &mut x.denoise,
                    "Voice denoise",
                    "Keeps speech, turns everything else down",
                    "RNNoise on the clip's audio: wind, hiss, hum, rumble and engines down, speech kept (at full \
                     strength a ride without speech goes nearly silent); off: the source's audio copied (360° \
                     audio: mixed to stereo)",
                    "xdenoise",
                ),
            ] {
                let (on, mut s) = (v.is_some(), v.unwrap_or(1.0));
                let flip = row(ui, n, Some(sub), on, tip);
                let t = format!("{s:.2}");
                bar(ui, id, "Strength", 64.0, &mut s, 0.0, 1.0, on, &t);
                *v = (on != flip).then_some(s);
            }
            note(
                ui,
                "The wind filter runs first. Both off: the camera's audio as it is; 360° audio mixed to stereo.",
            );
        });
    }

    /// Stills of the frame shown: a grab of it as 360 or the view, with the grabs' JPEG quality and noise reduction
    /// (the Viewer's Grab still takes them too).
    fn stills(&mut self, ui: &mut Ui, sh: &mut Sheet, cw: f32) {
        let at = self.src.as_ref().map_or(0.0, |s| s.t);
        let mut grab = None;
        cols(ui, cw, |ui, i| match i {
            0 => group(ui, "Still of this frame", 8.0, |ui| {
                let m = viewer::mmss(at);
                note(
                    ui,
                    &tr!(
                        "The frame at {m} as a JPEG, now; the Viewer's Grab still takes these settings.",
                        m
                    ),
                );
                ui.horizontal(|ui| {
                    if small(ui, "Grab 360", true)
                        .on_hover_text(t("The 360 frame"))
                        .clicked()
                    {
                        grab = Some(true)
                    }
                    if small(ui, "Grab view", true)
                        .on_hover_text(t("The view, as a flat export frames it"))
                        .clicked()
                    {
                        grab = Some(false)
                    }
                });
            }),
            _ => {
                ui.add_space(24.0);
                ui.spacing_mut().item_spacing.y = 12.0;
                let x = &mut self.set;
                let mut q = x.jq as f32;
                if bar(
                    ui,
                    "xjq",
                    "JPEG quality",
                    112.0,
                    &mut q,
                    50.0,
                    100.0,
                    true,
                    &x.jq.to_string(),
                )
                .changed()
                {
                    x.jq = q.round() as u8
                }
                let s = format!("{:.2}", x.nr);
                bar(ui, "xnr", "Noise reduction", 112.0, &mut x.nr, 0.0, 1.0, true, &s).on_hover_text(
                    t("Non-local means on grabbed frames, as strong as the frame is noisy: night footage gets cleaner, \
                     daylight stays as it is; 0: off. Videos are not touched"),
                );
            }
        });
        if let Some(p) = grab {
            match self.grab(p) {
                Ok(_) => {
                    let m = viewer::mmss(at);
                    sh.grabbed = Some(match p {
                        true => tr!("A 360 still of {m} queued", m),
                        false => tr!("A view still of {m} queued", m),
                    });
                    self.err = None;
                }
                Err(e) => self.err = Some(e),
            }
        }
    }

    /// Save as: the name (the settings' own until the user writes one), the folder and Change….
    fn save(&mut self, ui: &mut Ui, sh: &mut Sheet, bw: f32) {
        if !sh.own {
            sh.name = self.auto_name(&sh.of);
        }
        let mut change = false;
        group(ui, "Save as", 8.0, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(egui::RichText::new(t("Name")).size(12.0).color(SECOND));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let nw = (bw * 0.56).max(200.0);
                let te = egui::TextEdit::singleline(&mut sh.name)
                    .font(FontId::monospace(12.0))
                    .desired_width(nw)
                    .margin(egui::Margin::symmetric(10, 9));
                if ui.add(te).changed() {
                    sh.own = true
                }
                let b = ui
                    .painter()
                    .layout_no_wrap(t("Change…").into(), medium(12.0), TEXT)
                    .size()
                    .x
                    + 22.0;
                let fw = ui.available_width() - b - 12.0;
                let (mut d, f) = (tilde(&self.dest), FontId::monospace(12.0));
                let mut g = galley(ui, &d, f.clone(), SECOND, f32::INFINITY);
                // the path's end shows
                while g.size().x > fw && d.chars().count() > 2 {
                    d = format!("…{}", d.chars().skip(2).collect::<String>());
                    g = galley(ui, &d, f.clone(), SECOND, f32::INFINITY);
                }
                let (r, res) = ui.allocate_exact_size(vec2(fw, 30.0), Sense::hover());
                ui.painter()
                    .galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, SECOND);
                res.on_hover_text(self.dest.display().to_string());
                change = small(ui, "Change…", true)
                    .on_hover_text(t("Pick the folder exports go to"))
                    .clicked();
            });
            note(ui, "A name in use gets a number; nothing is replaced.");
        });
        if change {
            self.pick()
        }
    }

    /// The estimate, Cancel and Export, on a footer; Some(true): Export, Some(false): Cancel.
    fn foot(&mut self, ui: &mut Ui, sh: &mut Sheet, w: f32) -> Option<bool> {
        let x = self.set;
        let (photo, len, key) = match (&sh.of, &self.src) {
            (Of::Clip, Some(s)) if s.photo => (true, 0.0, None),
            (Of::Clip, Some(s)) => {
                let bg = back(&x, s).is_some();
                (
                    false,
                    self.range[1] - self.range[0],
                    Some(key(&x, false, bg)),
                )
            }
            (Of::Clip, _) => (false, self.range[1] - self.range[0], None),
            (Of::Tl(e), _) => (false, e.tl.dur(), Some(key(&x, true, false))),
            (Of::Lab(_, [a, b], _), _) => (false, b - a, None),
        };
        if sh.free.as_ref().is_none_or(|f| f.0 != self.dest) {
            sh.free = Some((self.dest.clone(), free_at(&self.dest)));
        }
        let free = sh.free.as_ref().and_then(|f| f.1);
        let abr = sh.abr(&x);
        let size = (!photo)
            .then(|| bytes(&x, len, abr.unwrap_or(0.0)))
            .flatten();
        // frames over the last like export's speed (its whole wall time: passes, decode, encode)
        let fps = key
            .and_then(|k| self.speed.iter().find(|s| s.0 == k))
            .map(|s| s.1);
        let time = match (fps, sh.rate, &sh.of) {
            (Some(f), _, Of::Tl(e)) => Some(takes(e.tl.len() as f64, f)),
            (Some(f), Some(r), _) => Some(takes((len / x.rate(r).t(1)).round(), f)),
            _ => None,
        };
        let [ow, oh] = x.size();
        let mut l1 = match (photo, size) {
            (true, _) => tr!("One JPEG, {ow} × {oh}", ow, oh),
            (_, Some(b)) => size_text(b, (abr.unwrap_or(0.0) * len / 8.0).round() as u64),
            _ => t("Constant quality: the size depends on the picture").into(),
        };
        if let Some(time) = &time {
            l1 += &tr!(" · {time} on this GPU", time);
        }
        if let (Of::Clip, Some(s)) = (&sh.of, &self.src) {
            l1 += backed(back(&x, s));
        }
        let full = size.zip(free).is_some_and(|(b, f)| b > f);
        if full {
            l1 += t(" · more than the disk has free");
        }
        // why Export can't (a timeline's sizes are checked as it queues), else why it did not
        let why = match (&sh.of, &self.src) {
            (Of::Clip, Some(s)) => x.check(s, false, self.range),
            (Of::Lab(s, r, _), _) => x.check(s, false, *r),
            (Of::Tl(e), _) => (e.tl.clips.is_empty()).then(|| t("The timeline is empty.").into()),
            _ => None,
        }
        .or_else(|| bad_name(&sh.name).map(Into::into));
        let (ok, why) = (why.is_none(), why.or(self.err.clone()));
        let l2 = match (&why, &sh.grabbed) {
            (Some(e), _) => e.clone(),
            (_, Some(g)) => tr!("{g} · runs in Activity, you can keep working", g),
            _ => match free {
                Some(f) => tr!(
                    "{size} free on this disk · runs in Activity, you can keep working",
                    size = about(f)
                ),
                None => t("Runs in Activity, you can keep working").into(),
            },
        };
        let au = abr.map_or(t("no audio").into(), |a| {
            tr!(
                "its audio at {n} kbit/s",
                n = format_args!("{:.0}", a / 1e3)
            )
        });
        let tip = [
            size.map(|_| {
                tr!(
                    "Video at {n} Mbit/s and {au}",
                    n = format_args!("{:.0}", x.mbps),
                    au
                )
            }),
            fps.map(|f| {
                tr!(
                    "From the last export like this one (same output, seam and blur), {n} frames/s",
                    n = format_args!("{f:.1}")
                )
            }),
        ];
        let tip = tip.into_iter().flatten().collect::<Vec<_>>().join("\n");
        let mut out = None;
        let r = egui::Frame::new()
            .fill(PANEL)
            .corner_radius(egui::CornerRadius {
                sw: 14,
                se: 14,
                ..Default::default()
            })
            .inner_margin(egui::Margin::symmetric(24, 14))
            .show(ui, |ui| {
                ui.set_width(w - 48.0);
                ui.horizontal(|ui| {
                    let bw = 230.0;
                    let tw = ui.available_width() - bw;
                    ui.allocate_ui_with_layout(
                        vec2(tw, 38.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(tw);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let c = if full { DANGER } else { TEXT };
                            let r = ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&l1).font(medium(13.0)).color(c),
                                )
                                .truncate(),
                            );
                            if !tip.is_empty() {
                                r.on_hover_text(&tip);
                            }
                            let c = if why.is_some() { DANGER } else { QUIET };
                            ui.add(
                                egui::Label::new(egui::RichText::new(&l2).size(12.0).color(c))
                                    .truncate(),
                            )
                            .on_hover_text(&l2);
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if btn(ui, Some(viewer::EXPORT), "Export", true, false, None, ok).clicked()
                        {
                            out = Some(true)
                        }
                        if btn(ui, None, "Cancel", false, false, None, true).clicked() {
                            out = Some(false)
                        }
                    });
                });
            })
            .response
            .rect;
        ui.painter().hline(r.x_range(), r.top(), (1.0, DIVIDER));
        out
    }
}

/// The Background row of a clip that follows a subject (`ok`: why not, when it can't be set): Off, Color, Image, Blur,
/// and the colour, the still or the radius; true when Choose… was clicked (`open`: its dialog is open). `hook`: the
/// test hook's, scrolled to, the colour picker open.
fn background(ui: &mut Ui, x: &mut Set, ok: Result<(), &str>, open: bool, hook: bool) -> bool {
    let c = if ok.is_ok() { TEXT } else { OFF };
    ui.label(egui::RichText::new(t("Background behind the subject")).color(c));
    if let Err(why) = ok {
        note(ui, why);
        if hook {
            ui.scroll_to_cursor_animation(Some(Align::Center), egui::style::ScrollAnimation::none())
        }
        return false;
    }
    let b = [Bg::Off, Bg::Color, Bg::Image, Bg::Blur];
    let w = ui.available_width();
    let cur = b.iter().position(|&v| v == x.bg);
    if let Some(i) = seg(ui, "xbg", &["Off", "Color", "Image", "Blur"], cur, w) {
        x.bg = b[i]
    }
    let mut choose = false;
    match x.bg {
        Bg::Off => {}
        Bg::Color => {
            _ = ui.horizontal(|ui| {
                if hook {
                    // the button's own popup id (`color_edit_button_hsva`)
                    egui::Popup::open_id(ui.ctx(), ui.auto_id_with("popup"));
                }
                egui::color_picker::color_edit_button_srgb(ui, &mut x.bgc)
                    .on_hover_text(t("The background's color"));
                let [r, g, b] = x.bgc;
                ui.label(
                    egui::RichText::new(format!("#{r:02X}{g:02X}{b:02X}"))
                        .font(FontId::monospace(12.0))
                        .color(SECOND),
                );
            })
        }
        Bg::Image => {
            _ = ui.horizontal(|ui| {
                choose = small(ui, "Choose…", !open)
                    .on_hover_text(t("A PNG or JPEG, scaled to cover the frame"))
                    .clicked();
                let (n, c) = match x.bgi {
                    Some(p) => (
                        p.file_name()
                            .map_or(String::new(), |n| n.to_string_lossy().into()),
                        if p.is_file() { SECOND } else { DANGER },
                    ),
                    None => (t("No still chosen").into(), QUIET),
                };
                let r =
                    ui.add(egui::Label::new(egui::RichText::new(n).size(12.0).color(c)).truncate());
                if let Some(p) = x.bgi {
                    r.on_hover_text(p.display().to_string());
                }
            })
        }
        Bg::Blur => {
            let s = tr!("{r} %", r = format_args!("{:.2}", x.bgr));
            bar(
                ui, "xbgr", "Radius", 64.0, &mut x.bgr, BGR[0], BGR[1], true, &s,
            )
            .on_hover_text(t(
                "The blur's spread, as a share of the frame's height: the same look at every size",
            ));
        }
    }
    note(
        ui,
        "Keeps the person the view follows; everything else, other people too, becomes the background.",
    );
    // at once: the screenshot may come in the frame after the sheet opened
    if hook {
        ui.scroll_to_cursor_animation(Some(Align::Center), egui::style::ScrollAnimation::none())
    }
    choose
}

/// Two columns `cw` wide, 28 apart, tops aligned: `add` with 0, then 1.
fn cols(ui: &mut Ui, cw: f32, mut add: impl FnMut(&mut Ui, usize)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 28.0;
        for i in 0..2 {
            ui.allocate_ui_with_layout(vec2(cw, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(cw);
                ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
                add(ui, i)
            });
        }
    });
}

/// A group: its small caps title and `add`'s rows `gap` apart.
fn group(ui: &mut Ui, title: &str, gap: f32, add: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = gap;
        caps(ui, title);
        add(ui)
    });
}

/// A row's label in the Custom… grid.
fn lab(ui: &mut Ui, s: &str) {
    ui.label(egui::RichText::new(t(s)).color(SECOND));
}

/// The design's segmented choice `w` wide; the one clicked.
fn seg(ui: &mut Ui, id: &str, items: &[&str], cur: Option<usize>, w: f32) -> Option<usize> {
    ui.allocate_ui(vec2(w, 36.0), |ui| {
        ui.set_width(w);
        viewer::seg(ui, id, items, cur, items.len(), 13.0, &[])
    })
    .inner
}

/// 360 or the view, as the screen's output buttons set them (the agents' `set_of` too).
fn pano(ui: &mut Ui, x: &mut Set, photo: bool) {
    let w = if photo { 200.0 } else { 220.0 };
    match seg(ui, "xout", &["360", "Flat view"], Some(!x.pano as usize), w) {
        Some(0) if !x.pano => (x.pano, x.w) = (true, 5760),
        Some(1) if x.pano => (x.pano, x.w, x.h) = (false, 1920, 1080),
        _ => {}
    }
}

/// The output's size: 360 widths (a photo's up to the camera's 11904) or flat sizes.
fn size(ui: &mut Ui, x: &mut Set, photo: bool) {
    let [w, h] = x.size();
    egui::ComboBox::from_id_salt("size")
        .selected_text(format!("{w} × {h}"))
        .show_ui(ui, |ui| match x.pano {
            true => {
                for w in PANO.into_iter().filter(|&w| photo || w < 11904) {
                    ui.selectable_value(&mut x.w, w, format!("{w} × {}", w / 2));
                }
            }
            false => {
                for [w, h] in FLAT {
                    if ui
                        .selectable_label([x.w, x.h] == [w, h], format!("{w} × {h}"))
                        .clicked()
                    {
                        (x.w, x.h) = (w, h);
                    }
                }
            }
        });
}

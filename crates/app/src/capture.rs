//! The Camera place's capture side (milestone 3): the camera's live preview ([`Feed`]) or its Webcam Mode ([`Webcam`])
//! in the 360 viewer, with the Viewer's lens presets, Dewarp, the level and the pace over it; the panel's shooting
//! face: the camera's modes as cards, the shutter (photo, recording, timelapse, the self-timer the app counts down
//! itself; the Space bar), highlight marks, and the settings generated from the camera's `/CONF` (`conf`) for its
//! current mode with the values it reports. The capture worker (`cam::capture`) runs the requests on the camera
//! worker's session (`camera::Tap`). On an X5 (fw v1.13.21, `tests::real_writes` / `real_ilog`) these ran, each read
//! back: switches to the modes in [`conf::SWITCHED`], the settings in [`conf::CHECKED`], the photo and the normal video
//! shutter, highlight marks. The screen marks the rest "untested". The header, the not-connected state and the
//! camera's details are the Camera screen's (`camera.rs`), which draws these pieces. While an agent takes a photo
//! through this window's agents' host, the window says so here ([`Capture::agent`], under the shutter).

use crate::{
    camera::{self, Taps},
    conf::{self, CHECKED, SWITCHED, Shot, Slot, show},
    feed::Feed,
    l10n::{t, tx},
    player::{Eye, Lens},
    theme::*,
    viewer,
    webcam::{self, Webcam},
};
pub use cam::capture::{Cmd, St, Worker, running};
use eframe::{
    egui::{
        self, Align2, Color32, FontId, Rect, Response, Role, Sense, Ui, WidgetInfo, pos2, vec2,
    },
    egui_wgpu::RenderState,
};
use link::{Note, pb};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicU64, mpsc},
    time::{Duration, Instant},
};
use stitch::Ctx;
use video::Gpu;

/// The "untested" mark's tooltip.
const UNV: &str = "Untested: not run on an X5 yet; its request is unit-tested";
/// Highlight's flag (the design's icon).
const FLAG: &str = "M6 21V4 M6 4h11l-2.5 4L17 12H6";
/// The settings in the panel's rows, as the design has them: resolution, exposure, ISO, shutter, EV, white balance,
/// the HDR switches, I-Log and AdaptiveTone, and what makes a mode what it is (TimeShift's speed, the burst, the
/// brackets, a single lens's field of view). The mode's others go under More settings, the self-timer with the shutter.
const MAIN: [Slot; 15] = [
    Slot::Res,
    Slot::PhotoRes,
    Slot::Prog,
    Slot::Iso,
    Slot::Shutter,
    Slot::Ev,
    Slot::Wb,
    Slot::Hdr,
    Slot::ILog,
    Slot::P3,
    Slot::PhotoHdr,
    Slot::Accel,
    Slot::Burst,
    Slot::Aeb,
    Slot::Fov,
];

/// The design's four mode cards, first when the camera has them.
const FIRST: [&str; 4] = [
    "VIDEO_NORMAL",
    "VIDEO_PURE",
    "PHOTO_SINGLE",
    "VIDEO_TIMELAPSE",
];
/// A mode card's height, and the gap between cards.
const CARD: [f32; 2] = [32.0, 6.0];
/// The MODE section around its cards: margins, its heading, More modes.
const MODES: f32 = 106.0;

/// What the test hook asks of this screen (`X5DESK_TEST`).
#[derive(Clone, Debug, Default)]
pub struct Hook {
    /// start the preview at once, the Webcam Mode (capture file) instead
    pub on: bool,
    pub webcam: Option<webcam::Input>,
    /// print the statistics after this many seconds of pictures, then end the run
    pub stats: Option<f64>,
    /// the lens preset (`view=`, `lens=`, `dewarp=`)
    pub eye: Option<Eye>,
    pub yaw: Option<f32>,
    pub level: Option<bool>,
    pub pace: Option<bool>,
    /// switch to this `/CONF` mode once the session is read (`cmode=`), then start capturing in it (`crec`), as their
    /// clicks would; More settings open (`cmore`)
    pub mode: Option<String>,
    pub rec: bool,
    pub more: bool,
}

/// Which picture the screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Src {
    Preview,
    Webcam,
}

pub struct Capture {
    g: Arc<Gpu>,
    cx: Ctx,
    ctx: egui::Context,
    tap: Taps,
    /// the capture worker
    w: Worker,
    pub st: St,
    sid: u32,
    pub feed: Option<Arc<Mutex<Feed>>>,
    pub web: Option<Arc<Mutex<Webcam>>>,
    pub src: Src,
    web_in: webcam::Input,
    /// Webcam Mode may open the camera (off: a test-hook run without `realcam`)
    pub real: bool,
    /// the user wants the preview; the self-timer's shutter time
    want: bool,
    timer: Option<Instant>,
    stats: bool,
    /// More settings open
    more: bool,
    /// the panel's height from the shutter to the mode's More settings line (its last main settings row without one),
    /// last drawn: the mode cards leave it in view when they can
    below: f32,
    hook: Option<Hook>,
    /// the test hook sent its mode switch (1), its shutter (2)
    went: u8,
    done: bool,
    /// what an agent does with the camera now, as the window sets it ("An agent is taking a photo"), and as the
    /// shutter drew it in the last pass (the test hook says it)
    pub agent: Option<String>,
    pub drew: Option<String>,
    /// the shutter as drawn in the last pass, usable (`menu::Shutter::code`; the window clears it before each pass's
    /// screens); the menus' press asked for this pass, with the state its item showed ([`Capture::menu_shutter`]);
    /// under the test hook a press dropped is said
    pub drew_shutter: Option<u8>,
    menu: Option<u8>,
    pub log: bool,
}

impl Capture {
    pub fn new(
        g: &Arc<Gpu>,
        cx: &Ctx,
        ctx: &egui::Context,
        tap: Taps,
        hook: Option<Hook>,
    ) -> Capture {
        let c = ctx.clone();
        let w = Worker::spawn(move || c.request_repaint());
        let t2 = w.tx.clone();
        tap.lock().unwrap().notes = Some(Box::new(move |n: &Note| {
            drop(t2.send(Cmd::Note(n.clone())))
        }));
        let h = hook.clone().unwrap_or_default();
        Capture {
            g: g.clone(),
            cx: cx.clone(),
            ctx: ctx.clone(),
            tap,
            w,
            st: St::default(),
            sid: 0,
            feed: None,
            web: None,
            src: if h.webcam.is_some() {
                Src::Webcam
            } else {
                Src::Preview
            },
            web_in: h.webcam.clone().unwrap_or(webcam::Input::Uvc(2880, 1440)),
            real: true,
            want: h.on,
            timer: None,
            stats: h.stats.is_some(),
            more: h.more,
            below: 400.0,
            hook,
            went: 0,
            done: false,
            agent: None,
            drew: None,
            drew_shutter: None,
            menu: None,
            log: false,
        }
    }

    /// Starts the live preview, as its button would.
    pub fn start(&mut self) {
        (self.src, self.want) = (Src::Preview, true)
    }

    /// The menus' shutter (`menu::Cmd::Shutter`), for this pass's shutter: it presses only if it is drawn and usable
    /// and still does what the item said (`want`), else the press is dropped ([`menu_press`]).
    pub fn menu_shutter(&mut self, want: u8) {
        self.menu = Some(want)
    }

    /// The menus' press no shutter took this pass (it was not drawn): gone now, the state it asked for.
    pub fn drop_press(&mut self) -> Option<u8> {
        self.menu.take()
    }

    /// The menus' press, taken by this pass's shutter, which does `now` (usable: `can`): whether it presses, as
    /// [`menu_press`] decides; one that no longer does what its item said is gone (said under the test hook).
    fn menu_hit(&mut self, now: u8, can: bool) -> bool {
        let Some(want) = self.menu.take() else {
            return false;
        };
        let p = menu_press(want, now, can);
        if !p && self.log {
            eprintln!("x5desk: menu: camera.shutter: changed")
        }
        p
    }

    /// Recording in a mode that marks highlights (the Highlight button's).
    pub fn marking(&self) -> bool {
        let s = &self.st;
        s.on && running(s.cap) && s.mode.as_deref().is_some_and(conf::marks)
    }

    /// Mark Highlight: as the Highlight button.
    pub fn mark(&self) {
        let _ = self.w.tx.send(Cmd::Mark);
    }

    /// The live source of the Live screen.
    pub fn source(&self, s: Src) -> Option<crate::live::Src> {
        match s {
            Src::Preview => self.feed.clone().map(|f| f as _),
            Src::Webcam => self.web.clone().map(|w| w as _),
        }
    }

    /// `f` on the view of the picture shown (its lens preset, view and levelling), if it runs: the Camera place's and
    /// the Stream place's.
    pub fn view<R>(
        &self,
        f: impl FnOnce(&mut Eye, &mut stitch::View, &mut bool) -> R,
    ) -> Option<R> {
        let mut lv = true;
        match self.src {
            Src::Preview => self.feed.as_ref().map(|x| {
                let mut x = x.lock().unwrap();
                let (mut e, mut v) = (x.eye, x.view);
                lv = x.level;
                let r = f(&mut e, &mut v, &mut lv);
                (x.eye, x.view, x.level) = (e, v, lv);
                r
            }),
            Src::Webcam => self.web.as_ref().map(|x| {
                let mut x = x.lock().unwrap();
                let (mut e, mut v) = (x.eye, x.view);
                let r = f(&mut e, &mut v, &mut lv);
                (x.eye, x.view) = (e, v);
                r
            }),
        }
    }

    /// Every UI frame: the session, the worker's reports, the preview's start and stop, the self-timer.
    pub fn tick(&mut self) {
        let (sid, cam) = {
            let t = self.tap.lock().unwrap();
            (t.sid, t.cam.clone())
        };
        if sid != self.sid {
            // a new session: a preview of the old one starts again on it
            (self.sid, self.feed, self.st) = (sid, None, St::default());
            self.tap.lock().unwrap().frames = None;
            let _ = self.w.tx.send(Cmd::Cam(sid, cam.clone()));
        }
        // a report of an earlier session (sent before the worker took the new one) is stale
        while let Ok((n, s)) = self.w.rx.try_recv() {
            if n != self.sid {
                continue;
            }
            if let Some(f) = &self.feed {
                let mut f = f.lock().unwrap();
                if s.cal != self.st.cal
                    && let Some((c, n)) = &s.cal
                    && let Err(e) = f.cal(c, n)
                {
                    eprintln!("x5desk: live calibration from {n}: {e}");
                }
                if let Some(p) = &s.params {
                    f.params(p);
                }
                f.off = s.off.map(|o| o.0);
            }
            self.st = s;
        }
        let on = cam.is_some() && self.st.on;
        let want = self.want && self.src == Src::Preview;
        match (&self.feed, want && on) {
            (None, true) => {
                let (tx, rx) = mpsc::sync_channel(64);
                let lost = Arc::<AtomicU64>::default();
                let c = self.ctx.clone();
                let mut f = Feed::new(
                    &self.g,
                    &self.cx,
                    rx,
                    lost.clone(),
                    "Camera live preview",
                    move || c.request_repaint(),
                );
                if let Some(h) = &self.hook {
                    f.eye = h.eye.unwrap_or(f.eye);
                    f.view = stitch::View {
                        yaw: h.yaw.unwrap_or(0.0),
                        ..f.eye.view()
                    };
                    f.level = h.level.unwrap_or(true);
                    f.pace(h.pace.unwrap_or(true));
                }
                {
                    let mut t = self.tap.lock().unwrap();
                    (t.frames, t.lost) = (Some(tx), lost);
                }
                self.feed = Some(Arc::new(Mutex::new(f)));
                // a new feed takes the calibration of a new report
                self.st.cal = None;
                let _ = self.w.tx.send(Cmd::Live(true));
            }
            (Some(_), false) => {
                self.tap.lock().unwrap().frames = None;
                self.feed = None;
                if on {
                    let _ = self.w.tx.send(Cmd::Live(false));
                }
            }
            _ => {}
        }
        let web = self.want && self.src == Src::Webcam && self.web_ok();
        match (&self.web, web) {
            (None, true) => {
                let c = self.ctx.clone();
                let mut w = Webcam::new(
                    &self.g,
                    &self.cx,
                    self.web_in.clone(),
                    self.real,
                    move || c.request_repaint(),
                );
                if let Some(h) = &self.hook {
                    w.eye = h.eye.unwrap_or(w.eye);
                    w.view = stitch::View {
                        yaw: h.yaw.unwrap_or(0.0),
                        ..w.eye.view()
                    };
                }
                self.web = Some(Arc::new(Mutex::new(w)));
            }
            (Some(_), false) => self.web_off(),
            _ => {}
        }
        if self.timer.is_some_and(|t| Instant::now() >= t) {
            self.timer = None;
            // a self-timer runs in a photo mode that did not capture: its photo, or its interval or starlapse started
            if let Some(m) = self.st.mode.as_deref()
                && let Some(c) = press(conf::shot(m), false)
            {
                let _ = self.w.tx.send(c);
            }
        }
        self.measure();
        self.hooked();
        if self.timer.is_some() || self.st.since.is_some() {
            self.ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Lets go of the Webcam Mode with its device free at once: the next stream's open fails while another handle
    /// streams, and the Live screen's output may hold the source a pass longer.
    fn web_off(&mut self) {
        if let Some(w) = self.web.take() {
            w.lock().unwrap().stop();
        }
    }

    /// The test hook's statistics are printed (and the run may end); ready for a screenshot: a second of pictures (or
    /// the Webcam Mode's error: none come after it; nothing where it doesn't run) and, with a camera session, the
    /// worker's first report on it (it sends one only after reading the mode, its values and `/CONF`, which may fail or
    /// be absent: a replayed camera without `conf=`). `none`: the Camera place has no camera to come (its connection
    /// tried, the bus looked at), so the live preview waits for none.
    pub fn idle(&self, none: bool) -> bool {
        let cam = self.tap.lock().unwrap().cam.is_some();
        let shown = match self.src {
            Src::Preview if !cam && none => true,
            Src::Preview => {
                (self.feed.as_ref()).is_some_and(|f| f.lock().unwrap().counts().dec > 30)
            }
            Src::Webcam => {
                !self.web_ok()
                    || (self.web.as_ref()).is_some_and(|w| {
                        let w = w.lock().unwrap();
                        w.taken() > 30 || w.err().is_some()
                    })
            }
        };
        let stats = self.hook.as_ref().is_none_or(|h| h.stats.is_none()) || self.done;
        // the hook's mode and capture reached
        let s = &self.st;
        let hk = self.hook.as_ref().is_none_or(|h| {
            h.mode.as_ref().is_none_or(|m| s.mode.as_ref() == Some(m)) && (!h.rec || running(s.cap))
        });
        (!self.want || shown) && (!cam || s.on && hk) && stats
    }

    /// Test hook: `cmode=`'s switch once the session's `/CONF` and mode are read, then `crec`'s start in it, each sent
    /// once, as a click on the mode's card and on the shutter would.
    fn hooked(&mut self) {
        let (Some(h), s) = (&self.hook, &self.st) else {
            return;
        };
        let Some(cur) = s.mode.clone().filter(|_| s.on && s.conf.is_some()) else {
            return;
        };
        let want = h.mode.clone().unwrap_or_else(|| cur.clone());
        if self.went == 0 && want != cur {
            let _ = self.w.tx.send(Cmd::Mode(want));
            self.went = 1;
        } else if want == cur && h.rec && self.went < 2 && !running(s.cap) {
            if let Some(c) = press(conf::shot(&cur), false) {
                let _ = self.w.tx.send(c);
            }
            self.went = 2;
        }
    }

    /// The Webcam Mode's picture is flat (1920 × 1080; before its first picture: the size asked for), where views of
    /// the 360 picture do not apply.
    pub fn flat(&self) -> bool {
        self.src == Src::Webcam
            && (self.web.as_ref()).is_some_and(|w| match w.lock().unwrap().pano() {
                Some(p) => !p,
                None => matches!(self.web_in, webcam::Input::Uvc(w, h) if w != 2 * h),
            })
    }

    /// Prints the statistics once `stats=` seconds of pictures went by, or the Webcam Mode failed (test hook).
    fn measure(&mut self) {
        let Some(secs) = self
            .hook
            .as_ref()
            .and_then(|h| h.stats)
            .filter(|_| !self.done)
        else {
            return;
        };
        let due = |t: Option<Instant>| t.is_some_and(|t| t.elapsed().as_secs_f64() >= secs);
        let (end, r) = match self.src {
            Src::Preview => match &self.feed {
                Some(f) => {
                    let f = f.lock().unwrap();
                    (due(f.stats.t0), f.report())
                }
                None => return,
            },
            // after an error no picture comes: the numbers so far, with it
            Src::Webcam => match &self.web {
                Some(w) => {
                    let w = w.lock().unwrap();
                    match w.err() {
                        Some(e) => (true, format!("{}; {e}", w.report())),
                        None => (due(w.t0), w.report()),
                    }
                }
                None => return,
            },
        };
        if end {
            let c = self.st.off.map_or("no camera clock".into(), |o| {
                format!("camera clock round trip {:.1} ms", o.1)
            });
            println!("x5desk capture stats ({:?}, {c}): {r}", self.src);
            self.done = true;
        }
    }

    /// What the Webcam Mode streams from: the camera at a size, or a capture replayed.
    pub fn web_in(&self) -> &webcam::Input {
        &self.web_in
    }

    /// Webcam Mode runs here: UVC capture ([`webcam::UVC`]), or a capture replayed.
    pub fn web_ok(&self) -> bool {
        webcam::UVC || matches!(self.web_in, webcam::Input::File(_))
    }

    /// The live preview's pictures shown so far while it runs (the test hook says them: `main::preview_said`).
    pub fn pictures(&self) -> Option<u64> {
        let f = self.feed.as_ref().filter(|_| self.src == Src::Preview)?;
        Some(f.lock().unwrap().stats.shown)
    }

    /// A camera session to capture on (the camera connected in app mode).
    pub fn on(&self) -> bool {
        self.tap.lock().unwrap().cam.is_some()
    }

    /// The picture: the preview or the Webcam Mode in the view of the lens preset, its size and state over it, and the
    /// lens presets, Dewarp, the level and the pace at its foot; off, what starts it.
    pub fn picture(&mut self, ui: &mut Ui, rs: &RenderState) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, VIDEO);
        let ppp = ui.ctx().pixels_per_point();
        // a flat picture is shown as it is: no view to fit or steer
        let flat = self.flat();
        let pv = self.src == Src::Preview;
        let tex = self.view(|e, v, _| {
            let r = if flat { rect } else { e.fit(rect) };
            (r, !flat && e.steer(ui, &resp, r, v))
        });
        let Some((r, dirty)) = tex else {
            return self.off(ui, rect);
        };
        let size = [r.width(), r.height()].map(|x| ((x * ppp).round() as u32).max(1));
        let (mut lines, stats) = (vec![], self.stats);
        let mut held = false;
        let (id, rep, err, ready) = match self.src {
            Src::Preview => {
                let mut f = self.feed.as_ref().unwrap().lock().unwrap();
                let id = f.render(rs, size, dirty).filter(|_| f.ready());
                if !f.ready() {
                    lines.push(match &self.st.cal {
                        None => t("Waiting for the camera's calibration…").into(),
                        Some(_) => t("Waiting for the camera's picture…").into(),
                    });
                } else if let Some(s) = f.stale() {
                    // the camera stopped streaming: its last picture, said so until the link gives up on it
                    held = true;
                    lines.push(tr!(
                        "No picture from the camera for {s} s: this is its last one",
                        s
                    ));
                }
                (id, stats.then(|| f.report()), f.err(), f.ready())
            }
            Src::Webcam => {
                let mut w = self.web.as_ref().unwrap().lock().unwrap();
                let id = w.render(rs, size, dirty).filter(|_| w.pano().is_some());
                if w.pano().is_none() {
                    lines.push(t("Waiting for the Webcam Mode's picture…").into());
                }
                let ready = w.pano().is_some();
                (id, stats.then(|| w.report()), w.err().or(w.note()), ready)
            }
        };
        if let Some(id) = id {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            p.image(id, r, uv, Color32::WHITE);
        }
        lines.extend(err);
        self.ctx.request_repaint_after(Duration::from_millis(250));
        // its state and size at the top left
        let mut chips: Vec<(Option<Color32>, String)> = vec![];
        match self.src {
            Src::Preview => {
                chips.push(((ready && !held).then_some(GREEN), t("Live").into()));
                if let Some(x) = &self.st.params {
                    chips.push((
                        None,
                        tr!(
                            "{w} × {h} · {fps} fps",
                            w = x.width,
                            h = x.height,
                            fps = x.fps
                        ),
                    ));
                }
            }
            Src::Webcam => {
                chips.push((ready.then_some(GREEN), t("Webcam Mode").into()));
                chips.push((
                    None,
                    match &self.web_in {
                        webcam::Input::File(f) => tr!(
                            "replaying {file}",
                            file = f.file_name().unwrap_or_default().to_string_lossy()
                        ),
                        webcam::Input::Uvc(w, h) => format!("{w} × {h}"),
                    },
                ));
            }
        }
        if let Some(t) = self.st.since.filter(|_| running(self.st.cap)) {
            chips.push((Some(RECORD), clock(t.elapsed().as_secs())));
        }
        let mut y = rect.top() + 16.0;
        let mut x = rect.left() + 16.0;
        for (dot, s) in &chips {
            let mono = dot.is_none();
            let f = if mono { mono_f() } else { semibold(12.0) };
            let g = p.layout_no_wrap(s.clone(), f, TEXT);
            let lead = if dot.is_some() { 13.0 } else { 0.0 };
            let c = Rect::from_min_size(pos2(x, y), vec2(g.size().x + lead + 18.0, 24.0));
            p.rect_filled(c, 6.0, SCRIM);
            if let Some(d) = dot {
                p.circle_filled(pos2(c.left() + 12.5, c.center().y), 3.5, *d);
            }
            p.galley(
                pos2(c.left() + 9.0 + lead, c.center().y - g.size().y / 2.0),
                g,
                TEXT,
            );
            x = c.right() + 6.0;
        }
        y += 30.0;
        // what it waits for, its errors and statistics under them
        for (l, mono) in (lines.into_iter().map(|l| (l, false))).chain(rep.map(|r| (r, true))) {
            let f = if mono {
                FontId::monospace(12.0)
            } else {
                FontId::proportional(12.0)
            };
            let g = p.layout(l, f, TEXT, rect.width() - 50.0);
            let c = Rect::from_min_size(pos2(rect.left() + 16.0, y), g.size() + vec2(18.0, 8.0));
            p.rect_filled(c, 6.0, SCRIM);
            p.galley(c.min + vec2(9.0, 4.0), g, TEXT);
            y = c.bottom() + 6.0;
        }
        let (e, level) = self.view(|e, _, lv| (*e, *lv)).unwrap_or_default();
        // the level line where the horizon sits once levelled
        if pv && level && ready && !e.sphere && e.lens != Lens::Planet {
            let (c, k) = (r.center(), TEXT.gamma_multiply(0.55));
            p.hline((c.x - 80.0)..=(c.x + 80.0), c.y, (1.0, k));
            p.vline(c.x, (c.y - 7.0)..=(c.y + 7.0), (1.0, k));
        }
        self.controls(ui, rect, e, flat);
    }

    /// The picture's foot: the lens presets and the whole sphere at the left; Dewarp, the level, the pace and the menu
    /// (statistics, stop) at the right, a row higher when they don't fit beside them.
    fn controls(&mut self, ui: &mut Ui, rect: Rect, e: Eye, flat: bool) {
        let pv = self.src == Src::Preview;
        let (b, mut x) = (rect.bottom() - 16.0, rect.left() + 16.0);
        let names = Lens::ALL.map(Lens::name);
        let mut to = e;
        if !flat {
            let w = pills_w(ui, &names, 12.0);
            let r = Rect::from_min_size(pos2(x, b - 34.0), vec2(w, 34.0));
            let cur = (!e.sphere).then_some(e.lens as usize);
            if let Some(i) = pills(ui, r, "lens", &names, cur, true, &[], &[], 12.0) {
                (to.lens, to.sphere) = (Lens::ALL[i], false);
            }
            let s = "Whole sphere";
            let r = Rect::from_min_size(pos2(r.right() + 8.0, b - 34.0), vec2(over_w(ui, s), 34.0));
            let tip =
                "The whole frame flat, 360° across and 180° high, centered where the view looks";
            if over(ui, r, s, e.sphere, tip).clicked() {
                to.sphere = !e.sphere;
            }
            x = r.right();
        }
        if to != e {
            self.view(|e, v, _| (*v, *e) = (e.turn(to, v), to));
        }
        // right to left
        let lv = |o: bool| if o { "Level: on" } else { "Level: off" };
        let sm = |o: bool| if o { "Smooth: on" } else { "Smooth: off" };
        let paced = (self.feed.as_ref()).is_some_and(|f| f.lock().unwrap().paced());
        let level = self.view(|_, _, l| *l).unwrap_or(true);
        let dw = match e.sphere || e.lens == Lens::Planet || flat {
            true => 0.0,
            false => dewarp_w(ui) + 8.0,
        };
        let opts = if pv && !flat {
            over_w(ui, lv(level)) + over_w(ui, sm(paced)) + 16.0
        } else {
            0.0
        };
        let w = 34.0 + dw + opts;
        let up = x + 8.0 > rect.right() - 16.0 - w;
        let b = if up { b - 42.0 } else { b };
        let mut at = rect.right() - 16.0;
        let r = Rect::from_min_max(pos2(at - 34.0, b - 34.0), pos2(at, b));
        ui.painter().rect_filled(r, 8.0, SCRIM);
        let m = ui
            .scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                viewer::more(ui, "The picture's statistics; stop it")
            })
            .inner;
        egui::Popup::menu(&m).show(|ui| {
            if viewer::row(
                ui,
                "Statistics",
                self.stats,
                "Its pacing and decoding over the picture",
            ) {
                self.stats = !self.stats;
            }
            let s = match self.src {
                Src::Preview => "Stop the live preview",
                Src::Webcam => "Stop Webcam Mode",
            };
            if ui.button(t(s)).clicked() {
                self.want = false;
                ui.close();
            }
        });
        at = r.left() - 8.0;
        if pv && !flat {
            for (s, tip, k) in [
                (
                    sm(paced),
                    "Show the pictures at the camera's pace (the X5 sends them in pairs): about a frame of latency. \
                     Off: always the newest picture. The Stream place's outputs always go at the camera's pace, and \
                     while they run this view shows what they send",
                    0,
                ),
                (lv(level), "Level the horizon with the camera's IMU", 1),
            ] {
                let w = over_w(ui, s);
                let r = Rect::from_min_max(pos2(at - w, b - 34.0), pos2(at, b));
                if over(ui, r, s, true, tip).clicked() {
                    match k {
                        0 => {
                            if let Some(f) = &self.feed {
                                f.lock().unwrap().pace(!paced)
                            }
                        }
                        _ => drop(self.view(|_, _, l| *l = !*l)),
                    }
                }
                at = r.left() - 8.0;
            }
        }
        if dw > 0.0 {
            // the Dewarp button sits 16 inside its rect's corner
            let r = Rect::from_min_max(rect.left_top(), pos2(at + 16.0, b + 16.0));
            self.view(|e, v, _| viewer::flip(ui, r, e, v));
        }
    }

    /// The picture off: what starts it, amber (the view's one main action then).
    fn off(&mut self, ui: &mut Ui, rect: Rect) {
        let (s, b) = match (self.src, self.want) {
            (Src::Webcam, _) if !self.web_ok() => ("Webcam Mode off", ""),
            // asked for: the camera's session not read yet
            (_, true) => ("Starting the live preview…", ""),
            (Src::Preview, _) => ("Live preview off", "Start live preview"),
            (Src::Webcam, _) => ("Webcam Mode off", "Start Webcam Mode"),
        };
        let can = self.src == Src::Webcam || self.on();
        let p = ui.painter();
        p.text(
            rect.center() - vec2(0.0, 30.0),
            Align2::CENTER_CENTER,
            t(s),
            semibold(15.0),
            SECOND,
        );
        // where Webcam Mode doesn't run: why, in place of its button
        if self.src == Src::Webcam && !self.web_ok() {
            let (c, f) = (rect.center() - vec2(0.0, 8.0), FontId::proportional(12.0));
            p.text(c, Align2::CENTER_CENTER, t(webcam::ONLY), f, QUIET);
        }
        if b.is_empty() {
            return;
        }
        let w = ui
            .painter()
            .layout_no_wrap(t(b).into(), semibold(13.0), TEXT)
            .size()
            .x
            + 28.0;
        let r = Rect::from_center_size(rect.center() + vec2(0.0, 8.0), vec2(w, 38.0));
        let res = ui
            .scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                btn(ui, None, b, true, false, Some(w), can)
            })
            .inner;
        if res.clicked() {
            self.want = true;
        }
    }

    /// The panel's Webcam Mode section: what it is, the picture size asked for.
    pub fn webcam(&mut self, ui: &mut Ui) {
        viewer::section(ui, false, |ui| {
            caps(ui, "Webcam Mode");
            let mut w = self.web_in.clone();
            match &w {
                webcam::Input::File(p) => viewer::text(
                    ui,
                    &tr!("Replaying {file}.", file = p.display()),
                    12.0,
                    SECOND,
                ),
                webcam::Input::Uvc(..) if !webcam::UVC => {
                    viewer::text(ui, webcam::ONLY, 12.0, SECOND)
                }
                webcam::Input::Uvc(..) => {
                    viewer::text(
                        ui,
                        "The camera as a USB webcam (UVC): its own 360° equirect or a flat picture. On the X5: its \
                         USB mode, then Webcam Mode.",
                        12.0,
                        SECOND,
                    );
                    let items = ["2880 × 1440 equirect", "1920 × 1080 flat"];
                    let cur = matches!(w, webcam::Input::Uvc(1920, _)) as usize;
                    if let Some(i) = viewer::seg(ui, "uvc size", &items, Some(cur), 1, 12.0, &[]) {
                        w = [
                            webcam::Input::Uvc(2880, 1440),
                            webcam::Input::Uvc(1920, 1080),
                        ][i]
                            .clone();
                    }
                }
            }
            if w != self.web_in {
                self.web_in = w;
                self.web_off();
            }
        });
    }

    /// What the capture worker knows beyond the panel, for the camera's details: label, value, a warning.
    pub fn facts(&self) -> Vec<(&'static str, String, bool)> {
        let s = &self.st;
        if !s.on {
            return vec![];
        }
        let st = pb::CaptureState::try_from(s.cap).unwrap_or(pb::CaptureState::Idle);
        let t = s.since.map_or(String::new(), |t| {
            format!(" {}", clock(t.elapsed().as_secs()))
        });
        let mut v = vec![(
            "Capture",
            match st {
                pb::CaptureState::Idle => crate::l10n::t("idle").into(),
                x => format!("{}{t}", x.as_str_name().to_lowercase().replace('_', " ")),
            },
            false,
        )];
        match (&s.temp, s.o.temp) {
            (Some(t), _) => v.push((
                "Temperature",
                format!(
                    "{} ({} °C)",
                    t.level()
                        .as_str_name()
                        .trim_start_matches("TEMP_")
                        .to_lowercase(),
                    t.celsius
                ),
                t.level >= pb::Temp::High as i32,
            )),
            (None, x) if x != 0 => v.push(("Temperature", format!("{x} °C"), false)),
            _ => {}
        }
        if let Some((_, n)) = &s.cal {
            v.push(("Live calibration", tr!("{n}, from the camera", n), false));
        }
        if let Some(cf) = &s.conf {
            let b = cf
                .block(s.both)
                .map_or(crate::l10n::t("no block for this lens setting"), |b| {
                    &b.name
                });
            v.push(("/CONF", tr!("version {v}, {b}", v = cf.version, b), false));
        }
        v.push(("Notifications", format!("{} · {}", s.notes, s.last), false));
        v
    }

    /// The panel's shooting face: MODE, the shutter, SETTINGS.
    pub fn shoot(&mut self, ui: &mut Ui) {
        let s = self.st.clone();
        let say = |ui: &mut Ui, w: &str| {
            viewer::section(ui, true, |ui| {
                viewer::text(ui, w, 13.0, SECOND);
                if let Some((n, e)) = &s.note {
                    viewer::text(ui, &tx(n), 12.0, if *e { DANGER } else { QUIET });
                }
            })
        };
        // the worker reports a session only once it tried to read /CONF
        if !s.on {
            return say(ui, "Reading the camera's modes and settings…");
        }
        let Some(cf) = &s.conf else {
            return say(
                ui,
                "The camera's /CONF could not be read: no capture controls.",
            );
        };
        let Some(b) = cf.block(s.both) else {
            return say(ui, "/CONF has no block for this lens setting.");
        };
        let m = s.mode.clone().unwrap_or_default();
        let small = ui.ctx().content_rect().height() < 600.0;
        // the room down to the panel's foot, less what is to stay in view under the cards
        let room = ui.clip_rect().bottom() - ui.cursor().top() - MODES - self.below;
        viewer::section(ui, false, |ui| {
            let groups = cards(b);
            let all: Vec<String> = (groups.iter().flat_map(|g| &g.1))
                .map(|c| c.0.clone())
                .collect();
            let w = ui.available_width();
            let cols = if w >= 300.0 { 3 } else { 2 };
            // a low window: the modes in a list only, so the shutter and the settings stay in sight
            let shown = match small {
                true => vec![],
                false => pick(&all, &m, fits(room, cols, all.len())),
            };
            let new = |x: &str| (groups.iter().flat_map(|g| &g.1)).any(|c| c.0 == x && !c.2);
            ui.horizontal(|ui| {
                caps(ui, "Mode");
                if shown.iter().any(|x| new(x)) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        untested(
                            ui,
                            "Untested: the switch to the modes marked so has not run on an X5 yet",
                        );
                        let (r, _) = ui.allocate_exact_size(vec2(6.0, 12.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 3.0, AMBER);
                    });
                }
            });
            let [h, gap] = CARD;
            let cw = (w - gap * (cols - 1) as f32) / cols as f32;
            let n = shown.len().div_ceil(cols);
            if n > 0 {
                let (rr, _) =
                    ui.allocate_exact_size(vec2(w, n as f32 * (h + gap) - gap), Sense::hover());
                for (i, x) in shown.iter().enumerate() {
                    let c = Rect::from_min_size(
                        rr.min
                            + vec2(
                                (i % cols) as f32 * (cw + gap),
                                (i / cols) as f32 * (h + gap),
                            ),
                        vec2(cw, h),
                    );
                    let on = *x == m;
                    let label = t(conf::label(x));
                    let mut res =
                        ui.interact(c, ui.make_persistent_id(("mode", x)), Sense::click());
                    res.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, label));
                    let hot = res.hovered() || res.has_focus();
                    let p = ui.painter();
                    let (fill, line) = match (on, hot) {
                        (true, _) => (AMBER.gamma_multiply(0.10), AMBER),
                        (_, true) => (LINE, QUIET),
                        _ => (RAISED, LINE),
                    };
                    p.rect(c, 9.0, fill, (2.0, line), egui::StrokeKind::Inside);
                    let f = match (on, cols) {
                        (true, 3) => semibold(12.0),
                        (true, _) => semibold(13.0),
                        (_, 3) => medium(12.0),
                        _ => medium(13.0),
                    };
                    p.text(c.center(), Align2::CENTER_CENTER, label, f, TEXT);
                    if new(x) {
                        p.circle_filled(c.right_top() + vec2(-8.0, 8.0), 3.0, AMBER);
                        res = res.on_hover_text(t(
                            "Untested: the switch to this mode has not run on an X5 yet; its request is unit-tested",
                        ));
                    }
                    if res
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                        && !on
                    {
                        let _ = self.w.tx.send(Cmd::Mode(x.to_string()));
                    }
                }
            }
            // the others in a list: More modes, or every mode in a low window
            let rest: Vec<&str> = (all.iter().map(String::as_str))
                .filter(|x| !shown.contains(x))
                .collect();
            if !rest.is_empty() {
                self.modes(ui, &groups, &m, &rest, small);
            }
        });
        let Some(md) = b.mode(&m) else {
            return say(ui, &tr!("/CONF has no mode {m}", m));
        };
        let ([main, more], timer, other) = rows(&s, md, &m);
        let y0 = ui.cursor().top();
        viewer::section(ui, false, |ui| self.shutter(ui, &s, &m, timer, small));
        let show = self.hook.as_ref().is_some_and(|h| h.more);
        let mut y2 = None;
        viewer::section(ui, true, |ui| {
            caps(ui, "Settings");
            for r in &main {
                self.setting(ui, r);
            }
            y2 = Some(ui.cursor().top());
            if more.is_empty() && other.is_empty() {
                return;
            }
            let s = tr!("More settings of this mode ({n})", n = more.len());
            let d = if self.more {
                "M6 9l6 6 6-6"
            } else {
                "M9 6l6 6-6 6"
            };
            let b = viewer::quiet(ui, Some(d), &s, false);
            y2 = Some(ui.cursor().top());
            // the test hook's More settings in sight
            if show {
                b.scroll_to_me(Some(egui::Align::Center));
            }
            if b.clicked() {
                self.more = !self.more;
            }
            if self.more {
                for r in &more {
                    self.setting(ui, r);
                }
                if !other.is_empty() {
                    let t = "In /CONF too, read only here:";
                    viewer::text(ui, t, 11.0, QUIET);
                    for (k, v) in &other {
                        viewer::text(ui, &format!("{k}: {v}"), 11.0, QUIET);
                    }
                }
            }
        });
        if let Some(y) = y2 {
            self.below = y - y0;
        }
    }

    /// The modes in a list (grouped photo, video, live; "untested" on those whose switch has not run on an X5): `rest`
    /// behind More modes, or in a low window (`all`) every mode, the current one (`m`) its label.
    fn modes(&self, ui: &mut Ui, groups: &Cards, m: &str, rest: &[&str], all: bool) {
        let cur = (groups.iter().flat_map(|g| &g.1)).find(|c| c.0 == m);
        let (t, new) = match all {
            true => (
                cur.map_or(t(conf::label(m)).to_owned(), |c| c.1.clone()),
                cur.is_some_and(|c| !c.2),
            ),
            false => (tr!("More modes ({n})", n = rest.len()), false),
        };
        ui.horizontal(|ui| {
            let w = ui.available_width() - if new { 60.0 } else { 0.0 };
            egui::ComboBox::from_id_salt("modes")
                .width(w)
                .selected_text(t)
                .show_ui(ui, |ui| {
                    for (name, l) in groups {
                        let l: Vec<_> = l.iter().filter(|c| rest.contains(&c.0.as_str())).collect();
                        if l.is_empty() {
                            continue;
                        }
                        ui.label(egui::RichText::new(crate::l10n::t(name)).size(11.0).color(QUIET));
                        for (x, label, tested) in l {
                            let mut j = egui::text::LayoutJob::default();
                            j.append(label, 0.0, egui::TextFormat::simple(medium(13.0), TEXT));
                            if !tested {
                                let f = egui::TextFormat::simple(FontId::proportional(11.0), AMBER);
                                j.append(crate::l10n::t(" untested"), 0.0, f);
                            }
                            if ui.selectable_label(x.as_str() == m, j).clicked() && x != m {
                                let _ = self.w.tx.send(Cmd::Mode(x.clone()));
                            }
                        }
                    }
                });
            if new {
                untested(
                    ui,
                    "Untested: the switch to this mode has not run on an X5 yet; its request is unit-tested",
                );
            }
        });
    }

    /// A row of SETTINGS: its label, the control for its values (a switch, the EV's steps, a choice of two, a list,
    /// or the one value it has now), "untested" when its write has not run on an X5.
    fn setting(&self, ui: &mut Ui, r: &Row) {
        let c = r.cur.as_deref();
        let tag = r.wired && !r.ok;
        let tip = match (r.wired, tag) {
            (false, _) => "Read only here: its encoding is not known for sure",
            (_, true) => UNV,
            _ => "",
        };
        let mut pick = None;
        // the design's 110-point label column, narrower in a narrow panel
        let lw = if ui.available_width() >= 300.0 {
            110.0
        } else {
            96.0
        };
        ui.horizontal(|ui| {
            let g = ui.painter().layout(
                t(r.label).into(),
                FontId::proportional(13.0),
                if r.wired { SECOND } else { OFF },
                lw - 6.0,
            );
            let (lr, _) = ui.allocate_exact_size(vec2(lw, g.size().y.max(30.0)), Sense::hover());
            ui.painter()
                .galley(pos2(lr.left(), lr.center().y - g.size().y / 2.0), g, SECOND);
            let tw = if tag { 58.0 } else { 0.0 };
            let w = (ui.available_width() - tw).max(60.0);
            let bools = r.al.iter().all(|v| v == "true" || v == "false");
            let res = ui
                .add_enabled_ui(r.wired, |ui| {
                    if bools {
                        let on = c == Some("true");
                        let s = viewer::switch(ui, on, r.wired && r.al.len() == 2, r.label);
                        if s.clicked() {
                            pick = Some((!on).to_string());
                        }
                        s
                    } else if r.sl == Slot::Ev && r.al.len() > 2 {
                        let i = c.and_then(|c| r.al.iter().position(|v| v == c));
                        let step = |ui: &mut Ui, s: &str, to: Option<usize>| {
                            let b = ui.add_enabled_ui(to.is_some(), |ui| {
                                ui.add_sized([28.0, 28.0], egui::Button::new(s))
                            });
                            (b.inner.clicked()).then_some(to).flatten()
                        };
                        let lo = step(ui, "−", i.and_then(|i| i.checked_sub(1)));
                        let (vr, res) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                        let v = c.map_or("?".into(), |v| show(r.sl, v));
                        ui.painter()
                            .text(vr.center(), Align2::CENTER_CENTER, v, mono(13.0), TEXT);
                        let hi = step(ui, "+", i.map(|i| i + 1).filter(|&i| i < r.al.len()));
                        pick = lo.or(hi).map(|i| r.al[i].clone());
                        res
                    } else if r.al.len() == 1 {
                        let (vr, res) =
                            ui.allocate_exact_size(vec2(w.min(160.0), 30.0), Sense::hover());
                        ui.painter().text(
                            pos2(vr.left(), vr.center().y),
                            Align2::LEFT_CENTER,
                            shown(r.sl, &r.al[0]),
                            mono(12.0),
                            TEXT,
                        );
                        res
                    } else if r.al.len() == 2 && {
                        let items: Vec<String> = r.al.iter().map(|v| shown(r.sl, v)).collect();
                        let items: Vec<&str> = items.iter().map(String::as_str).collect();
                        pills_w(ui, &items, 12.0) <= w
                    } {
                        let items: Vec<String> = r.al.iter().map(|v| shown(r.sl, v)).collect();
                        let items: Vec<&str> = items.iter().map(String::as_str).collect();
                        let cur = c.and_then(|c| r.al.iter().position(|v| v == c));
                        let (pr, res) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
                        if let Some(i) = pills(ui, pr, &r.k, &items, cur, false, &[], &[], 12.0) {
                            pick = Some(r.al[i].clone());
                        }
                        res
                    } else {
                        // `w` wide at most: its value cut short, "untested" beside it
                        ui.allocate_ui(vec2(w, 30.0), |ui| {
                            egui::ComboBox::from_id_salt(&r.k)
                                .width(w)
                                .truncate()
                                .selected_text(c.map_or("?".into(), |v| shown(r.sl, v)))
                                .show_ui(ui, |ui| {
                                    for v in &r.al {
                                        if ui
                                            .selectable_label(c == Some(v), shown(r.sl, v))
                                            .clicked()
                                        {
                                            pick = Some(v.clone());
                                        }
                                    }
                                })
                                .response
                        })
                        .inner
                    }
                })
                .inner;
            if !tip.is_empty() {
                res.on_hover_text(t(tip));
            }
            if tag {
                untested(ui, UNV);
            }
        });
        if let Some(v) = pick.filter(|v| Some(v.as_str()) != c) {
            let _ = self.w.tx.send(Cmd::Set(r.k.clone(), v));
        }
    }

    /// The shutter: its button and words, Highlight while recording in a mode that marks, the self-timer, the worker's
    /// last word, the battery too low to record. The Space bar presses it.
    fn shutter(&mut self, ui: &mut Ui, s: &St, m: &str, timer: Option<Row>, small: bool) {
        let shot = conf::shot(m);
        let run = running(s.cap);
        // what ran on an X5: a photo, a normal recording
        let ok = matches!(
            shot,
            Shot::Photo(pb::take_photo::Kind::Single)
                | Shot::Rec(pb::RecordMode::Normal)
                | Shot::None
        );
        let low = s.o.battery.as_ref().is_some_and(camera::empty);
        // no recording at 5 % unless charging
        let can = match shot {
            Shot::None => false,
            Shot::Photo(_) => true,
            _ => run || !low,
        };
        let left = (s.o.photos_left, s.o.video_left.max(s.po.time_left));
        let t = (self.timer).map(|t| {
            t.saturating_duration_since(Instant::now())
                .as_secs_f64()
                .ceil() as u64
        });
        let since = s.since.filter(|_| run).map(|x| x.elapsed().as_secs());
        let (txt, sub) = words(m, since.or(run.then_some(0)), t, left);
        // what it does, for the menus: their item's title, and the press they ask for in this pass
        let now = face(shot, run, t.is_some()).map_or(0, crate::menu::Shutter::code);
        self.drew_shutter = (can && now != 0).then_some(now);
        let (mut hit, mut mark) = (false, false);
        let d = if small { 52.0 } else { 64.0 };
        // Highlight at the right of the words when they fit beside it on their lines, else under them
        let tw = ui
            .painter()
            .layout_no_wrap(txt.clone(), semibold(15.0), TEXT)
            .size()
            .x;
        let tw = tw + if ok { 0.0 } else { 60.0 };
        let sw = (ui.painter())
            .layout_no_wrap(sub.clone(), FontId::proportional(12.0), TEXT)
            .size()
            .x;
        let tw = tw.max(sw);
        let marks = conf::marks(m);
        let beside = marks && ui.available_width() - d - 12.0 >= tw + 116.0;
        let hl = |ui: &mut Ui| {
            let tip =
                "While recording: flags this moment in the recording. Auto edit always keeps it.";
            btn(ui, Some(FLAG), "Highlight", false, false, None, run)
                .on_hover_text(crate::l10n::t(tip))
                .clicked()
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            hit = disc(ui, d, shot, run, t, can, &txt).clicked();
            let hw = if beside { 116.0 } else { 0.0 };
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - hw);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&txt)
                            .font(semibold(15.0))
                            .color(if can { TEXT } else { OFF }),
                    );
                    if !ok {
                        untested(ui, UNV);
                    }
                });
                viewer::text(ui, &sub, 12.0, SECOND);
            });
            if beside {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    mark = hl(ui)
                });
            }
        });
        if marks && !beside {
            // a row of its own: a right-to-left layout in the panel would take all the height below
            let size = vec2(ui.available_width(), 34.0);
            let at = egui::Layout::right_to_left(egui::Align::Center);
            ui.allocate_ui_with_layout(size, at, |ui| mark = hl(ui));
        }
        if mark {
            let _ = self.w.tx.send(Cmd::Mark);
        }
        // the menus' press, if it still does what their item said
        hit |= self.menu_hit(now, can);
        // the Space bar, unless a field, a button, a popup or a question has the keys (`menu::busy`)
        if can && !crate::menu::busy(ui.ctx()) {
            let space = egui::Key::Space;
            hit |= ui.input_mut(|i| {
                crate::menu::bare(i, space).is_some() && i.consume_key(egui::Modifiers::NONE, space)
            });
        }
        if hit {
            // the mode's own self-timer: its values read (another mode's stay after a failed read)
            let timer = if conf::photo(m) && s.vals.as_deref() == Some(m) {
                s.po.timer
            } else {
                0
            };
            self.timer = match (self.timer, timer, run) {
                (Some(_), ..) => None,
                // the X5 leaves the self-timer to the client
                (None, t, false) if t > 0 => Some(Instant::now() + Duration::from_secs(t as u64)),
                _ => {
                    if let Some(c) = press(shot, run) {
                        let _ = self.w.tx.send(c);
                    }
                    None
                }
            };
        }
        if let Some(r) = &timer {
            self.setting(ui, r);
        }
        if let Some(a) = &self.agent {
            viewer::text(ui, a, 12.0, AMBER);
            self.drew = Some(a.clone());
        }
        if low {
            viewer::text(
                ui,
                "Battery at 5 % or less: charge the camera to record.",
                12.0,
                DANGER,
            );
        }
        if let Some((n, e)) = &s.note {
            viewer::text(ui, &tx(n), 12.0, if *e { DANGER } else { QUIET });
        }
    }
}

/// What the window's agents' host on this screen's worker takes (`mcp::window`).
impl Capture {
    /// The capture worker's commands (an agents' host's asks).
    pub fn cmds(&self) -> mpsc::Sender<Cmd> {
        self.w.tx.clone()
    }
}

/// Copies of the worker's reports for the tests: the window's agents' host asks for its own once it has its kept files.
#[cfg(test)]
impl Capture {
    /// Copies of the worker's reports from now on, the next one first (an agents' host beside this screen).
    pub fn tee(&self) -> mpsc::Receiver<(u32, St)> {
        let (tx, rx) = mpsc::channel();
        let _ = self.w.tx.send(Cmd::Tee(tx));
        rx
    }
}

/// JetBrains Mono 500 at 12: the picture's size and time.
fn mono_f() -> FontId {
    mono(12.0)
}

/// "untested" in amber, with its tooltip.
pub fn untested(ui: &mut Ui, tip: &str) {
    ui.label(egui::RichText::new(t("untested")).size(11.0).color(AMBER))
        .on_hover_text(t(tip));
}

/// The width of a choice in [`pills`] of `s`.
fn pill_w(ui: &Ui, s: &str, f: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(t(s).into(), medium(f), TEXT)
        .size()
        .x
        + 20.0
}

/// The width of [`pills`] of `items`.
pub fn pills_w(ui: &Ui, items: &[&str], f: f32) -> f32 {
    4.0 + items.iter().map(|s| pill_w(ui, s, f) + 2.0).sum::<f32>()
}

/// Choices in one pill in `r` (at least as wide as [`pills_w`]), each as wide as its name and an even share of the
/// rest, the picked one (`cur`) raised: on the footage (`over`) on its scrim, else on the surface with a line;
/// `tips[i]` on hover; `can[i]` false: dimmed, not clicked (none given: all can be). The one clicked.
#[allow(clippy::too_many_arguments)]
pub fn pills(
    ui: &mut Ui,
    r: Rect,
    id: &str,
    items: &[&str],
    cur: Option<usize>,
    over: bool,
    tips: &[&str],
    can: &[bool],
    f: f32,
) -> Option<usize> {
    match over {
        true => ui.painter().rect_filled(r, 9.0, SCRIM),
        false => ui
            .painter()
            .rect(r, 9.0, SURFACE, (1.0, LINE), egui::StrokeKind::Inside),
    };
    let (mut x, mut hit) = (r.left() + 3.0, None);
    let more = ((r.width() - pills_w(ui, items, f)) / items.len() as f32).max(0.0);
    for (i, s) in items.iter().map(|s| t(s)).enumerate() {
        let w = pill_w(ui, s, f) + more;
        let c = Rect::from_min_size(pos2(x, r.top() + 3.0), vec2(w, r.height() - 6.0));
        x += w + 2.0;
        let (on, ok) = (cur == Some(i), can.get(i).copied().unwrap_or(true));
        let sense = if ok { Sense::click() } else { Sense::hover() };
        let mut res = ui.interact(c, ui.make_persistent_id((id, i)), sense);
        res.widget_info(|| WidgetInfo::selected(Role::RadioButton, ok, on, s));
        let hot = ok && (res.hovered() || res.has_focus());
        let p = ui.painter();
        if on || hot {
            p.rect_filled(c, 6.0, if on { LINE } else { RAISED });
        }
        let fg = match (on || hot, over) {
            _ if !ok => QUIET,
            (true, _) => TEXT,
            (_, true) => Color32::from_rgb(0xC4, 0xC9, 0xD0),
            _ => SECOND,
        };
        p.text(c.center(), Align2::CENTER_CENTER, s, medium(f), fg);
        if let Some(tip) = tips.get(i).filter(|t| !t.is_empty()) {
            res = res.on_hover_text(t(tip));
        }
        if ok
            && res
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            hit = Some(i);
        }
    }
    hit
}

/// The width of an [`over`] button of `s`.
fn over_w(ui: &Ui, s: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(t(s).into(), medium(12.0), TEXT)
        .size()
        .x
        + 24.0
}

/// The Dewarp button's width ([`viewer::dewarp`]).
fn dewarp_w(ui: &Ui) -> f32 {
    ui.painter()
        .layout_no_wrap(t("Dewarp").into(), semibold(13.0), TEXT)
        .size()
        .x
        + 51.0
}

/// A button on the footage in `r`, on its scrim: `s` bright while `on`.
fn over(ui: &mut Ui, r: Rect, s: &str, on: bool, tip: &str) -> Response {
    let res = ui.interact(r, ui.make_persistent_id(("over", s)), Sense::click());
    let (s, tip) = (t(s), t(tip));
    res.widget_info(|| WidgetInfo::selected(Role::Button, true, on, s));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    p.rect_filled(r, 8.0, if hot { RAISED } else { SCRIM });
    let fg = if on || hot {
        TEXT
    } else {
        Color32::from_rgb(0xC4, 0xC9, 0xD0)
    };
    p.text(r.center(), Align2::CENTER_CENTER, s, medium(12.0), fg);
    res.on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The shutter button, `d` across: a ring around a red disc (a recording to start), a red square (one to stop), a
/// white disc (a photo) or the self-timer's seconds (`timer`); greyed when it can't be used.
fn disc(
    ui: &mut Ui,
    d: f32,
    shot: Shot,
    run: bool,
    timer: Option<u64>,
    can: bool,
    s: &str,
) -> Response {
    let (r, res) = ui.allocate_exact_size(
        vec2(d, d),
        if can { Sense::click() } else { Sense::hover() },
    );
    res.widget_info(|| WidgetInfo::labeled(Role::Button, can, s));
    let hot = can && (res.hovered() || res.has_focus());
    let (p, c, a) = (ui.painter(), r.center(), if can { 1.0 } else { 0.4 });
    p.circle_stroke(c, d / 2.0 - 1.5, (3.0, TEXT.gamma_multiply(a)));
    let fill = |x: Color32| match hot {
        true => x.gamma_multiply(0.85),
        false => x.gamma_multiply(a),
    };
    let k = d * 23.0 / 64.0;
    match (shot, run, timer) {
        (_, _, Some(t)) => {
            p.text(
                c,
                Align2::CENTER_CENTER,
                t.to_string(),
                semibold(d * 0.4),
                AMBER,
            );
        }
        (Shot::None, ..) => drop(p.circle_filled(c, k, OFF)),
        (Shot::Photo(_), ..) => drop(p.circle_filled(c, k, fill(TEXT))),
        (_, true, _) => {
            let sq = Rect::from_center_size(c, vec2(d * 0.375, d * 0.375));
            p.rect_filled(sq, 5.0, fill(RECORD));
        }
        _ => drop(p.circle_filled(c, k, fill(RECORD))),
    }
    match can {
        true => res.on_hover_cursor(egui::CursorIcon::PointingHand),
        false => res,
    }
}

/// `2:00 h`: a time left, s.
fn hm(s: u32) -> String {
    format!("{}:{:02} h", s / 3600, s / 60 % 60)
}

/// `0:42`, `1:02:03`: a running time, s.
fn clock(s: u64) -> String {
    camera::dur(s * 1000)
}

/// The shutter's label and the line under it in mode `m`: `run`, the camera captures, for this many s; `timer`, the
/// self-timer's seconds left; `left`, the photos and the seconds of video that fit.
fn words(m: &str, run: Option<u64>, timer: Option<u64>, left: (u32, u32)) -> (String, String) {
    use pb::LapseMode as L;
    let shot = conf::shot(m);
    let fit = match (shot, left) {
        (Shot::Photo(_) | Shot::Lapse(L::Interval | L::Starlapse), (n, _)) if n > 0 => {
            tr!(" · {n} photos fit", n)
        }
        (Shot::Rec(_) | Shot::Lapse(L::Video), (_, s)) if s > 0 => {
            tr!(" · {left} fit at this resolution", left = hm(s))
        }
        _ => String::new(),
    };
    let what = t(match shot {
        Shot::Lapse(L::Interval) => "interval",
        Shot::Lapse(L::Starlapse) => "starlapse",
        Shot::Lapse(_) => "timelapse",
        _ => "recording",
    });
    match (shot, run, timer) {
        (_, _, Some(s)) => (
            t("Cancel self-timer").into(),
            tr!("Photo in {s} s · Space bar", s),
        ),
        (Shot::None, ..) => (
            t("Streamed by this app").into(),
            t("Stream, on the rail, sends it").into(),
        ),
        (Shot::Photo(_), ..) => (t("Take photo").into(), tr!("Space bar{fit}", fit)),
        (_, Some(s), _) => (
            tr!("Stop {what}", what),
            tr!("{t} · Space bar", t = clock(s)),
        ),
        _ => (tr!("Start {what}", what), tr!("Space bar{fit}", fit)),
    }
}

/// A `/CONF` value as the panel shows it: [`show`]'s words with a capital (ISO in capitals).
fn shown(sl: Slot, v: &str) -> String {
    let s = show(sl, v).replace("iso", "ISO");
    let mut c = s.chars();
    let s = match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => s,
    };
    t(&s).into()
}

/// How many mode cards show in rows of `cols` with `room` points for them: two rows, one when two don't fit, `total`
/// at most.
fn fits(room: f32, cols: usize, total: usize) -> usize {
    let [h, gap] = CARD;
    let rows = ((room + gap) / (h + gap)).floor().clamp(1.0, 2.0) as usize;
    (rows * cols).min(total)
}

/// The modes the cards show, `n` of `all` (the camera's order): the design's four first, then the others in that
/// order; the current mode `m` in place of the last when it is not among them.
fn pick<'a>(all: &'a [String], m: &str, n: usize) -> Vec<&'a str> {
    let first = FIRST.iter().filter_map(|f| all.iter().find(|x| x == f));
    let rest = all.iter().filter(|x| !FIRST.contains(&x.as_str()));
    let mut v: Vec<&str> = first.chain(rest).take(n).map(String::as_str).collect();
    if let Some(c) = all.iter().find(|x| *x == m)
        && !v.contains(&m)
        && let Some(l) = v.last_mut()
    {
        *l = c
    }
    v
}

/// Modes as the cards show them, in groups by name: mode, name, whether the switch to it ran on an X5.
type Cards = Vec<(&'static str, Vec<(String, String, bool)>)>;

/// The block's modes as the cards show them, grouped photo, video, live.
fn cards(b: &conf::Block) -> Cards {
    [("Photo", &b.photo), ("Video", &b.video), ("Live", &b.live)]
        .into_iter()
        .filter(|g| !g.1.is_empty())
        .map(|(h, l)| {
            let c = l.iter().map(|m| {
                (
                    m.clone(),
                    t(conf::label(m)).to_owned(),
                    SWITCHED.contains(&m.as_str()),
                )
            });
            (h, c.collect())
        })
        .collect()
}

/// A setting of the mode as the panel shows it: the `/CONF` key, slot, label, the values allowed now, the current one;
/// `wired`: the app writes it; `ok`: its write ran on an X5.
#[derive(Debug)]
struct Row {
    k: String,
    sl: Slot,
    label: &'static str,
    al: Vec<String>,
    cur: Option<String>,
    wired: bool,
    ok: bool,
}

/// A mode's settings: the panel's rows and More settings', the self-timer, the `/CONF` keys this app doesn't know with
/// their values.
type Rows = ([Vec<Row>; 2], Option<Row>, Vec<(String, String)>);

/// The settings of mode `md` (`m`) with values allowed now, in the app's order: the panel's rows ([`MAIN`]) and the
/// rest (More settings); the self-timer (the shutter's); the mode's `/CONF` keys this app doesn't know, with their
/// values allowed now.
fn rows(s: &St, md: &conf::Mode, m: &str) -> Rows {
    let cur = |k: &str| s.cur(md, k);
    let (mut sets, mut timer) = ([vec![], vec![]], None);
    for (k, sl, label) in conf::KEYS {
        let Some(key) = md.keys.iter().find(|x| x.name == k) else {
            continue;
        };
        let al = key.allowed(&cur).to_vec();
        if al.is_empty() {
            continue;
        }
        // a single value allowed is the one the camera uses now (e.g. ISO Auto with HDR on), whatever manual value it
        // keeps for later
        let c = match &al[..] {
            [v] => Some(v.clone()),
            _ => cur(k),
        };
        let ok = CHECKED.contains(&(m, k));
        let r = Row {
            k: k.into(),
            sl,
            label,
            al,
            cur: c,
            wired: conf::wired(sl),
            ok,
        };
        match sl {
            Slot::Timer => timer = Some(r),
            sl => sets[!MAIN.contains(&sl) as usize].push(r),
        }
    }
    let other = (md.keys.iter())
        .filter(|k| conf::slot(&k.name).is_none() && !k.all().is_empty())
        .map(|k| (k.name.clone(), k.allowed(&cur).join(", ")))
        .collect();
    (sets, timer, other)
}

/// What the shutter does as its words say ([`words`]): cancel the self-timer (`timer` runs), take a photo, stop or
/// start what the mode records (`run`: it records); none in a live mode.
fn face(shot: Shot, run: bool, timer: bool) -> Option<crate::menu::Shutter> {
    use crate::menu::{Run, Shutter};
    use pb::LapseMode as L;
    let what = match shot {
        Shot::Lapse(L::Interval) => Run::Interval,
        Shot::Lapse(L::Starlapse) => Run::Star,
        Shot::Lapse(_) => Run::Lapse,
        _ => Run::Rec,
    };
    Some(match shot {
        _ if timer => Shutter::Cancel,
        Shot::None => return None,
        Shot::Photo(_) => Shutter::Photo,
        _ if run => Shutter::Stop(what),
        _ => Shutter::Start(what),
    })
}

/// Whether the menus' shutter press for `want` (the state their item showed) presses the shutter that does `now`
/// (`menu::Shutter::code`): only if it is usable (`can`) and still does that (a recording that stopped by itself
/// starts no new one from a Stop Recording seen before).
pub fn menu_press(want: u8, now: u8, can: bool) -> bool {
    can && now != 0 && now == want
}

/// What the shutter sends in a mode whose shutter does `shot`, the camera capturing (`run`) or not as the screen shows
/// it: a photo, or the start or stop its button says (the worker sends nothing when the camera is not as shown).
fn press(shot: Shot, run: bool) -> Option<Cmd> {
    match shot {
        Shot::Photo(_) => Some(Cmd::Shoot),
        Shot::Rec(_) | Shot::Lapse(_) if run => Some(Cmd::Stop),
        Shot::Rec(_) | Shot::Lapse(_) => Some(Cmd::Start),
        Shot::None => None,
    }
}

impl Drop for Capture {
    /// The notes stop, the preview goes, then the worker (its field's drop: a quit and a join).
    fn drop(&mut self) {
        self.tap.lock().unwrap().notes = None;
        self.feed = None;
    }
}

/// `X5DESK_TEST`'s `webcam=<file>` / `webcam`.
pub fn webcam_input(v: &str) -> webcam::Input {
    match v {
        "" | "2880" => webcam::Input::Uvc(2880, 1440),
        "1920" => webcam::Input::Uvc(1920, 1080),
        f => webcam::Input::File(PathBuf::from(f)),
    }
}

#[cfg(test)]
pub(crate) mod tests;

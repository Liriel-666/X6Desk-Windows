//! Library: the browser of the recordings and photos on this computer, the camera and a card (`browse`), and the open
//! item: local files opened from the browser, the dialog, drag and drop or the command line; the recent list (config
//! dir; an entry whose file is not there, such as one on a card that is not mounted, is greyed out until it is back);
//! pairing of a recording's files by name (`cam::work`: lens files `_00_` / `_10_`, proxies `_01_` / `_11_`); the
//! player of the open work, shared with the live output thread, the viewer of the open photo, or of a plain video (an
//! export), shown in place of the browser with a way back to it. Export jobs start here: from the player or the photo
//! (its view), or from an item of the browser. The recordings and photos on this computer, the camera and a card can
//! be searched by what their pictures show, tagged and their near-duplicates marked (`find`).

use crate::{
    Test,
    album::Cache,
    camera::Cam,
    export::{Item, Spec, St},
    gyro,
    l10n::t,
    movie, photo,
    player::{self, Player},
    theme::btn,
    viewer,
};
pub use cam::work::{Work, key, pair};
use cam::work::{ext, name};
use eframe::{egui, egui_wgpu::RenderState};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use video::Gpu;

mod browse;
mod find;

pub use browse::Src;
pub(crate) use browse::{dated, hm2, long, stamp};

/// How often the lists' files are looked for.
const LOOK: Duration = Duration::from_secs(2);
/// How long the Grab still's confirmation shows, and its failure.
const SHOT: [Duration; 2] = [Duration::from_secs(4), Duration::from_secs(7)];

/// The last Grab still: its job, or why it did not queue; once over, until when its confirmation shows.
pub type Shot = (Result<Arc<Item>, String>, Option<Instant>);

/// Recently opened files, newest first, one path per line in `<config>/x5desk/recent`.
pub struct Recent {
    pub list: Vec<PathBuf>,
    file: Option<PathBuf>,
}

const RECENT: usize = 20;

impl Recent {
    pub fn load() -> Recent {
        Recent::at(
            crate::xdg("XDG_CONFIG_HOME", ".config").map(|d| d.join("x5desk").join("recent")),
        )
    }

    pub fn at(file: Option<PathBuf>) -> Recent {
        let list = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|s| {
                s.lines()
                    .filter(|l| !l.is_empty())
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        Recent { list, file }
    }

    pub fn add(&mut self, p: &Path) {
        self.list.retain(|q| q != p);
        self.list.insert(0, p.to_path_buf());
        self.list.truncate(RECENT);
        let Some(f) = &self.file else { return };
        let mut s = String::new();
        for p in &self.list {
            s += &p.to_string_lossy();
            s += "\n";
        }
        if let Err(e) = f
            .parent()
            .map_or(Ok(()), crate::private)
            .and_then(|_| std::fs::write(f, s))
        {
            eprintln!("{}: {e}", f.display());
        }
    }
}

pub struct Library {
    g: Arc<Gpu>,
    cx: stitch::Ctx,
    ctx: egui::Context,
    recent: Recent,
    /// downloaded recordings (from the camera screen), newest first, one file per work
    down: Vec<PathBuf>,
    /// files of the lists that are not there (on a card that is not mounted): greyed out until they are back; looked
    /// for off the UI thread with the browser's folders (a stat can hang on a card pulled without an unmount), the
    /// next look
    gone: HashSet<PathBuf>,
    look: Option<mpsc::Receiver<browse::Found>>,
    next: Instant,
    /// the browser
    br: browse::Browse,
    /// the open item shows (else the browser)
    pub viewing: bool,
    player: Option<Arc<Mutex<Player>>>,
    /// A recording opened off the UI thread; (requested path, recent-list path, result).
    opening: Option<(PathBuf, PathBuf, mpsc::Receiver<Result<Player, String>>)>,
    photo: Option<photo::Photo>,
    movie: Option<movie::Movie>,
    /// for the export: a source, and a frame grab of it (360 or the view) or None (the Export sheet)
    pub ask: Option<(Spec, Option<bool>)>,
    pub shot: Option<Shot>,
    /// test hook (`xgrab`): Grab still once the screenshot is otherwise ready ([`Library::xgrab`])
    grab: bool,
    /// for the editor: a recording to append to its timeline; one to make an auto edit of, with the player's
    /// stabilisation
    pub add: Option<PathBuf>,
    pub auto: Option<(PathBuf, (crate::gyro::Mode, f64))>,
    still: mpsc::Sender<player::Job>,
    gyro: mpsc::Sender<gyro::Req>,
    dlg: Option<mpsc::Receiver<Option<PathBuf>>>,
    pub err: Option<String>,
    test: Option<Test>,
    /// the search, made on first use (the search box or the tag filter); its cache dir (none in a test-hook run)
    find: Option<find::Find>,
    fdir: Option<PathBuf>,
    query: String,
    /// the tag filter, `find::TAGS`
    tag: Option<usize>,
}

impl Library {
    /// `still`: the app's RAFT worker (`player::still`); `thumbs`: the thumbnail cache.
    pub fn new(
        g: &Arc<Gpu>,
        cx: &stitch::Ctx,
        ctx: &egui::Context,
        still: mpsc::Sender<player::Job>,
        thumbs: Cache,
        test: Option<Test>,
    ) -> Library {
        // a test-hook run neither reads nor writes the user's list or search cache
        let (recent, fdir) = match test {
            Some(_) => (Recent::at(None), None),
            None => (
                Recent::load(),
                crate::xdg("XDG_CACHE_HOME", ".cache").map(|d| d.join("x5desk").join("search")),
            ),
        };
        let t = test.as_ref();
        let mut br = browse::Browse::new(ctx, thumbs, t.and_then(|t| t.lib).unwrap_or_default());
        br.pick = t.and_then(|t| t.pick.clone());
        let query = t.and_then(|t| t.find.clone()).unwrap_or_default();
        let tag = (t.and_then(|t| t.tag.as_deref()))
            .and_then(|n| find::TAGS.iter().position(|x| x.0 == n));
        let find =
            (!query.is_empty() || tag.is_some()).then(|| find::Find::new(g, cx, ctx, fdir.clone()));
        let grab = t.is_some_and(|t| t.xgrab);
        Library {
            g: g.clone(),
            cx: cx.clone(),
            ctx: ctx.clone(),
            recent,
            down: vec![],
            gone: HashSet::new(),
            look: None,
            next: Instant::now(),
            br,
            viewing: false,
            player: None,
            opening: None,
            photo: None,
            movie: None,
            ask: None,
            shot: None,
            grab,
            add: None,
            auto: None,
            still,
            gyro: gyro::worker(),
            dlg: None,
            err: None,
            test,
            find,
            fdir,
            query,
            tag,
        }
    }

    /// Opens `p` and shows it; the item open already shows as it was.
    pub fn open(&mut self, p: &Path) {
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let open = match (&self.player, &self.photo, &self.movie) {
            (Some(pl), ..) => {
                let w = &pl.lock().unwrap().work;
                w.main.contains(&p) || w.lrv.as_ref() == Some(&p)
            }
            (_, Some(ph), _) => ph.path == p,
            (.., Some(m)) => m.path == p,
            _ => false,
        };
        if open {
            self.viewing = true;
            return;
        }
        // Supersede any pending open and release the old decoders before allocating new ones.
        self.opening = None;
        (self.player, self.photo, self.movie) = (None, None, None);
        self.err = None;
        if photo::is(&p) {
            let t = self.test.take();
            let mut ph = photo::Photo::open(
                &self.g,
                &self.cx,
                &p,
                &self.ctx,
                t.as_ref().and_then(|t| t.eye()),
            );
            if let Some([y, x, f]) = t.and_then(|t| t.aim) {
                (ph.view.yaw, ph.view.pitch) = (y, x);
                ph.view.fov = if f.is_nan() { ph.view.fov } else { f };
            }
            self.photo = Some(ph);
            self.recent.add(&p);
            (self.err, self.viewing) = (None, true);
            return;
        }
        // no trailer: a plain video, e.g. one of our exports
        if ext(&p) == "mp4" && media::insv::Trailer::open(&p).is_err() {
            let t = self.test.take();
            match movie::Movie::open(
                &self.g,
                &self.cx,
                &p,
                &self.ctx,
                t.as_ref().and_then(|t| t.eye()),
            ) {
                Ok(mut m) => {
                    m.vol(t.as_ref().and_then(|t| t.vol).unwrap_or(1.0));
                    // the player's hook tokens
                    if let Some(t) = t {
                        if let Some(k) = t.seek {
                            m.seek(k)
                        }
                        if t.play {
                            m.play(true)
                        }
                    }
                    self.movie = Some(m);
                    self.recent.add(&p);
                    (self.err, self.viewing) = (None, true);
                }
                Err(e) => self.err = Some(format!("{}: {e}", p.display())),
            }
            return;
        }
        let w = pair(&p);
        // one entry per recording, whichever of its files was opened
        let r = w.main.first().or(w.lrv.as_ref()).unwrap_or(&p).clone();
        // Decoder discovery and the first decoded frame may take seconds (or fail).
        // Never run this work inside the immediate-mode UI callback.
        let (tx, rx) = mpsc::channel();
        let (g, cx, ctx, still, gyro, test) = (
            self.g.clone(), self.cx.clone(), self.ctx.clone(),
            self.still.clone(), self.gyro.clone(), self.test.take(),
        );
        let requested = p.clone();
        let wake = ctx.clone();
        thread::Builder::new().name("x5desk-open-video".into()).spawn(move || {
            let result = Player::open(&g, &cx, w, &ctx, &still, &gyro, test);
            let _ = tx.send(result);
            wake.request_repaint();
        }).map_err(|e| self.err = Some(format!("{}: could not start video opener: {e}", p.display()))).ok();
        if self.err.is_none() {
            self.opening = Some((requested, r, rx));
            self.viewing = false;
        }
    }

    /// A file the camera screen downloaded: its recording or the photo joins the downloaded list.
    pub fn downloaded(&mut self, p: &Path) {
        let w = match ext(p).as_str() {
            "insv" | "lrv" | "mp4" => pair(p),
            _ if photo::is(p) => Work {
                main: vec![p.to_path_buf()],
                lrv: None,
            },
            _ => return,
        };
        let Some(r) = w.main.first().or(w.lrv.as_ref()) else {
            return;
        };
        let k = key(name(r));
        self.down.retain(|q| key(name(q)) != k);
        self.down.insert(0, r.clone());
    }

    /// Every frame, whatever screen is shown: the clock, frame hand-over, finished dialogs, the lists' files and the
    /// browser's folders (`dirs`: the download and the export folder).
    pub fn tick(&mut self, dirs: [&Path; 2]) {
        if let Some((requested, recent, rx)) = self.opening.take() {
            match rx.try_recv() {
                Ok(Ok(player)) => {
                    self.recent.add(&recent);
                    self.player = Some(Arc::new(Mutex::new(player)));
                    self.viewing = true;
                    self.err = None;
                }
                Ok(Err(error)) => {
                    self.err = Some(format!("{}: {error}", requested.display()));
                    self.viewing = false;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.opening = Some((requested, recent, rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.err = Some(format!("{}: video opener stopped unexpectedly", requested.display()));
                    self.viewing = false;
                }
            }
        }
        if let Some(r) = &self.dlg
            && let Ok(p) = r.try_recv()
        {
            self.dlg = None;
            if let Some(p) = p {
                self.open(&p);
            }
        }
        if let Some(f) = self.look.as_ref().and_then(|r| r.try_recv().ok()) {
            let b = &mut self.br;
            if f.gone != self.gone || f.items != b.items || b.rev == 0 {
                b.rev += 1
            }
            (self.gone, b.items, b.facts, self.look) = (f.gone, f.items, Arc::new(f.facts), None);
        }
        let now = Instant::now();
        if self.look.is_none() && now >= self.next {
            let (tx, rx) = mpsc::channel();
            let (r, d) = (self.recent.list.clone(), self.down.clone());
            let dirs = dirs.map(Path::to_path_buf);
            let (old, ctx, off) = (
                self.br.facts.clone(),
                self.ctx.clone(),
                crate::camera::clock().2,
            );
            let (gone, items) = (self.gone.clone(), self.br.items.clone());
            thread::spawn(move || {
                let f = browse::look(&r, &d, &dirs, &old, off as i64);
                let new = f.gone != gone || f.items != items;
                if tx.send(f).is_ok() && new {
                    ctx.request_repaint()
                }
            });
            (self.look, self.next) = (Some(rx), now + LOOK);
        }
        if let Some(p) = &self.player {
            let mut p = p.lock().unwrap();
            p.tick(true);
            if std::mem::take(&mut p.auto)
                && let Some(f) = p.work.main.first()
            {
                self.auto = Some((f.clone(), p.stab()));
            }
        }
        if let Some(p) = &mut self.photo {
            p.tick();
        }
        if let Some(m) = &mut self.movie {
            m.tick(&self.ctx);
        }
    }

    /// Where the camera worker's thumbnails go for the picture search, once it is made.
    pub fn sink(&self) -> Option<mpsc::Sender<(String, crate::camera::Px)>> {
        Some(self.find.as_ref()?.tap.clone())
    }

    /// The open work or photo as an export takes it (None: nothing open, or a proxy without its main file).
    pub fn spec(&self) -> Option<Spec> {
        match (&self.player, &self.photo) {
            (Some(p), _) => p.lock().unwrap().spec(),
            (_, Some(p)) => Some(p.spec()),
            _ => None,
        }
    }

    /// The videos of the recent and downloaded lists that are there (the editor's media), one per recording.
    pub fn videos(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = vec![];
        for p in self.down.iter().chain(&self.recent.list) {
            if matches!(ext(p).as_str(), "insv" | "lrv" | "mp4")
                && !self.gone.contains(p)
                && !v.iter().any(|q| key(name(q)) == key(name(p)))
            {
                v.push(p.clone());
            }
        }
        v
    }

    /// The open player's tracking run.
    pub fn track(&self) -> Option<Arc<crate::ai::Track>> {
        self.player.as_ref()?.lock().unwrap().trk.clone()
    }

    /// The open player's auto framing run.
    pub fn framing(&self) -> Option<Arc<crate::ai::Track>> {
        self.player.as_ref()?.lock().unwrap().frm.clone()
    }

    /// Test hook (`xgrab`), once the screenshot is otherwise ready: the player's Grab still, as shown, its
    /// confirmation for the screenshot (a few seconds); true when pressed.
    pub fn xgrab(&mut self) -> bool {
        let Some(s) = self.spec().filter(|_| self.grab && self.player.is_some()) else {
            return false;
        };
        let pano = s.view.mode == stitch::Mode::Equirect;
        (self.ask, self.grab) = (Some((s, Some(pano))), false);
        true
    }

    /// The open player, for the live outputs.
    pub fn source(&self) -> Option<crate::live::Src> {
        self.player.clone().map(|p| p as _)
    }

    /// The open player, for the Stream place's view of it.
    pub fn player(&self) -> Option<Arc<Mutex<Player>>> {
        self.player.clone()
    }

    /// Done with what the test hook asked for (`stats=`, `xgrab`'s still asked for), ready for a screenshot: the open
    /// item settled; the browser, if it showed, with its first look in, its thumbnails and its search done.
    pub fn idle(&self) -> bool {
        let b = &self.br;
        self.ask.is_none()
            && self.opening.is_none()
            && self
                .player
                .as_ref()
                .is_none_or(|p| p.lock().unwrap().idle())
            && self.photo.as_ref().is_none_or(|p| p.idle())
            && self.movie.as_ref().is_none_or(|m| m.idle())
            && (!b.shown || b.rev > 0 && !b.busy() && self.find.as_ref().is_none_or(|f| f.done()))
    }

    /// The browser, or the open item (`viewing`) with its bar: the way back, Export…, the grabs, its files. `cam`: the
    /// album's state and actions the browser shows.
    pub fn ui(&mut self, ui: &mut egui::Ui, rs: &RenderState, cam: &mut Cam) {
        cam.dialog(ui.ctx());
        // the next look for the lists' files and the folders, also while nothing else repaints
        ui.ctx().request_repaint_after(LOOK);
        self.br.shown = false;
        let open = self.player.is_some() || self.photo.is_some() || self.movie.is_some();
        if !(self.viewing && open) {
            self.viewing = false;
            if let Some((path, _, _)) = &self.opening {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Video wird geöffnet: {}", name(path)));
                });
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            if let Some(error) = &self.err {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            return self.browse(ui, cam);
        }
        // the item: its file (the browser's facts are by it), its files, length and picture, a video
        let (f, files, len, dim, video) = match (&self.player, &self.photo, &self.movie) {
            (Some(p), ..) => {
                let p = p.lock().unwrap();
                let w = &p.work;
                let mut s: Vec<&str> = w.main.iter().map(|p| name(p)).collect();
                s.extend(w.lrv.iter().map(|l| name(l)));
                let (len, dim) = p.facts();
                let f = w.main.first().or(w.lrv.as_ref()).cloned();
                (f, s.join(" + "), Some(len), Some(dim), true)
            }
            (_, Some(p), _) => (
                Some(p.path.clone()),
                name(&p.path).into(),
                None,
                p.dims(),
                false,
            ),
            (.., Some(m)) => {
                let (len, dim) = m.facts();
                (
                    Some(m.path.clone()),
                    name(&m.path).into(),
                    Some(len),
                    Some(dim),
                    true,
                )
            }
            _ => (None, String::new(), None, None, false),
        };
        let stem = (f.as_ref().and_then(|f| f.file_stem()))
            .map_or(String::new(), |s| s.to_string_lossy().into());
        let sub = f.map_or(String::new(), |f| self.about(&f, video, len, dim));
        // This is embedded inside the app's existing CentralPanel. Use a frame,
        // not another top-level egui Panel: nested panels can consume the parent
        // area's layout and leave the actual player with almost no height.
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(20, 12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if browse::back(ui) {
                        self.viewing = false;
                    }
                    let spec = self.spec();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.player.is_some() || self.photo.is_some() {
                            let x = btn(ui, Some(viewer::EXPORT), "Export…", true, false, None, spec.is_some())
                                .on_hover_text(t("Export settings for this file and view"))
                                .on_disabled_hover_text(t("The proxy alone does not export: open the main file"));
                            if x.clicked() {
                                self.ask = spec.clone().map(|s| (s, None));
                            }
                        }
                        if let Some(p) = &self.player {
                            let f = p.lock().unwrap().work.main.first().cloned();
                            if btn(ui, Some(viewer::ADD), "Add to edit", false, false, None, f.is_some())
                                .on_hover_text(t("Append it to the editor's timeline"))
                                .on_disabled_hover_text(t("The editor takes the main file, not the proxy alone"))
                                .clicked()
                            {
                                self.add = f;
                            }
                        }
                        // as shown: the view, or with the whole sphere showing the 360 frame
                        if let Some(s) = spec.filter(|s| !s.photo) {
                            let pano = s.view.mode == stitch::Mode::Equirect;
                            if btn(ui, Some(viewer::GRAB), "Grab still", false, false, None, true)
                                .on_hover_text(
                                    t("A JPEG of this frame as shown: the view, or with the whole sphere showing the \
                                     360 frame; night frames get noise reduction"),
                                )
                                .clicked()
                            {
                                self.ask = Some((s, Some(pano)));
                            }
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            browse::title(ui, &stem, &sub, &files)
                        });
                    });
                });
                if let Some(e) = &self.err {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
            });
        // The player owns its right and bottom panels. Do not wrap it in another CentralPanel:
        // the nested panel would cover the side column and give the picture the wrong available size.
        let pic = if let Some(p) = &self.player {
            Some(p.lock().unwrap().ui(ui, rs))
        } else if let Some(m) = &mut self.movie {
            // Movie lays out its own embedded picture, controls and inspector. It must
            // use the Library's existing central area, not create a nested CentralPanel.
            m.ui(ui, rs);
            None
        } else {
            // Photo still uses the shared viewer side/central panels.
            egui::CentralPanel::no_frame()
                .show(ui, |ui| {
                    if let Some(p) = &mut self.photo {
                        p.ui(ui, rs);
                    }
                    None
                })
                .inner
        };
        if let Some(r) = pic {
            self.toast(ui, r)
        }
    }

    /// The Grab still's confirmation over the player's picture `r` once the still is written (its name, Show in
    /// folder) or not (why, in the danger color), for a few seconds from when it shows and while the pointer is on it.
    fn toast(&mut self, ui: &mut egui::Ui, r: egui::Rect) {
        let Some((job, until)) = &mut self.shot else {
            return;
        };
        let (s, path) = match job {
            Ok(i) => match i.st() {
                St::Done(..) => (
                    tr!("Still saved: {name}", name = name(&i.path)),
                    Some(i.path.clone()),
                ),
                St::Failed(e) => (tr!("The still failed: {e}", e), None),
                St::Cancelled => return self.shot = None,
                _ => return,
            },
            Err(e) => (tr!("The still failed: {e}", e), None),
        };
        let now = Instant::now();
        let end = *until.get_or_insert(now + SHOT[path.is_none() as usize]);
        if now >= end {
            return self.shot = None;
        }
        let act = path.as_ref().map(|_| "Show in folder");
        let (res, show) = viewer::toast(ui, r, &s, act, path.is_none());
        if res.contains_pointer() {
            *until = Some(end.max(now + Duration::from_secs(1)));
        }
        if show
            && let Some(p) = path
            && let Err(e) = crate::export::reveal(&p)
        {
            self.err = Some(e)
        }
        ui.ctx().request_repaint_after(end - now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent() {
        // a directory of its own: a save makes the file's directory owner-only
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = d.join("recent");
        let mut r = Recent::at(Some(f.clone()));
        assert!(r.list.is_empty());
        for i in 0..25 {
            r.add(Path::new(&format!("/v/{i}.insv")));
        }
        r.add(Path::new("/v/10.insv"));
        let r2 = Recent::at(Some(f.clone()));
        assert_eq!(r2.list.len(), RECENT);
        assert_eq!(r2.list[0], Path::new("/v/10.insv"));
        assert_eq!(r2.list[1], Path::new("/v/24.insv"));
        assert_eq!(r2.list.iter().filter(|p| p.ends_with("10.insv")).count(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A renderer's state on the test's device, and a Library on it under the test hook, its camera a headless one
    /// (the test stands in for its worker).
    fn rig() -> (
        Arc<Gpu>,
        RenderState,
        Library,
        Cam,
        mpsc::Sender<crate::camera::Up>,
    ) {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let f = wgpu::TextureFormat::Bgra8Unorm;
        let rs = RenderState {
            adapter: g.adapter.clone(),
            available_adapters: vec![],
            instance: g.instance.clone(),
            device: g.device.clone(),
            queue: g.queue.clone(),
            target_format: f,
            renderer: Arc::new(egui::mutex::RwLock::new(eframe::egui_wgpu::Renderer::new(
                &g.device,
                f,
                Default::default(),
            ))),
        };
        let (still, _jobs) = mpsc::channel();
        let l = Library::new(&g, &cx, &ctx, still, Cache::at(None), Some(Test::default()));
        let q = Arc::new(Mutex::new(cam::dl::Queue::load(None)));
        let (c, up, _cmd) = Cam::headless(std::env::temp_dir().join("x5desk-none"), q);
        (g, rs, l, c, up)
    }

    /// One frame of the Library at 1280 × 800 at time `t` with events `ev`: its shapes and the AccessKit update.
    fn frame(
        l: &mut Library,
        c: &mut Cam,
        rs: &RenderState,
        t: f64,
        ev: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(t),
            events: ev,
            ..Default::default()
        };
        let ctx = l.ctx.clone();
        let mut o = ctx.run_ui(raw, |ui| l.ui(ui, rs, c));
        o.textures_delta.clear();
        o
    }

    /// A double click at `m`: the events of the frames it takes.
    fn double(m: egui::Pos2) -> [Vec<egui::Event>; 6] {
        let b = |pressed| egui::Event::PointerButton {
            pos: m,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        [
            vec![egui::Event::PointerMoved(m)],
            vec![b(true)],
            vec![b(false)],
            vec![b(true)],
            vec![b(false)],
            vec![],
        ]
    }

    /// A recent entry whose file went away (its card unmounted) is greyed out within a look or two and does not open
    /// (it opened into an error); it comes back with the file. One that is there opens on a double click: here into
    /// the error of a file that is no video, which shows the click got through.
    #[test]
    fn recent_gone() {
        let (_g, rs, mut l, mut c, _up) = rig();
        l.br.src = Src::Recent;
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (card, away) = (d.join("X5"), d.join("away"));
        let n = "VID_20260118_124432_00_659.mp4";
        let p = card.join("DCIM/Camera01").join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"no video").unwrap();
        l.recent.list = vec![p.clone()];
        let (dl, ex) = (d.join("dl"), d.join("ex"));
        let mut t = 0.0;
        // one frame with `ev`: the entry's middle and whether it is greyed out
        let mut step = |l: &mut Library, c: &mut Cam, ev: Vec<egui::Event>| {
            l.tick([&dl, &ex]);
            t += 0.05;
            let o = frame(l, c, &rs, t, ev);
            let u = o.platform_output.accesskit_update.expect("AccessKit is on");
            let (_, e) = (u.nodes.iter())
                .find(|(_, x)| x.role() == egui::Role::Button && x.label() == Some(n))?;
            let b = e.bounds().unwrap();
            let m = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
            Some((m, e.is_disabled()))
        };
        type Step<'a> =
            dyn FnMut(&mut Library, &mut Cam, Vec<egui::Event>) -> Option<(egui::Pos2, bool)> + 'a;
        // frames until the entry is greyed out or not, the last look in
        let until = |f: &mut Step, l: &mut Library, c: &mut Cam, off: bool| {
            let t0 = Instant::now();
            loop {
                if let Some((m, o)) = f(l, c, vec![])
                    && o == off
                    && l.look.is_none()
                {
                    return (m, t0.elapsed());
                }
                assert!(t0.elapsed() < 3 * LOOK, "still not {off}");
                thread::sleep(Duration::from_millis(20));
            }
        };
        let open = |f: &mut Step, l: &mut Library, c: &mut Cam, m: egui::Pos2| {
            for ev in double(m) {
                f(l, c, ev);
            }
        };
        let (m, _) = until(&mut step, &mut l, &mut c, false);
        open(&mut step, &mut l, &mut c, m);
        assert!(l.err.take().is_some_and(|e| e.contains(n)), "opened");
        std::fs::rename(&card, &away).unwrap();
        let (m, s) = until(&mut step, &mut l, &mut c, true);
        println!(
            "greyed out {:.0} ms after the card went",
            s.as_secs_f64() * 1e3
        );
        open(&mut step, &mut l, &mut c, m);
        assert!(l.err.is_none() && l.movie.is_none() && l.player.is_none());
        assert!(l.videos().is_empty());
        std::fs::rename(&away, &card).unwrap();
        let (_, s) = until(&mut step, &mut l, &mut c, false);
        println!("back {:.0} ms after the card", s.as_secs_f64() * 1e3);
        assert_eq!(l.videos(), [p]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The hook's pick of a tile below the fold: selected and scrolled into view.
    #[test]
    fn pick_reveals() {
        use crate::{
            album::{Item, Kind},
            camera::{Info, Up},
        };
        let (_g, rs, mut l, mut c, up) = rig();
        up.send(Up::Info(Info {
            src: Some("/nowhere".into()),
            ..Default::default()
        }))
        .unwrap();
        let items = (0..40u64)
            .map(|i| Item {
                key: format!("k{i}"),
                kind: Kind::Photo,
                uris: vec![format!(
                    "/DCIM/Camera01/IMG_20260118_1244{i:02}_00_{i:03}.jpg"
                )],
                date: 20260118124400 + i,
                ..Default::default()
            })
            .collect();
        up.send(Up::Album(items, Instant::now())).unwrap();
        c.tick();
        (l.br.src, l.br.pick) = (Src::Card, Some("_00_002.jpg".into()));
        let mut seen = None;
        for i in 0..40 {
            let o = frame(&mut l, &mut c, &rs, i as f64 * 0.05, vec![]);
            let u = o.platform_output.accesskit_update.expect("AccessKit is on");
            let n = "IMG_20260118_124402_00_002.jpg";
            seen = (u.nodes.iter())
                .find(|(_, x)| x.role() == egui::Role::Button && x.label() == Some(n))
                .and_then(|(_, x)| x.bounds());
            if !l.br.busy() {
                break;
            }
        }
        assert!(!l.br.busy(), "still busy");
        let b = seen.expect("the tile drawn");
        println!("picked tile at {b:?}");
        assert!(b.y0 >= 0.0 && b.y1 <= 800.0, "{b:?}");
    }

    /// The camera goes while the Library is not drawn (Settings open): its album empties, and the Library's next frame
    /// has no tiles of it. The details read the old tiles against the empty album before the grid made them again
    /// (index out of bounds).
    #[test]
    fn album_gone() {
        use crate::{
            album::{Item, Kind},
            camera::{Conn, Info, Up},
        };
        let (_g, rs, mut l, mut c, up) = rig();
        let on = Info {
            conn: Conn::On,
            ..Default::default()
        };
        up.send(Up::Info(on)).unwrap();
        let items = (0..3u64)
            .map(|i| Item {
                key: format!("k{i}"),
                kind: Kind::Photo,
                uris: vec![format!(
                    "/DCIM/Camera01/IMG_20260118_1244{i:02}_00_{i:03}.jpg"
                )],
                date: 20260118124400 + i,
                ..Default::default()
            })
            .collect();
        up.send(Up::Album(items, Instant::now())).unwrap();
        c.tick();
        l.br.src = Src::Album;
        let tile = |o: egui::FullOutput| {
            let u = o.platform_output.accesskit_update.expect("AccessKit is on");
            let n = "IMG_20260118_124402_00_002.jpg";
            (u.nodes.iter()).any(|(_, x)| x.role() == egui::Role::Button && x.label() == Some(n))
        };
        frame(&mut l, &mut c, &rs, 0.0, vec![]);
        assert!(
            tile(frame(&mut l, &mut c, &rs, 0.05, vec![])),
            "the tile drawn"
        );
        up.send(Up::Info(Info::default())).unwrap();
        c.tick();
        assert!(c.items().is_empty());
        assert!(
            !tile(frame(&mut l, &mut c, &rs, 0.1, vec![])),
            "the tile gone"
        );
    }

    /// A card's tiles in the browser: a flat photo's thumbnail (square, or wider than 2:1) keeps its aspect centred in
    /// the 2:1 box, a 360 one fills it; a double click opens a photo from the card as it does a video, in place of the
    /// browser; the way back shows the browser again.
    #[test]
    fn tiles() {
        use crate::{
            album::{Item, Kind},
            camera::{Info, Up},
        };
        let (_g, rs, mut l, mut c, up) = rig();
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-tiles-{}", std::process::id()));
        let card = d.join("X5");
        let it = |k: &str, kind, n: &str, date| Item {
            key: k.into(),
            kind,
            uris: vec![format!("/DCIM/Camera01/{n}")],
            date,
            ..Default::default()
        };
        let info = Info {
            src: Some(card.clone()),
            ..Default::default()
        };
        up.send(Up::Info(info)).unwrap();
        let items = vec![
            it("sq", Kind::Photo, "IMG_20260118_124432_00_659.jpg", 3),
            it("wide", Kind::Photo, "IMG_20260118_124433_00_660.jpg", 2),
            it("pano", Kind::Video, "VID_20260118_124434_00_661.insv", 1),
        ];
        up.send(Up::Album(items, Instant::now())).unwrap();
        for (k, w, h) in [("sq", 160, 160), ("wide", 320, 135), ("pano", 320, 160)] {
            let px = vec![200u8; (w * h * 4) as usize];
            up.send(Up::Thumb(k.into(), Some((w, h, px)))).unwrap();
        }
        c.tick();
        assert_eq!(c.items().len(), 3);
        fn meshes(s: &egui::Shape, v: &mut Vec<(egui::TextureId, egui::Rect)>) {
            match s {
                egui::Shape::Mesh(m) => v.push((
                    m.texture_id,
                    egui::Rect::from_points(&m.vertices.iter().map(|x| x.pos).collect::<Vec<_>>()),
                )),
                egui::Shape::Vec(x) => x.iter().for_each(|s| meshes(s, v)),
                _ => {}
            }
        }
        let mut t = 0.0;
        let mut step = |l: &mut Library, c: &mut Cam, ev: Vec<egui::Event>| {
            t += 0.05;
            frame(l, c, &rs, t, ev)
        };
        // the album's source shows the card as the Card source
        l.br.src = Src::Album;
        step(&mut l, &mut c, vec![]);
        assert_eq!(l.br.src, Src::Card);
        let o = step(&mut l, &mut c, vec![]);
        let mut m = vec![];
        o.shapes.iter().for_each(|x| meshes(&x.shape, &mut m));
        let at = |k: &str| {
            let id = c.thumb(k).flatten().expect(k).id();
            m.iter().find(|x| x.0 == id).expect(k).1
        };
        let (sq, wide, pano) = (at("sq"), at("wide"), at("pano"));
        println!("thumbnails drawn at: square {sq:?}, wide {wide:?}, 360 {pano:?}");
        // the box is the tile's width and half of it: the 360 one fills it
        let (tw, near) = (pano.width(), |a: f32, b: f32| (a - b).abs() < 0.5);
        assert!(tw > 150.0 && near(pano.height(), tw / 2.0), "{pano:?}");
        assert!(near(sq.width(), tw / 2.0) && near(sq.height(), tw / 2.0));
        assert!(near(wide.width(), tw) && near(wide.height(), tw * 135.0 / 320.0));
        // centred in a box of the same top as the 360 one's, newest first
        for r in [sq, wide] {
            assert!(near(r.center().y - pano.min.y, tw / 4.0), "{r:?}");
        }
        assert!(sq.center().x < wide.center().x && wide.center().x < pano.center().x);
        // double click on the square photo: opened from the card in place of the browser
        for ev in double(sq.center()) {
            step(&mut l, &mut c, ev);
        }
        let f = card.join("DCIM/Camera01/IMG_20260118_124432_00_659.jpg");
        assert_eq!(l.photo.as_ref().map(|p| &p.path), Some(&f));
        assert!(l.viewing);
        // the way back
        let o = step(&mut l, &mut c, vec![]);
        let u = o.platform_output.accesskit_update.expect("AccessKit is on");
        let (_, b) = (u.nodes.iter())
            .find(|(_, x)| x.role() == egui::Role::Button && x.label() == Some("Library"))
            .expect("the way back");
        let b = b.bounds().unwrap();
        let m = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
        for ev in double(m).into_iter().take(3) {
            step(&mut l, &mut c, ev);
        }
        assert!(
            !l.viewing && l.photo.is_some(),
            "the browser again, the photo still open"
        );
    }
}

//! Library: the browser of the recordings and photos on this computer, the camera and a card (`browse`), and the open
//! item: local files opened from the browser, the dialog, drag and drop or the command line; the recent list (config
//! dir; an entry whose file is not there, such as one on a card that is not mounted, is greyed out until it is back);
//! pairing of a recording's files by name (`cam::work`: lens files `_00_` / `_10_`, proxies `_01_` / `_11_`); the
//! player of the open work, shared with the live output thread, the viewer of the open photo, or of a plain video (an
//! export), shown in place of the browser with a way back to it. Export jobs start here: from the player or the photo
//! (its view), or from an item of the browser. The recordings and photos on this computer, the camera and a card can
//! be searched by what their pictures show, tagged and their near-duplicates marked (`find`). Agents open recordings in
//! the Viewer and drive its player through the window's host (`agent`): such a file is marked "Opened by an agent"
//! until the user opens another, and never joins the recents.

use crate::{
    Test,
    album::Cache,
    camera::Cam,
    export::{Item, Spec, St},
    gyro,
    l10n::t,
    movie, photo,
    player::{self, Player},
    theme::{AMBER, btn},
    viewer,
};
pub use cam::work::{Work, key, pair};
use cam::work::{ext, name};
use eframe::{egui, egui_wgpu::RenderState};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak, mpsc},
    thread,
    time::{Duration, Instant},
};
use video::Gpu;

pub mod agent;
mod browse;
mod find;

pub use browse::Src;
pub(crate) use browse::{dated, hm2, long, secs, stamp};

/// How often the lists' files are looked for.
const LOOK: Duration = Duration::from_secs(2);
/// How long the Grab still's confirmation shows, and its failure.
const SHOT: [Duration; 2] = [Duration::from_secs(4), Duration::from_secs(7)];
/// The Viewer's label on a file an agent opened.
const AGENT: &str = "Opened by an agent";

/// The last Grab still: its job, or why it did not queue; once over, until when its confirmation shows.
pub type Shot = (Result<Arc<Item>, String>, Option<Instant>);

/// Shown in place of a video closed for an export.
const PAUSED: &str = "Preview closed while the export runs; it opens again afterwards.";

/// Opened files, newest first, one path per line in a file: the recent list, and the same opens as the editor's media
/// ([`Recent::load`]).
pub struct Recent {
    pub list: Vec<PathBuf>,
    file: Option<PathBuf>,
}

const RECENT: usize = 20;

impl Recent {
    /// The recent list, `<config>/x5desk/recent`, and the editor's media, `media` beside it.
    pub fn load() -> [Recent; 2] {
        Recent::both(crate::xdg("XDG_CONFIG_HOME", ".config").map(|d| d.join("x5desk")))
    }

    /// [`Recent::load`]'s lists in directory `d`. The recents the media lack go in front of them, kept at once, before
    /// Clear Menu can take them: all of them on the first start with media of their own, later those an older X5Desk
    /// opened (it knows the recents only). Nothing cleared comes back so: Clear Menu empties the recents alone.
    fn both(d: Option<PathBuf>) -> [Recent; 2] {
        let [recent, mut media] =
            ["recent", "media"].map(|n| Recent::at(d.as_ref().map(|d| d.join(n))));
        let new = |p: &&PathBuf| !media.list.contains(p);
        let mut list: Vec<PathBuf> = recent.list.iter().filter(new).cloned().collect();
        if !list.is_empty() {
            list.append(&mut media.list);
            list.truncate(RECENT);
            media.list = list;
            media.save()
        }
        [recent, media]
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
        self.save()
    }

    /// The list emptied (the menus' Clear Menu), kept so.
    pub fn clear(&mut self) {
        self.list.clear();
        self.save()
    }

    /// The list into its file, if it has one.
    fn save(&self) {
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
    /// the same opens for the editor's media ([`Library::videos`]), which Clear Menu leaves alone
    media: Recent,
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
    /// Windows: a video export runs ([`Library::exporting`]), and the video to open again once it ends
    exporting: bool,
    resume: Option<PathBuf>,
    /// A recording opened off the UI thread; (requested path, recent-list path, result).
    opening: Option<(PathBuf, PathBuf, mpsc::Receiver<Result<Player, String>>)>,
    photo: Option<photo::Photo>,
    movie: Option<movie::Movie>,
    /// an agent opened the open item ([`Library::open_agent`]), and the Viewer said so in the last frame; what agents
    /// read of the open item (`agent::Viewer`)
    agent: bool,
    drew: bool,
    shown: agent::Slot,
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
    /// `still`: the app's RAFT worker (`player::still`); `thumbs`: the thumbnail cache; `shown`: where agents read
    /// what it shows (`agent::Viewer`).
    pub fn new(
        g: &Arc<Gpu>,
        cx: &stitch::Ctx,
        ctx: &egui::Context,
        still: mpsc::Sender<player::Job>,
        thumbs: Cache,
        test: Option<Test>,
        shown: agent::Slot,
    ) -> Library {
        // a test-hook run neither reads nor writes the user's lists or search cache
        let ([recent, media], fdir) = match test {
            Some(_) => (Recent::both(None), None),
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
            media,
            down: vec![],
            gone: HashSet::new(),
            look: None,
            next: Instant::now(),
            br,
            viewing: false,
            player: None,
            exporting: false,
            resume: None,
            opening: None,
            photo: None,
            movie: None,
            agent: false,
            drew: false,
            shown,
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

    /// The user opened `p`: the recent list gets it, the editor's media too.
    fn opened(&mut self, p: &Path) {
        self.recent.add(p);
        self.media.add(p)
    }

    /// Opens `p` and shows it, as the user opens it (the recents get it; an agent's mark goes); the item open already
    /// shows as it was, the user's now if an agent opened it.
    pub fn open(&mut self, p: &Path) {
        // plain on Windows: the viewer shows it to agents, who may give it back
        let p = mcp::paths::canonical(p).unwrap_or_else(|_| p.to_path_buf());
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
            if self.agent {
                // the user's open of the file an agent opened: theirs now, one entry per recording as below
                let w = pair(&p);
                let r = w.main.first().or(w.lrv.as_ref()).unwrap_or(&p);
                self.opened(r);
                self.shows(false);
            }
            self.viewing = true;
            return;
        }
        // Supersede any pending open and release the old decoders before allocating new ones.
        self.opening = None;
        (self.player, self.photo, self.movie) = (None, None, None);
        self.err = None;
        self.shows(false);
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
            self.opened(&p);
            (self.err, self.viewing) = (None, true);
            return;
        }
        if self.exporting && matches!(ext(&p).as_str(), "insv" | "lrv" | "mp4") {
            self.resume = Some(p);
            self.err = Some(PAUSED.into());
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
                    self.opened(&p);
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

    /// An agent's open (`open_file` through the window's host, `agent::Viewer`): recording `w`, exactly its files
    /// (paired by nothing again), in place of the open item, shown in the Viewer as an open shows it (the window's
    /// place stays: no tab switched, the window not raised), not added to the recents, marked "Opened by an agent"
    /// until the user opens a file (this one too). The test hook's tokens go to the first file opened, as with `open`.
    /// Err: why it did not open: refused with the open item kept when its trailer says so ([`Player::check`]); past
    /// that, the Library says so too, its old item gone as with `open`.
    pub fn open_agent(&mut self, w: Work) -> Result<(), String> {
        let first = (w.main.first().or(w.lrv.as_ref()).cloned()).ok_or(t("nothing to play"))?;
        Player::check(&w).map_err(|e| format!("{}: {e}", first.display()))?;
        (self.player, self.photo, self.movie) = (None, None, None);
        self.shows(false);
        let (g, cx, ctx) = (&self.g, &self.cx, &self.ctx);
        match Player::open(g, cx, w, ctx, &self.still, &self.gyro, self.test.take()) {
            Ok(pl) => {
                self.player = Some(Arc::new(Mutex::new(pl)));
                self.shows(true);
                (self.err, self.viewing) = (None, true);
                Ok(())
            }
            Err(e) => {
                let e = format!("{}: {e}", first.display());
                self.err = Some(e.clone());
                Err(e)
            }
        }
    }

    /// The open item as agents read it (`agent::Shown`), `agent`: whether an agent opened it.
    fn shows(&mut self, agent: bool) {
        self.agent = agent;
        let mut s = self
            .shown
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (s.player, s.by_agent) = (
            self.player.as_ref().map_or_else(Weak::new, Arc::downgrade),
            agent,
        );
    }

    /// The Grab still queued (or why not), its confirmation over the Viewer once over; agents' opens wait for it while
    /// the player it grabbed from shows.
    pub fn grabbing(&mut self, r: Result<Arc<Item>, String>) {
        let p = self.player.as_ref().map_or_else(Weak::new, Arc::downgrade);
        self.shown
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .grab = r.as_ref().ok().map(|i| (p, i.clone()));
        self.shot = Some((r, None));
    }

    /// The recent list (the test hook says it at the end).
    pub fn recents(&self) -> &[PathBuf] {
        &self.recent.list
    }

    /// The recent list's files, each with whether it is there, as the browser greys one that is not (the lists' last
    /// look): File › Open Recent's entries.
    pub fn recent_files(&self) -> impl Iterator<Item = (&Path, bool)> {
        (self.recent.list.iter()).map(|p| (p.as_path(), !self.gone.contains(p)))
    }

    /// The menus' Open Recent item that showed the file of `mark` (`menu::mark`): that file opened as the user opens
    /// it, wherever the list has it now, never another. Err: why nothing opened, `changed` once it left the list,
    /// `gone` while the last look finds it not there (the menu was drawn before that look: its stat could hang on a
    /// pulled card, as the browser's greyed tile takes no click either).
    pub fn open_recent(&mut self, mark: u64) -> Result<PathBuf, &'static str> {
        let p = (crate::menu::pick(&self.recent.list, mark).ok_or("changed")?).clone();
        if self.gone.contains(&p) {
            return Err("gone");
        }
        self.open(&p);
        Ok(p)
    }

    /// The menus' Clear Menu: the recent list emptied, its file too, and so the browser's Recent source; the editor's
    /// media stay ([`Library::videos`]).
    pub fn clear_recents(&mut self) {
        self.recent.clear()
    }

    /// The menus' Find…: the browser shows, its search field focused as it draws in this pass (in no later one: a
    /// command after it in the pass may show another place), which starts no search yet (the first word typed does).
    pub fn find(&mut self) {
        (self.viewing, self.br.focus) = (false, Some(self.ctx.cumulative_pass_nr()))
    }

    /// The open item's file while the Viewer shows it (a recording's first main file, else its proxy; the photo's, the
    /// movie's), as an open adds it to the recents; none while the browser shows (the test hook says it as it changes).
    pub fn showing(&self) -> Option<PathBuf> {
        match (&self.player, &self.photo, &self.movie) {
            _ if !self.viewing => None,
            (Some(p), ..) => {
                let w = &p.lock().unwrap().work;
                w.main.first().or(w.lrv.as_ref()).cloned()
            }
            (_, Some(p), _) => Some(p.path.clone()),
            (.., Some(m)) => Some(m.path.clone()),
            _ => None,
        }
    }

    /// The Viewer's label on a file an agent opened, as drawn in the last frame (the test hook says it).
    pub fn label(&self) -> Option<&'static str> {
        self.drew.then(|| t(AGENT))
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

    /// The downloaded list, newest first (the test hook says it at the end).
    pub fn downloads(&self) -> &[PathBuf] {
        &self.down
    }

    /// Every frame, whatever screen is shown: the clock, frame hand-over, finished dialogs, the lists' files and the
    /// browser's folders (`dirs`: the download and the export folder).
    /// Windows: a preview decoding beside a full-size export has exhausted memory and lost the graphics card, so the
    /// open video closes while a video export runs and opens again afterwards.
    pub fn exporting(&mut self, on: bool) {
        let on = on && cfg!(windows);
        self.exporting = on;
        if !on {
            if let Some(p) = self.resume.take() {
                if self.err.as_deref() == Some(PAUSED) {
                    self.err = None;
                }
                self.open(&p);
            }
            return;
        }
        let open = match (&self.player, &self.opening) {
            (Some(p), _) => {
                let p = p.lock().unwrap();
                p.work.main.first().or(p.work.lrv.as_ref()).cloned()
            }
            (_, Some((requested, ..))) => Some(requested.clone()),
            _ => None,
        };
        if open.is_some() || self.movie.is_some() {
            self.resume = open.or_else(|| self.recent.list.first().cloned());
            (self.player, self.opening, self.movie) = (None, None, None);
            self.shows(false);
            self.viewing = false;
            self.err = Some(PAUSED.into());
        }
    }

    pub fn tick(&mut self, dirs: [&Path; 2]) {
        let (viewing, playing, exporting) = (self.viewing, self.playing(), self.exporting);
        crate::memlog::watch(&self.g, || {
            format!("grew (viewer open {viewing}, playing {playing}, exporting {exporting})")
        });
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
            let m = self.media.list.clone();
            let dirs = dirs.map(Path::to_path_buf);
            let (old, ctx, off) = (
                self.br.facts.clone(),
                self.ctx.clone(),
                crate::camera::clock().2,
            );
            let (gone, items) = (self.gone.clone(), self.br.items.clone());
            thread::spawn(move || {
                let f = browse::look(&r, &d, &m, &dirs, &old, off as i64);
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

    /// The editor's media: the videos downloaded and those the user opened that are there, one per recording.
    pub fn videos(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = vec![];
        for p in self.down.iter().chain(&self.media.list) {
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

    /// What the Viewer shows (`View::None`: the browser shows), whether its item exports (as [`Library::spec`]: a
    /// photo, a player with its main file), whether its player has its main file (the editor takes only that): the
    /// menus' state.
    pub fn viewed(&self) -> (crate::menu::View, bool, bool) {
        use crate::menu::View;
        match (&self.player, &self.photo, &self.movie) {
            _ if !self.viewing => (View::None, false, false),
            (Some(p), ..) => {
                let main = !p.lock().unwrap().work.main.is_empty();
                (View::Player, main, main)
            }
            (_, Some(_), _) => (View::Photo, true, false),
            (.., Some(_)) => (View::Movie, false, false),
            _ => (View::None, false, false),
        }
    }

    /// The Viewer's player or movie plays.
    pub fn playing(&self) -> bool {
        match (&self.player, &self.movie) {
            (Some(p), _) => p.lock().unwrap().playing(),
            (_, Some(m)) => m.playing(),
            _ => false,
        }
    }

    /// While the Viewer shows a player or a movie: whether it plays, its frame (the one sought while a seek runs).
    pub fn at(&self) -> Option<(bool, usize)> {
        match (&self.player, &self.movie) {
            _ if !self.viewing => None,
            (Some(p), _) => {
                let p = p.lock().unwrap();
                Some((p.playing(), p.at()))
            }
            (_, Some(m)) => Some((m.playing(), m.at())),
            _ => None,
        }
    }

    /// Play or pause the Viewer's player or movie (the menus', as Space).
    pub fn play_pause(&mut self) {
        match (&self.player, &mut self.movie) {
            (Some(p), _) => {
                let mut p = p.lock().unwrap();
                match p.playing() {
                    true => p.pause(),
                    false => p.play(),
                }
            }
            (_, Some(m)) => m.play(!m.playing()),
            _ => {}
        }
    }

    /// The Viewer's player or movie a frame back or on (`d`), paused (as ← and →).
    pub fn step(&mut self, d: isize) {
        match (&self.player, &mut self.movie) {
            (Some(p), _) => p.lock().unwrap().step(d),
            (_, Some(m)) => m.step(d),
            _ => {}
        }
    }

    /// The Viewer's player a second back or on (`d`), as Shift with ← and →.
    pub fn hop(&mut self, d: f64) {
        if let Some(p) = &self.player {
            p.lock().unwrap().hop(d)
        }
    }

    /// Grab still, as the Viewer's button: a JPEG of the player's frame as shown (the 360 frame with the whole sphere
    /// showing), queued by the window (`ask`).
    pub fn grab_ask(&mut self) {
        if let Some(s) = self.spec().filter(|s| !s.photo && self.player.is_some()) {
            let pano = s.view.mode == stitch::Mode::Equirect;
            self.ask = Some((s, Some(pano)));
        }
    }

    /// Add to edit, as the Viewer's button: the player's main file for the editor's timeline (`add`).
    pub fn add_ask(&mut self) {
        if let Some(p) = &self.player {
            self.add = p.lock().unwrap().work.main.first().cloned()
        }
    }

    /// Auto edit, as the player's button: its main file with its stabilisation for an auto edit (`auto`).
    pub fn auto_ask(&mut self) {
        let a = self.player.as_ref().and_then(|p| {
            let p = p.lock().unwrap();
            Some((p.work.main.first()?.clone(), p.stab()))
        });
        if a.is_some() {
            self.auto = a
        }
    }

    /// The browser's picture search's words (the test hook says them as they change).
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Once the picture search is made (the search field or the tag filter used): whether it has done what it was
    /// asked, its tags and the words (the test hook says it as it changes: a window closed while it works waits for
    /// it).
    pub fn searched(&self) -> Option<bool> {
        self.find.as_ref().map(|f| f.done())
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

    /// The note on a card an agent opened, as the browser drew it last (the test hook says it).
    pub fn note(&self) -> Option<&str> {
        self.br
            .note
            .as_deref()
            .filter(|_| self.br.shown && !self.viewing)
    }

    /// The browser, or the open item (`viewing`) with its bar: the way back, Export…, the grabs, its files. `cam`: the
    /// album's state and actions the browser shows.
    pub fn ui(&mut self, ui: &mut egui::Ui, rs: &RenderState, cam: &mut Cam) {
        cam.dialog(ui.ctx());
        // the next look for the lists' files and the folders, also while nothing else repaints
        ui.ctx().request_repaint_after(LOOK);
        (self.br.shown, self.drew) = (false, false);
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
                                self.add_ask();
                            }
                        }
                        // as shown: the view, or with the whole sphere showing the 360 frame
                        if spec.as_ref().is_some_and(|s| !s.photo)
                            && btn(ui, Some(viewer::GRAB), "Grab still", false, false, None, true)
                                .on_hover_text(
                                    t("A JPEG of this frame as shown: the view, or with the whole sphere showing the \
                                     360 frame; night frames get noise reduction"),
                                )
                                .clicked()
                        {
                            self.grab_ask();
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            browse::title(ui, &stem, &sub, &files)
                        });
                    });
                });
                if let Some(e) = &self.err {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                // an agent's open, until the user opens another
                self.drew = self.agent && self.player.is_some();
                if self.drew {
                    let tip = "An agent opened this file through X5Desk's player tools; it is not in your recent files";
                    ui.label(egui::RichText::new(t(AGENT)).size(12.0).color(AMBER))
                        .on_hover_text(t(tip));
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
        // the menus' Clear Menu: kept so
        r.clear();
        assert!(r.list.is_empty() && Recent::at(Some(f.clone())).list.is_empty());
        r.add(Path::new("/v/1.insv"));
        assert_eq!(Recent::at(Some(f)).list, [Path::new("/v/1.insv")]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The editor's media beside the recent list: they take over the recents they lack at each start, kept at once, so
    /// a Clear Menu before the next open leaves them (all of them on the first start with media of their own; later an
    /// older X5Desk's opens, in front, 20 in all); with no recents none is written; under the hook neither has a file.
    #[test]
    fn media() {
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-media-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let none = Vec::<PathBuf>::new;
        let both = || Recent::both(Some(d.clone())).map(|r| r.list);
        assert_eq!(both(), [none(), none()]);
        assert!(!d.exists(), "nothing written");
        let v = |n: &[u32]| -> Vec<PathBuf> {
            n.iter().map(|n| format!("/v/{n}.insv").into()).collect()
        };
        let mut r = Recent::at(Some(d.join("recent")));
        v(&[1, 2]).iter().for_each(|p| r.add(p));
        assert_eq!(both(), [v(&[2, 1]), v(&[2, 1])], "the first start");
        r.clear();
        assert_eq!(both(), [none(), v(&[2, 1])], "cleared");
        // an older X5Desk's opens, into the recents alone; those there already stay where they are
        v(&[1, 3, 4]).iter().for_each(|p| r.add(p));
        assert_eq!(both(), [v(&[4, 3, 1]), v(&[4, 3, 2, 1])]);
        r.clear();
        assert_eq!(both(), [none(), v(&[4, 3, 2, 1])]);
        // a media file that could not be written
        r.add(&v(&[5])[0]);
        std::fs::write(d.join("media"), "").unwrap();
        assert_eq!(both(), [v(&[5]), v(&[5])]);
        let many: Vec<u32> = (10..10 + RECENT as u32).collect();
        v(&many).iter().for_each(|p| r.add(p));
        let [a, b] = both();
        assert!(b.len() == RECENT && a == b, "{b:?}");
        assert!(Recent::both(None).iter().all(|r| r.file.is_none()));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Clear Menu leaves the editor's media as they were: a recording opened is still among them, not while its file
    /// is gone (the Library's look finds that out for them too, though no recent entry asks), and again once back.
    #[test]
    fn clear_keeps_media() {
        let (_g, _rs, mut l, _c, _up) = rig();
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-clear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (p, away) = (d.join("VID_20260118_124432_00_659.mp4"), d.join("away"));
        std::fs::write(&p, b"no video").unwrap();
        l.opened(&p);
        assert_eq!(
            (l.recents(), l.videos()),
            (&[p.clone()][..], vec![p.clone()])
        );
        l.clear_recents();
        assert!(l.recents().is_empty() && l.recent_files().next().is_none());
        assert_eq!(l.videos(), [p.clone()]);
        let (dl, ex) = (d.join("dl"), d.join("ex"));
        let until = |l: &mut Library, want: &[PathBuf]| {
            let t0 = Instant::now();
            while l.videos() != want {
                assert!(t0.elapsed() < 3 * LOOK, "{:?}, not {want:?}", l.videos());
                l.tick([&dl, &ex]);
                thread::sleep(Duration::from_millis(20));
            }
        };
        std::fs::rename(&p, &away).unwrap();
        until(&mut l, &[]);
        std::fs::rename(&away, &p).unwrap();
        until(&mut l, &[p]);
        assert!(l.recents().is_empty() && l.br.items[2].is_empty());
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
        let shown = agent::Slot::default();
        let l = Library::new(
            &g,
            &cx,
            &ctx,
            still,
            Cache::at(None),
            Some(Test::default()),
            shown,
        );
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
        frame_at(l, c, rs, 1280.0, t, ev)
    }

    /// [`frame`] in a window `w` wide.
    fn frame_at(
        l: &mut Library,
        c: &mut Cam,
        rs: &RenderState,
        w: f32,
        t: f64,
        ev: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(w, 800.0),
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

    /// The menus' Open Recent item (`Library::open_recent`): the file it showed, by its mark, opened as the user opens
    /// it wherever the list has it as the item runs (another file opened since); nothing once it left the list, nor
    /// while the Library's last look finds it gone (the menu drawn before: no stat of it), the list and the Viewer as
    /// they were: never another file.
    #[test]
    fn open_recent() {
        let _e = crate::gpu::Engine::busy();
        let (_g, _rs, mut l, _c, _up) = rig();
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-open-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // as an open lists it: plain on Windows
        let d = mcp::paths::canonical(&d).unwrap();
        let [a, b, c] = ["a", "b", "c"].map(|n| d.join(format!("IMG_{n}.jpg")));
        for p in [&a, &b, &c] {
            std::fs::write(p, b"not decoded here").unwrap();
        }
        // the menu showed [a, b]; c opened since
        l.open(&b);
        l.open(&a);
        let m = crate::menu::mark;
        l.open(&c);
        assert_eq!(l.recents(), [c.clone(), a.clone(), b.clone()]);
        assert_eq!(l.media.list, l.recent.list, "the editor's media too");
        assert_eq!(l.open_recent(m(&b)), Ok(b.clone()), "its second item's");
        assert_eq!(l.showing(), Some(b.clone()));
        assert_eq!(l.recents(), [b.clone(), c.clone(), a.clone()]);
        // a out of the list since
        l.recent.list.retain(|p| p != &a);
        assert_eq!(l.open_recent(m(&a)), Err("changed"));
        assert_eq!(l.showing(), Some(b.clone()));
        assert_eq!(l.recents(), [b.clone(), c.clone()]);
        // c found gone by the last look (its card pulled) since the menu was drawn; its file still here, so only that
        // look keeps it shut
        l.gone.insert(c.clone());
        assert_eq!(l.open_recent(m(&c)), Err("gone"));
        assert_eq!(l.showing(), Some(b.clone()));
        assert_eq!(l.recents(), [b.clone(), c.clone()]);
        drop(l);
        std::fs::remove_dir_all(&d).unwrap();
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
        l.opened(&p);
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

    /// The header's controls keep their places whatever it shows, the search field above all: nothing searched, a word
    /// typed, a tag, the longest and the shortest sort, the search's own; in a window with them on the title's row, at
    /// the width where they just fit beside it (the title cut there), and in one with a row of their own. The kinds
    /// leave their place empty while the search shows, for a screen reader too.
    #[test]
    fn head_still() {
        use crate::{
            album::Item,
            camera::{Conn, Info, Up},
        };
        use egui::{Color32, Role, Shape};
        let (_g, rs, mut l, mut c, up) = rig();
        // a camera's item, for the longest title while the search shows
        up.send(Up::Info(Info {
            conn: Conn::On,
            ..Default::default()
        }))
        .unwrap();
        let item = Item {
            key: "k".into(),
            uris: vec!["/DCIM/Camera01/IMG_20260118_124400_00_000.jpg".into()],
            date: 20260118124400,
            ..Default::default()
        };
        up.send(Up::Album(vec![item], Instant::now())).unwrap();
        c.tick();
        crate::theme::apply(&l.ctx);
        let mut t = 0.0;
        // the header's controls by role and name (the field and the sort by role, their text not theirs alone)
        let mut head = |l: &mut Library, w: f32, frames: u32| {
            let mut v = vec![];
            for _ in 0..frames {
                t += 0.05;
                let o = frame_at(l, &mut c, &rs, w, t, vec![]);
                let u = o.platform_output.accesskit_update.expect("AccessKit is on");
                v = (u.nodes.iter())
                    .filter(|(_, n)| {
                        [Role::TextInput, Role::ComboBox, Role::Button].contains(&n.role())
                    })
                    .filter_map(|(_, n)| {
                        let b = n.bounds().filter(|b| b.y1 < 120.0)?;
                        let name = match n.role() {
                            Role::Button => n.label()?.to_string(),
                            r => format!("{r:?}"),
                        };
                        Some((name, [b.x0, b.y0, b.x1, b.y1].map(|x| x.round() as i32)))
                    })
                    .collect::<Vec<_>>();
                v.sort();
            }
            v
        };
        // in place from the first frame on
        let v = head(&mut l, 1600.0, 1);
        assert_eq!(v.len(), 8, "{v:?}");
        assert_eq!(v, head(&mut l, 1600.0, 2));
        let kinds = ["All", "Videos", "Photos", "Favorites"];
        for w in [2560.0f32, 1600.0, 1220.0, 1219.0, 1100.0] {
            let mut first: Option<Vec<(String, [i32; 4])>> = None;
            for (q, tag, sort, best) in [
                ("", None, 0, true),
                ("w", None, 0, true),
                ("word", Some(8), 2, false),
                ("", Some(0), 4, false),
                ("", None, 2, true),
                ("", None, 4, true),
            ] {
                (l.query, l.tag) = (q.into(), tag);
                browse::sort(&mut l.br, sort, best);
                let v = head(&mut l, w, 3);
                let search = !q.is_empty() || tag.is_some();
                let n = v.iter().filter(|x| kinds.contains(&x.0.as_str())).count();
                assert_eq!(n, if search { 0 } else { 4 }, "{w} {q:?} {tag:?}: {v:?}");
                let mut v: Vec<_> = (v.into_iter())
                    .filter(|x| !kinds.contains(&x.0.as_str()) && x.0 != "Clear the search")
                    .collect();
                // the field gives the clear button its place at the right
                for x in v.iter_mut().filter(|x| x.0 == "TextInput") {
                    x.1[2] += if q.is_empty() { 0 } else { 24 };
                    assert!(x.1[0] > 0 && (x.1[2] as f32) < w, "{w}: {x:?}");
                }
                assert_eq!(v.len(), 4, "{v:?}");
                let f = first.get_or_insert_with(|| v.clone());
                assert_eq!(&v, f, "{w} {q:?} {tag:?} {sort} {best}");
            }
        }
        // the menus' Find… (`Library::find`): the field focused, nothing moved, no search made (the first word typed
        // makes it); in its pass alone: one whose pass leaves the browser undrawn focuses nothing at a later visit
        (l.query, l.tag) = (String::new(), None);
        browse::sort(&mut l.br, 0, true);
        let v = head(&mut l, 1600.0, 3);
        assert!(!l.ctx.text_edit_focused());
        l.find();
        assert_eq!(head(&mut l, 1600.0, 3), v, "Find…'s focus");
        assert!(l.ctx.text_edit_focused(), "Find…'s focus");
        assert!(l.searched().is_none(), "no search made");
        l.find();
        // a pass of another place's
        let _ = l.ctx.clone().run_ui(Default::default(), |_| {});
        assert_eq!(head(&mut l, 1600.0, 3), v);
        assert!(!l.ctx.text_edit_focused(), "a later visit");
        // nor for a frame while it is typed in: the controls' width, which places them, in each (the row alone: the
        // header would start the search, its model with it). The field's text stands at the tag's height, its hint too,
        // and nothing is drawn where the kinds were
        (l.query, l.tag) = (String::new(), None);
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let at = egui::pos2(60.0, 20.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let back = egui::Event::Key {
            key: egui::Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        let text = |s: &str| egui::Event::Text(s.into());
        let row = |l: &mut Library, ev: Vec<egui::Event>| {
            let (mut width, n) = (0.0, l.query.len());
            let raw = egui::RawInput {
                focused: true,
                events: ev,
                ..Default::default()
            };
            let mut o = ctx.run_ui(raw, |ui| {
                width = ui.horizontal(|ui| l.controls(ui)).response.rect.width()
            });
            o.textures_delta.clear();
            let shapes: Vec<Shape> = o.shapes.into_iter().map(|s| s.shape).collect();
            (width, n, l.query.len(), shapes)
        };
        // where a text is drawn
        let text_at = |v: &[Shape], s: &str| {
            v.iter().find_map(|x| match x {
                Shape::Text(x) if x.galley.text() == s => Some(x.pos),
                _ => None,
            })
        };
        row(&mut l, vec![]);
        let (w, _, _, v) = row(&mut l, vec![egui::Event::PointerMoved(at)]);
        let videos = text_at(&v, "Videos").unwrap() + egui::vec2(4.0, 4.0);
        // the boxes drawn under that point
        let under = |v: &[Shape]| {
            v.iter()
                .filter(|x| match x {
                    Shape::Rect(r) => {
                        r.rect.contains(videos)
                            && (r.fill != Color32::TRANSPARENT
                                || r.stroke.width > 0.0 && r.stroke.color != Color32::TRANSPARENT)
                    }
                    _ => false,
                })
                .count()
        };
        assert_eq!(under(&v), 1);
        let mut typed = vec![];
        for ev in [
            vec![press(true)],
            vec![press(false)],
            vec![text("w")],
            vec![],
            vec![text("o")],
            vec![back.clone()],
            vec![back],
            vec![],
        ] {
            let (x, a, b, v) = row(&mut l, ev);
            assert_eq!(x, w, "{a} to {b} letters");
            typed.push(b);
            let hint = crate::l10n::t("Search pictures").to_string();
            let tag = text_at(&v, "Any tag").unwrap().y;
            // egui draws the first letter, and the hint once the last is gone, a frame later
            let shown = ["w", "wo", hint.as_str(), ""]
                .iter()
                .find_map(|s| text_at(&v, s));
            let y = shown.expect("the field's text").y;
            assert!(
                (y - tag).abs() <= 0.5,
                "{y} beside {tag}: {a} to {b} letters"
            );
            assert_eq!(under(&v), (a == 0) as usize, "{a} to {b} letters");
        }
        assert_eq!(typed, [0, 0, 1, 1, 2, 1, 0, 0]);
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
    /// browser; the way back shows the browser again. A card the camera worker showed by itself has no agent's note;
    /// one the window's host says an agent opened has it while the album shows that card.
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
            up.send(Up::Thumb(k.into(), Some((w, h, Arc::new(px)))))
                .unwrap();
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
        // the album's source shows the card as the Card source; one the camera worker showed by itself (no agent's
        // card_open, as the window's host says) has no note
        l.br.src = Src::Album;
        step(&mut l, &mut c, vec![]);
        assert_eq!(l.br.src, Src::Card);
        assert_eq!((l.note(), &c.agent_card), (None, &None));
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
        // the card an agent opened, as the window's host says: the note while the album shows that card, none for
        // another
        c.agent_card = Some(card.clone());
        step(&mut l, &mut c, vec![]);
        let n = l.note().map(String::from);
        assert_eq!(
            n.as_deref(),
            Some(
                format!(
                    "An agent opened card {} · Back to the camera",
                    card.display()
                )
                .as_str()
            )
        );
        c.agent_card = Some(d.join("other"));
        step(&mut l, &mut c, vec![]);
        assert_eq!(l.note(), None);
    }

    /// An agent's open (`open_agent`) as agents read the Library (`agent::Viewer` over its slot): a file whose trailer
    /// does not open is refused with the user's recording left open and no error shown; an open given up at its bound
    /// is never carried out by the window's pass that takes it later; a recording opens in its place through that pass,
    /// exactly the files given (its `.lrv` beside it not paired), marked, not in the recents; changing it asks for the
    /// window's pass (`Player::wake`: a request of the calling thread's); a change naming another file than the one
    /// shown is refused, nothing changed; its frame drawn and read back is the
    /// synthetic grey; a seek past the end shows the last frame; a zoom or a preset keeps a view following a subject,
    /// a yaw takes over from it; the GPU lock held past its bound reads as not settled for `settle` and fails `frame`
    /// (a lock of the Viewer's own in GATE's place: GATE held so long would stall the other tests' GPU work in this
    /// process, the live outputs' threads and gated decoders); an output streaming the Viewer refuses the changes under
    /// the player's lock, nothing changed; a tracking run or auto framing's analysis on it refuses an open in the
    /// window's pass until over; the user's own open of that same file makes it theirs (the mark gone, the recents get
    /// it); its Grab still running refuses an open, one of a recording no longer shown does not; a change on a player
    /// another open replaced since the call read it is refused, nothing changed; a recording's `.lrv` alone plays its
    /// proxy, its path as given; a photo the user opens is no recording for agents.
    #[test]
    fn agent_open() {
        use mcp::player::{Aim, Error, Player as _};
        let _e = crate::gpu::Engine::busy();
        let (_g, _rs, mut l, _c, _up) = rig();
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-agent-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // plain, as an agent gives it: `readable` refuses the verbatim form
        let d = PathBuf::from(mcp::paths::shown(&std::fs::canonicalize(&d).unwrap()));
        let (mine, theirs, proxy) = (
            d.join("VID_20260116_152935_00_603.insv"),
            d.join("VID_20260116_152936_00_604.insv"),
            d.join("LRV_20260116_152936_01_604.lrv"),
        );
        // 256², not 64²: NVIDIA's Windows driver fails the fourth frame of a 64² one (ERROR_INVALID_VIDEO_STD_PARAMETERS)
        for f in [&mine, &theirs, &proxy] {
            ::export::synth::insv(f, 30, 256).unwrap();
        }
        assert_eq!(
            pair(&theirs).lrv.as_ref(),
            Some(&proxy),
            "the user's open pairs it"
        );
        let bad = d.join("VID_20260116_152937_00_605.insv");
        std::fs::write(&bad, b"no trailer").unwrap();
        let pic = d.join("IMG_20260116_152938_00_606.jpg");
        std::fs::write(&pic, b"not decoded here").unwrap();
        l.open(&mine);
        assert!(l.player.is_some() && l.err.is_none(), "{:?}", l.err);
        let v = agent::Viewer::new(l.shown.clone(), || None);
        let shows = |v: &agent::Viewer| v.state().open.map(|o| (o.path, o.by_agent));
        assert_eq!(shows(&v), Some((mine.clone(), false)));
        // no trailer: refused, the user's recording as it was
        let w = |f: &Path| Work {
            main: vec![f.to_path_buf()],
            lrv: None,
        };
        let e = l.open_agent(w(&bad)).unwrap_err();
        assert!(e.contains("no Insta360 trailer"), "{e}");
        assert_eq!(
            (shows(&v), l.err.as_deref()),
            (Some((mine.clone(), false)), None)
        );
        // an open given up at its bound (`Late`): the window's pass that takes it afterwards never carries it out
        let pass = agent::Viewer::new(l.shown.clone(), || None);
        // a root is canonical (std's form, which on Windows is not the plain one the files are given in)
        let root = std::fs::canonicalize(&d).unwrap();
        pass.roots(move || Some(vec![root.clone()]));
        let zero = Duration::ZERO;
        let o = agent::Opening::new(w(&theirs));
        assert!(matches!(o.wait(zero, zero), Err(Error::Late(_))));
        pass.take(&o, &mut l);
        assert_eq!(
            shows(&v),
            Some((mine.clone(), false)),
            "given up: never opened"
        );
        // the agent's, as the window's pass carries it out: in place of it, exactly the files given (no proxy), marked,
        // not in the recents
        let o = agent::Opening::new(w(&theirs));
        pass.take(&o, &mut l);
        assert_eq!(o.wait(zero, zero), Ok(()));
        assert_eq!(shows(&v), Some((theirs.clone(), true)));
        let work = |l: &Library| l.player.as_ref().unwrap().lock().unwrap().work.clone();
        assert_eq!(work(&l), w(&theirs), "paired by nothing again");
        // synth's 30 frames at 29.97 fps
        let o = v.state().open.unwrap();
        let per = 1001.0 / 30000.0;
        let (n, len, fps) = (o.frames, o.duration_s, o.fps);
        assert!(!o.proxy && n == 30, "{o:?}");
        assert!(
            (len - 30.0 * per).abs() < 1e-6 && (fps - 1.0 / per).abs() < 1e-6,
            "{o:?}"
        );
        assert!(l.agent && l.viewing);
        assert_eq!(l.recents(), [mine.clone()]);
        assert_eq!(l.media.list, l.recent.list, "nor in the editor's media");
        // a change asks for the window's pass, from the calling thread
        let me = std::thread::current().id();
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let a = asked.clone();
        l.ctx.set_repaint_observer(move |i| {
            if std::thread::current().id() == me && i.delay.is_zero() {
                a.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
        let yaw = Aim {
            yaw: Some(90.0),
            ..Aim::default()
        };
        let changes: [(&str, &dyn Fn() -> Result<(), Error>); 3] = [
            ("view", &|| v.view(&theirs, &yaw)),
            ("seek", &|| v.seek(&theirs, 0.5)),
            ("pause", &|| v.pause(&theirs)),
        ];
        for (n, f) in changes {
            asked.store(0, std::sync::atomic::Ordering::Relaxed);
            f().unwrap();
            let k = asked.load(std::sync::atomic::Ordering::Relaxed);
            assert!(k > 0, "{n}: no pass asked for");
        }
        // a change naming another file than the one shown (mcp read it, then an open replaced it before the call read
        // the slot): refused under the player's lock, nothing changed
        let was = v.state().open;
        let another = || Err(Error::Failed(mcp::player::ANOTHER.into()));
        let turn = Aim {
            yaw: Some(200.0),
            ..Aim::default()
        };
        assert_eq!(v.seek(&mine, 0.9), another());
        assert_eq!(v.play(&mine), another());
        assert_eq!(v.pause(&mine), another());
        assert_eq!(v.view(&mine, &turn), another());
        assert_eq!(v.state().open, was, "theirs untouched");
        // its frame, drawn and read back once the player is let go: synth's grey, not a cleared texture
        let t0 = Instant::now();
        let f = loop {
            match v.frame(160) {
                Ok(f) => break f,
                Err(e) => assert!(t0.elapsed() < Duration::from_secs(30), "{e}"),
            }
            v.settle().unwrap();
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!((f.w, f.h, f.rgba.len()), (160, 90, 160 * 90 * 4));
        let rgb = (f.rgba.chunks(4)).map(|x| x[..3].iter().map(|&c| c as u64).sum::<u64>());
        let mean = rgb.sum::<u64>() / (160 * 90 * 3);
        assert!(mean > 16, "black: {mean}");
        // 0.5 s from the first frame: frame 15 (at 0.5005 s, within `clip::frame_at`'s 1 ms)
        assert_eq!((f.path, f.look.yaw, f.frame), (theirs.clone(), 90.0, 15));
        // by time from the first frame, as the seek bar: past the end the last frame
        let at = |v: &agent::Viewer| v.state().open.map(|o| o.frame);
        v.seek(&theirs, 100.0).unwrap();
        assert_eq!(at(&v), Some(29));
        v.seek(&theirs, 0.45).unwrap();
        assert_eq!(at(&v), Some(13));
        // a zoom or a preset keeps a view following a subject (tracking, auto framing); a yaw takes over, as a drag
        let p = l.player.clone().unwrap();
        {
            let mut g = p.lock().unwrap();
            (g.follow, g.framing) = (true, true);
        }
        let follows = || {
            let g = p.lock().unwrap();
            (g.follow, g.framing)
        };
        let aims = [
            Aim {
                fov: Some(80.0),
                ..Aim::default()
            },
            Aim {
                lens: Some(mcp::player::Lens::Narrow),
                ..Aim::default()
            },
        ];
        for a in aims {
            v.view(&theirs, &a).unwrap();
            assert_eq!(follows(), (true, true), "{a:?}: still following");
        }
        v.view(
            &theirs,
            &Aim {
                yaw: Some(10.0),
                ..Aim::default()
            },
        )
        .unwrap();
        assert_eq!(follows(), (false, false), "a yaw: taken over");
        drop(p);
        // the GPU lock held past the bound (a surface configure the window retries): not settled yet, no frame; the
        // Viewer's own lock in GATE's place, so that the other tests' GPU work goes on meanwhile
        static HOLD: std::sync::RwLock<()> = std::sync::RwLock::new(());
        let held = agent::Viewer::new(l.shown.clone(), || None).gated(&HOLD);
        {
            let _w = HOLD.write().unwrap();
            assert_eq!(held.settle(), Ok(false), "a GPU hold: a step not settled");
            let e = held.frame(160);
            let again =
                "X5Desk's window is setting up its picture again (its GPU surface); call again";
            assert_eq!(e, Err(Error::Failed(again.into())));
        }
        // an output streaming the Viewer: the changes refused under the player's lock, nothing changed
        let out = agent::Viewer::new(l.shown.clone(), || Some("RTMP".into()));
        let was = out.state().open;
        let busy = || {
            let s = "X5Desk's window is streaming this player; stop the output first (RTMP)";
            Err(Error::Busy(s.into()))
        };
        let turn = Aim {
            yaw: Some(200.0),
            ..Aim::default()
        };
        assert_eq!(out.seek(&theirs, 0.9), busy());
        assert_eq!(out.play(&theirs), busy());
        assert_eq!(out.pause(&theirs), busy());
        assert_eq!(out.view(&theirs, &turn), busy());
        assert_eq!(out.state().open, was);
        // a tracking run on it, then auto framing's analysis: an open refused in the window's pass until over
        let refused = |l: &mut Library, why: &str| {
            let o = agent::Opening::new(w(&mine));
            v.take(&o, l);
            let r = o.wait(Duration::ZERO, Duration::ZERO);
            assert!(
                matches!(&r, Err(Error::Busy(s)) if s.contains(why)),
                "{why}: {r:?}"
            );
        };
        {
            let p = l.player.clone().unwrap();
            let run = |auto| crate::ai::Track::new(theirs.clone(), (None, 0.5), 0, auto);
            let (trk, frm) = (run(false), run(true));
            p.lock().unwrap().trk = Some(trk.clone());
            assert_eq!(p.lock().unwrap().runs(), Some("subject tracking"));
            assert_eq!(v.state().running.as_deref(), Some("subject tracking"));
            refused(&mut l, "subject tracking");
            trk.ended(crate::ai::St::Done);
            p.lock().unwrap().frm = Some(frm.clone());
            assert_eq!(
                v.state().running.as_deref(),
                Some("auto framing's analysis")
            );
            refused(&mut l, "auto framing's analysis");
            frm.ended(crate::ai::St::Cancelled);
            let runs = p.lock().unwrap().runs();
            assert_eq!((runs, v.state().running), (None, None));
            let mut g = p.lock().unwrap();
            (g.trk, g.frm) = (None, None);
        }
        assert_eq!(shows(&v), Some((theirs.clone(), true)), "still the agent's");
        // the user opens that same file: theirs now
        l.open(&theirs);
        assert_eq!(shows(&v), Some((theirs.clone(), false)));
        assert!(!l.agent);
        assert_eq!(l.recents(), [theirs.clone(), mine.clone()]);
        assert_eq!(l.media.list, l.recent.list);
        // its Grab still while its job runs; once the user opened another recording, not the Viewer's
        let job = |s| Ok(Arc::new(Item::bare(s)));
        l.grabbing(job(crate::export::St::Cancelled));
        assert_eq!(v.state().running, None, "over");
        l.grabbing(job(crate::export::St::Queued));
        let grab = "a frame grab (Grab still)";
        assert_eq!(v.state().running.as_deref(), Some(grab));
        refused(&mut l, grab);
        // the user opens another: a change on the player read from the slot before (an agent's call meanwhile) is
        // refused, nothing changed
        let old = l.player.clone().unwrap();
        l.open(&mine);
        assert_eq!(shows(&v), Some((mine.clone(), false)));
        assert_eq!(v.state().running, None, "another recording's Grab still");
        let other = "X5Desk's Viewer shows another file now (the user or another agent opened it meanwhile): nothing \
                     changed; call again";
        let play = |p: &mut Player| p.play();
        assert_eq!(
            v.change_on(&old, &theirs, play),
            Err(Error::Failed(other.into()))
        );
        assert!(!old.lock().unwrap().shows().playing, "not played");
        // a recording's .lrv alone: its proxy plays, its path as given
        let lrv = Work {
            main: vec![],
            lrv: Some(proxy.clone()),
        };
        l.open_agent(lrv.clone()).unwrap();
        let o = v.state().open.unwrap();
        assert_eq!((o.path, o.proxy, o.by_agent), (proxy.clone(), true, true));
        assert_eq!(work(&l), lrv);
        // a photo: no recording for agents
        l.open(&pic);
        assert!(l.photo.is_some() && l.player.is_none());
        assert_eq!(v.state().open, None);
        assert_eq!(v.seek(&theirs, 1.0), Err(Error::Nothing));
        assert_eq!(v.frame(160), Err(Error::Nothing));
        assert_eq!(v.change_on(&old, &theirs, play), Err(Error::Nothing));
        drop((old, l));
        std::fs::remove_dir_all(&d).unwrap();
    }
}

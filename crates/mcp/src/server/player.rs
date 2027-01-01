//! The player tools (the `player` tier, M4b): x5desk's window's Viewer driven through its [`Player`], which only a host
//! of the window has (`Attach::player`); `call_tool` refuses them on any other host first ([`NO_WINDOW`], and
//! [`NO_PLAYER`] for a window that gives none). What keeps them off is decided here from the player's state (M4's R3):
//! every tool but `view_frame` while a running live output streams the Viewer ([`STREAMING`]), `open_file` while the
//! Viewer runs a Deep Track, auto framing or a frame grab on the file it shows, `play` while the window is not on
//! screen ([`HIDDEN`]); Pause refuses them all, as it refuses any new call (`call_tool`), and a call that changes the
//! player looks at Pause and the window's being shown again right before it is made. Every player call runs on a
//! blocking thread, its panic the call's failure, and is answered within a bound of its own ([`QUICK`], an open
//! [`OPENING`], a frame [`DRAW`], each step of a wait within the wait), whatever the window does: past it the tool
//! answers and the call ends unseen, so a call never holds the host (its camera's release, App Nap) longer than
//! [`WAIT_MAX`]; at most [`CALLS`] of them at once ([`Seat`]: a stuck player costs that many threads), a call waiting
//! for one [`SEAT`] at most and made only then, the rest of its bound its own (none queues to run later or starts at
//! its bound's end). `open_file` checks its path as `file_info` does (the read roots, the X5 extensions), the
//! recording's files too, hands the player exactly those files, and answers once the player settled (up to [`SETTLE`]),
//! from what the Viewer shows then only if that is its open's, and once opened never as a call not made; `view_frame`
//! waits up to [`STITCH`] for it to settle (the first RAFT stitch compiles GPU kernels), has the window draw the frame
//! shown at most [`PREVIEW`] px on its long side, and saves it as a JPEG in the agent folder (published without
//! replacing anything, numbered past names in use or being written), named and answered from what the draw says it is
//! of, with the file and the image as a done `render_still` is.
//! Frames are never blurred: the Viewer's privacy preview is the user's (GUI settings never set agents' defaults), so
//! their names carry no `_blur_` (M3's mark of an agent's own `blur`).

use super::*;
use crate::{
    player::{Aim, Error, Lens, Look, OPEN, Open, Player, St},
    render::panicked,
    server::render::{PREVIEW, fitted},
};
use cam::work::Work;
use std::io::Write;

/// What the player tools answer on a host with no window's player: every headless host.
pub(crate) const NO_WINDOW: &str =
    "needs x5desk's window: these drive its player; the user opens x5desk, then call again";

/// What they answer on a host of x5desk's window that gives agents no player.
pub(crate) const NO_PLAYER: &str =
    "x5desk's window hosts, but gives agents no player (a window without the player tools)";

/// What every player-changing tool answers while a running live output shows the Viewer.
pub(crate) const STREAMING: &str =
    "x5desk's window is streaming this player; stop the output first";

/// What `play` answers while the window is not shown (`Attach::shown`): AppKit and winit say so of a window that is
/// minimised, hidden, covered by others or on another Space (X11: obscured; Wayland: none of these), not of one on
/// screen.
pub(crate) const HIDDEN: &str = "x5desk's window is not on screen (minimised, hidden, covered or on another \
     Space): playing would only play sound; view_frame shows any frame";

/// What `view_frame` answers when the frame did not settle within [`STITCH`].
pub(crate) const STITCHING: &str =
    "still stitching (the first stitch compiles GPU kernels); call again";

/// `full`, or `test` in this crate's tests (their waits shortened).
const fn waits(full: Duration, test: Duration) -> Duration {
    if cfg!(test) { test } else { full }
}

/// How long `view_frame` waits for the frame to settle (RAFT compiles its kernels once: 9 to 17 s).
pub(crate) const STITCH_FULL: Duration = Duration::from_secs(30);
pub(crate) const STITCH: Duration = waits(STITCH_FULL, Duration::from_millis(1500));

/// How long `open_file` waits for the new player to settle before it answers anyway (its whole call within
/// [`WAIT_MAX`]: the tests check).
const SETTLE_FULL: Duration = Duration::from_secs(20);
const SETTLE: Duration = waits(SETTLE_FULL, Duration::from_millis(1500));

/// How long the host waits for an open: the app's own bound ([`OPEN`]) and a few seconds.
const OPENING_FULL: Duration = Duration::from_secs(OPEN.as_secs() + 5);
const OPENING: Duration = waits(OPENING_FULL, Duration::from_secs(1));

/// How long the host waits for any other player call (its state, a seek, play, pause, a view: the player's lock
/// only) before the tool answers [`busy`].
const QUICK_FULL: Duration = Duration::from_secs(2);
const QUICK: Duration = waits(QUICK_FULL, Duration::from_secs(1));

/// How long the host waits for the window to draw a frame.
const DRAW_FULL: Duration = Duration::from_secs(10);
const DRAW: Duration = waits(DRAW_FULL, Duration::from_secs(3));

/// How often a wait steps the player.
const STEP: Duration = Duration::from_millis(50);

/// How many player calls may be under way at once, those past their bound included (each keeps its blocking thread
/// until the app returns): a window whose player is stuck for good costs the host that many threads, and a call past
/// them waits for one to end ([`SEAT`]), never handed to the runtime's queue to run later.
pub(crate) const CALLS: usize = 4;

/// How long a player call waits for one of the [`CALLS`] at most (and half its bound at most): the rest of its bound
/// is the call's own, an open's [`OPEN`] and a few seconds; one that gets none by then is not made.
const SEAT_FULL: Duration = Duration::from_secs(1);
const SEAT: Duration = waits(SEAT_FULL, Duration::from_millis(500));

/// A stem's bytes at most in a frame's name.
const STEM: usize = 120;

/// `open_file` arguments.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct OpenArgs {
    /// absolute path of an X5 recording under the read roots (status lists them): its .insv, or the .lrv proxy alone
    path: String,
}

/// `seek` arguments.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SeekArgs {
    /// seconds from the recording's first frame (0 to its duration_s; past its end: the last frame)
    time_s: f64,
}

/// A view as agents name it: a lens preset of the Viewer, or the whole sphere.
#[derive(Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum ViewArg {
    TinyPlanet,
    Wide,
    Linear,
    Narrow,
    Equirect,
}

/// `set_view` arguments; what is not given stays as it is.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ViewArgs {
    /// a lens preset of the Viewer (tiny_planet, wide, linear, narrow) or the whole sphere (equirect); the preset's
    /// view, facing the same way
    view: Option<ViewArg>,
    /// Dewarp: wide and linear without their fisheye bend (wide as Panini, linear rectilinear)
    dewarp: Option<bool>,
    /// where it looks: degrees around (0-360, wraps), and up (90) or down (-90)
    yaw_deg: Option<f64>,
    pitch_deg: Option<f64>,
    /// the field of view, degrees (1-360), held within the preset's range
    fov_deg: Option<f64>,
}

/// `view_frame` arguments.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct FrameArgs {
    /// a folder inside the agent folder to save it in (relative, no `..`; made if missing)
    subdir: Option<String>,
}

/// A wait as the tools say it.
fn secs(d: Duration) -> String {
    format!("{} s", d.as_secs_f64())
}

/// What a player call past [`QUICK`] answers.
fn busy() -> String {
    format!(
        "x5desk's window's player is busy (no answer within {}); call again",
        secs(QUICK)
    )
}

/// What a player call answers that [`CALLS`] calls still under way kept from being made within its bound.
fn crowded() -> String {
    format!("x5desk's window's player is busy ({CALLS} calls to it still unanswered); call again")
}

/// x5desk's window's player as its host holds it ([`crate::host::Attach::player`]): its calls under way counted.
#[derive(Clone)]
pub(crate) struct Seat {
    p: Arc<dyn Player>,
    free: Arc<tokio::sync::Semaphore>,
}

impl Seat {
    pub(crate) fn new(p: Arc<dyn Player>) -> Seat {
        let free = Arc::new(tokio::sync::Semaphore::new(CALLS));
        Seat { p, free }
    }
}

/// Why a player call has no answer.
#[derive(Debug, PartialEq)]
enum No {
    /// past its bound: the call goes on by itself, its answer unseen
    Late,
    /// not made: [`CALLS`] calls under way all through its wait for one ([`SEAT`])
    Crowded,
}

impl No {
    /// What a tool answers: `late`'s words for a call past its bound, else [`crowded`].
    fn or(self, late: impl FnOnce() -> String) -> String {
        match self {
            No::Late => late(),
            No::Crowded => crowded(),
        }
    }
}

/// Player call `f` on a blocking thread once one of the [`CALLS`] is free, all within `bound`: the wait for it
/// [`SEAT`] at most (half the bound at most), so the call itself has the rest; `go` looked at once it is free, the call
/// not made if it says why not (what may have changed while it waited: Pause, the window hidden). Its error in the
/// window's words, its panic an error, or why there is no answer.
async fn within<T: Send + 'static>(
    s: &Seat,
    bound: Duration,
    go: impl FnOnce() -> Result<(), String>,
    f: impl FnOnce(&dyn Player) -> Result<T, Error> + Send + 'static,
) -> Result<Result<T, String>, No> {
    let now = tokio::time::Instant::now();
    let (seated, end) = (now + SEAT.min(bound / 2), now + bound);
    let free = tokio::time::timeout_at(seated, s.free.clone().acquire_owned()).await;
    let Ok(Ok(one)) = free else {
        return Err(No::Crowded);
    };
    if let Err(e) = go() {
        return Ok(Err(e));
    }
    let p = s.p.clone();
    // the call's own: freed when the app returns, not at the bound
    let run = tokio::task::spawn_blocking(move || {
        let _one = one;
        f(&*p)
    });
    match tokio::time::timeout_at(end, run).await {
        Err(_) => Err(No::Late),
        Ok(Ok(r)) => Ok(r.map_err(|e| e.to_string())),
        Ok(Err(e)) => Ok(Err(match e.try_into_panic() {
            Ok(x) => format!("x5desk's window's player panicked: {}", panicked(&*x)),
            Err(e) => e.to_string(),
        })),
    }
}

/// Player call `f` within [`QUICK`] once `go` lets it ([`within`]), past it [`busy`].
async fn on<T: Send + 'static>(
    s: &Seat,
    go: impl FnOnce() -> Result<(), String>,
    f: impl FnOnce(&dyn Player) -> Result<T, Error> + Send + 'static,
) -> Result<T, String> {
    within(s, QUICK, go, f)
        .await
        .unwrap_or_else(|n| Err(n.or(busy)))
}

/// A call's `go` ([`within`]) for one that only reads or steps the player: always.
fn ready() -> Result<(), String> {
    Ok(())
}

/// The player's state.
async fn state(s: &Seat) -> Result<St, String> {
    on(s, ready, |p| Ok(p.state())).await
}

/// A number rounded to `d` decimals.
fn round(x: f64, d: i32) -> f64 {
    let k = 10f64.powi(d);
    (x * k).round() / k
}

/// A view as the tools answer it.
fn look(l: &Look) -> Value {
    json!({
        "view": if l.sphere { "equirect" } else { l.lens.name() },
        "dewarp": l.dewarp,
        "yaw_deg": round(l.yaw as f64, 2),
        "pitch_deg": round(l.pitch as f64, 2),
        "fov_deg": round(l.fov as f64, 2),
    })
}

/// The recording open, as the tools answer it.
fn shows(o: &Open) -> Value {
    json!({
        "path": paths::shown(&o.path),
        "kind": "video",
        "proxy": o.proxy,
        "duration_s": round(o.duration_s, 3),
        "frames": o.frames,
        "fps": round(o.fps, 3),
        "width": o.size[0],
        "height": o.size[1],
        "frame": o.frame,
        "time_s": round(o.time_s, 3),
        "playing": o.playing,
        "view": look(&o.look),
        "opened_by_agent": o.by_agent,
    })
}

/// What a player-changing tool answers while live output `o` streams the Viewer.
fn streaming(o: &str) -> String {
    format!("{STREAMING} ({o})")
}

/// What `open_file` answers when the Viewer shows another file than its open's once that settled (`o`; none: no X5
/// recording, such as a photo): another open replaced it meanwhile.
fn replaced(o: Option<&Open>) -> String {
    let now = o.map_or("no X5 recording".into(), |o| paths::shown(&o.path));
    format!(
        "opened it, but another open (the user's or another agent's) replaced it meanwhile: the Viewer shows {now}"
    )
}

/// What `open_file` answers once the player opened its files (`mine`: their paths), from what the Viewer shows then
/// (`now`: the state read after the settling): that, noting a stitch not settled (`settled`; a step never made, every
/// seat taken, counts so), if it is the open's; else that another open replaced it, or that the player has not
/// answered since. Never the bare "busy; call again" of a call not made, which would have the agent open it again.
fn opened(
    mine: &[Option<PathBuf>],
    settled: Result<Result<bool, String>, No>,
    now: Result<Result<St, String>, No>,
) -> Result<CallToolResult, String> {
    let now = match now {
        Ok(Ok(st)) => Ok(st.open),
        Ok(Err(e)) => Err(e),
        Err(No::Late) => Err(format!("no answer within {}", secs(QUICK))),
        Err(No::Crowded) => Err(format!("{CALLS} calls to it still unanswered")),
    };
    let now = match (now, &settled) {
        (Ok(o), _) => o,
        // a player's error in the settling says more than the read's
        (Err(e), s) => {
            let why = match s {
                Ok(Err(s)) => s.clone(),
                _ => e,
            };
            return Err(format!(
                "opened it, but x5desk's window's player has not answered since ({why}): status or view_frame \
                 shows what the Viewer shows"
            ));
        }
    };
    // another open meanwhile (the user's, another agent's): not this one's answer, nor its settling's error
    let o = match now {
        Some(o) if mine.iter().flatten().any(|m| *m == o.path) => o,
        o => return Err(replaced(o.as_ref())),
    };
    let mut v = shows(&o);
    if !settled.unwrap_or(Ok(false))? {
        v["note"] = "its first frame is still being stitched (the first stitch compiles GPU kernels): view_frame \
                     waits for it"
            .into()
    }
    ok(v)
}

/// The recording `s` names if `open_file` may open it: readable as `file_info`'s (an absolute path under the read
/// roots `roots`, an X5 extension), an X5 recording (no photo, no `.mp4`), and every file of it the Viewer pairs
/// readable too (a sibling linked out of a root is not). Its files as checked, each canonical (as render's `source`
/// hands them on): what the player opens, paired by nothing again.
fn openable(s: &str, roots: &[PathBuf]) -> Result<Work, String> {
    let p = paths::readable(s, roots)?;
    match cam::work::ext(&p).as_str() {
        "insp" | "jpg" | "dng" => {
            return Err(format!(
                "{s}: a photo; open_file opens X5 recordings (.insv, .lrv): photos later"
            ));
        }
        "mp4" => {
            return Err(format!(
                "{s}: an .mp4 has no Insta360 trailer (x5desk's own exports neither): give the camera's .insv"
            ));
        }
        _ => {}
    }
    let w = cam::work::pair(&p);
    let ok = |f: &PathBuf| {
        let n = f
            .to_str()
            .ok_or_else(|| format!("{}: the path is no UTF-8", f.display()))?;
        paths::readable(n, roots)
    };
    Ok(Work {
        main: w.main.iter().map(ok).collect::<Result<_, _>>()?,
        lrv: w.lrv.as_ref().map(ok).transpose()?,
    })
}

/// What `set_view` asks, checked: finite numbers, the yaw wrapped into 0° to 360° before it narrows to `f32` (so any
/// finite one stays finite), the pitch within ±90°, the field of view within 1° to 360°, something asked.
fn aim(a: &ViewArgs) -> Result<Aim, String> {
    let (lens, sphere) = match a.view {
        None => (None, None),
        Some(ViewArg::Equirect) => (None, Some(true)),
        Some(v) => {
            let l = match v {
                ViewArg::TinyPlanet => Lens::TinyPlanet,
                ViewArg::Wide => Lens::Wide,
                ViewArg::Linear => Lens::Linear,
                _ => Lens::Narrow,
            };
            (Some(l), Some(false))
        }
    };
    let num = |n: &str, x: Option<f64>, lo: f64, hi: f64| match x {
        Some(x) if !x.is_finite() || x < lo || x > hi => Err(format!("{n} {x}: {lo} to {hi}")),
        x => Ok(x),
    };
    // wrapped before it narrows (1e39 would be infinite as f32); 359.99999999 narrows to 360
    let yaw = num("yaw_deg", a.yaw_deg, f64::MIN, f64::MAX)?
        .map(|y| (y.rem_euclid(360.0) as f32) % 360.0);
    let f32s = |x: Option<f64>| x.map(|x| x as f32);
    let pitch = f32s(num("pitch_deg", a.pitch_deg, -90.0, 90.0)?);
    let fov = f32s(num("fov_deg", a.fov_deg, 1.0, 360.0)?);
    let aim = Aim {
        lens,
        sphere,
        dewarp: a.dewarp,
        yaw,
        pitch,
        fov,
    };
    match aim == Aim::default() {
        true => Err("give view, dewarp, yaw_deg, pitch_deg or fov_deg".into()),
        false => Ok(aim),
    }
}

/// `stem` cut to [`STEM`] bytes at a character's end.
fn cut(stem: &str) -> &str {
    let mut n = stem.len().min(STEM);
    while !stem.is_char_boundary(n) {
        n -= 1
    }
    &stem[..n]
}

/// `jpg` saved as `name` in `dir`, numbered past a file, a `.part` or a dangling link there (published without
/// replacing anything: another writer's file at the name meanwhile, the next number). Its path.
fn save(dir: &Path, name: &str, jpg: &[u8]) -> Result<PathBuf, String> {
    let mut i = 1;
    loop {
        let dst = dir.join(paths::numbered(name, i));
        i += 1;
        if !paths::free(&dst) {
            continue;
        }
        let part = match media::part::create(&dst) {
            Ok(p) => p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", paths::shown(&dst))),
        };
        let mut f = &part.f;
        let w = (f.write_all(jpg)).map_err(|e| format!("{}: {e}", paths::shown(&dst)));
        let stop = AtomicBool::new(false);
        match media::part::finish(&media::part::of(&dst), &dst, &part.f, &stop, w) {
            Ok(()) => return Ok(dst),
            // taken meanwhile (its `.part` removed by the finish): the next number
            Err(_) if std::fs::symlink_metadata(&dst).is_ok() => continue,
            Err(e) => return Err(e),
        }
    }
}

impl Conn {
    /// Why the player tools are refused here (`call_tool`'s gate): a headless host, or a window that gives none.
    pub(super) fn no_player(&self) -> &'static str {
        match self.sh().kind {
            HostKind::Headless => NO_WINDOW,
            HostKind::Window => NO_PLAYER,
        }
    }

    /// The window's player (`call_tool`'s gate let the call through only with one).
    fn the_player(&self) -> Result<Seat, String> {
        self.sh().player().ok_or_else(|| self.no_player().into())
    }

    /// Whether x5desk's window is shown.
    fn shown(&self) -> bool {
        (self.sh().win.as_ref()).is_some_and(|w| w.shown.load(Relaxed))
    }

    /// The `go` ([`within`]) of tool `name`'s call that changes the player, looked at again once it has its seat:
    /// agents held off since the tool came (Pause, the window quits: `call_tool` looked then), for `play` the window
    /// hidden since. The app checks the rest under the player's lock ([`Error::Busy`]).
    fn go(&self, name: &'static str, play: bool) -> impl FnOnce() -> Result<(), String> + '_ {
        move || {
            if let Some(w) = held_off(self.sh()) {
                return Err(format!("{name}: {w}"));
            }
            match play && !self.shown() {
                true => Err(HIDDEN.into()),
                false => Ok(()),
            }
        }
    }

    /// `status`'s player (for a client with the player tier): what the Viewer shows and what keeps agents' changes
    /// off, or why there is no player here.
    pub(super) async fn player_status(&self) -> Value {
        let Some(p) = self.sh().player() else {
            return json!({ "available": false, "note": self.no_player() });
        };
        let st = match within(&p, QUICK, ready, |p| Ok(p.state())).await {
            Ok(st) => st,
            Err(n) => return json!({ "available": true, "note": n.or(busy) }),
        };
        match st {
            Ok(st) => json!({
                "available": true,
                "shows": st.open.as_ref().map(shows),
                "streaming": st.streaming,
                "running": st.running,
                "window_shown": self.shown(),
            }),
            Err(e) => json!({ "available": false, "note": e }),
        }
    }

    /// The player and the recording it shows, for a tool that changes it: refused while a live output streams it. The
    /// change names that recording's path ([`Player::seek`]), so the app refuses it if another open replaced it since.
    async fn changing(&self) -> Result<(Seat, Open), String> {
        let p = self.the_player()?;
        let st = state(&p).await?;
        if let Some(o) = &st.streaming {
            return Err(streaming(o));
        }
        let o = st.open.ok_or_else(|| Error::Nothing.to_string())?;
        Ok((p, o))
    }

    /// The recording the Viewer shows now.
    async fn now(&self, p: &Seat) -> Result<Open, String> {
        let st = state(p).await?;
        st.open.ok_or_else(|| Error::Nothing.to_string())
    }

    /// Steps the player until it is settled, up to `bound` (and two steps): whether it is, or why that is not known (a
    /// player's error, the call cancelled). A step still going at the bound counts as not settled; one never made
    /// ([`No::Crowded`], [`CALLS`] calls under way all through its wait for one) is said apart.
    async fn settle(
        &self,
        p: &Seat,
        bound: Duration,
        ctx: &RequestContext<RoleServer>,
    ) -> Result<Result<bool, String>, No> {
        let end = Instant::now() + bound;
        let cancelled = || Ok(Err("cancelled".into()));
        let ending = || Ok(Err("the host is shutting down".into()));
        loop {
            let left = end.saturating_duration_since(Instant::now()) + STEP;
            let step = tokio::select! {
                r = within(p, left, ready, |p| p.settle()) => r,
                _ = ctx.ct.cancelled() => return cancelled(),
                _ = self.sh().ct.cancelled() => return ending(),
            };
            match step {
                Err(No::Late) => return Ok(Ok(false)),
                Err(No::Crowded) => return Err(No::Crowded),
                Ok(Ok(false)) => {}
                Ok(r) => return Ok(r),
            }
            if Instant::now() >= end {
                return Ok(Ok(false));
            }
            tokio::select! {
                _ = tokio::time::sleep(STEP) => {}
                _ = ctx.ct.cancelled() => return cancelled(),
                _ = self.sh().ct.cancelled() => return ending(),
            }
        }
    }

    pub(super) async fn open_file(
        &self,
        a: OpenArgs,
        ctx: &RequestContext<RoleServer>,
    ) -> Result<CallToolResult, String> {
        let p = self.the_player()?;
        let w = openable(&a.path, &self.sh().read_roots())?;
        let st = state(&p).await?;
        if let Some(o) = &st.streaming {
            return Err(streaming(o));
        }
        if let Some(r) = &st.running {
            return Err(format!(
                "x5desk's Viewer runs {r} on the file it shows, which opening another would end; call again once it \
                 is done"
            ));
        }
        // what the Viewer shows once it settled is this open's only with its path (the app reports the one given)
        let mine = [w.main.first().cloned(), w.lrv.clone()];
        let r = within(&p, OPENING, self.go("open_file", false), move |p| {
            p.open(&w)
        });
        r.await.unwrap_or_else(|n| {
            Err(n.or(|| {
                format!(
                    "x5desk's window did not open it within {}; it may still open: status or view_frame shows what \
                     the Viewer shows",
                    secs(OPENING)
                )
            }))
        })?;
        // opened: from here on the answer says so, whatever the player does
        let settled = self.settle(&p, SETTLE, ctx).await;
        let now = within(&p, QUICK, ready, |p| Ok(p.state())).await;
        opened(&mine, settled, now)
    }

    pub(super) async fn seek(&self, a: SeekArgs) -> Result<CallToolResult, String> {
        let t = a.time_s;
        if !t.is_finite() || t < 0.0 {
            return Err(format!(
                "time_s {t}: seconds from the recording's first frame, 0 or more"
            ));
        }
        let (p, o) = self.changing().await?;
        let sought = o.path.clone();
        on(&p, self.go("seek", false), move |p| p.seek(&sought, t)).await?;
        let n = self.now(&p).await?;
        // the length as the player has it now, if it still shows the file sought in
        let len = if n.path == o.path {
            n.duration_s
        } else {
            o.duration_s
        };
        let mut v = shows(&n);
        if t > len {
            v["note"] = format!("past its end ({} s): the last frame", round(len, 3)).into()
        }
        ok(v)
    }

    pub(super) async fn play(&self) -> Result<CallToolResult, String> {
        let (p, o) = self.changing().await?;
        if !self.shown() {
            return Err(HIDDEN.into());
        }
        on(&p, self.go("play", true), move |p| p.play(&o.path)).await?;
        ok(shows(&self.now(&p).await?))
    }

    pub(super) async fn pause(&self) -> Result<CallToolResult, String> {
        let (p, o) = self.changing().await?;
        on(&p, self.go("pause", false), move |p| p.pause(&o.path)).await?;
        ok(shows(&self.now(&p).await?))
    }

    pub(super) async fn set_view(&self, a: ViewArgs) -> Result<CallToolResult, String> {
        let aim = aim(&a)?;
        let (p, o) = self.changing().await?;
        on(&p, self.go("set_view", false), move |p| {
            p.view(&o.path, &aim)
        })
        .await?;
        let mut v = shows(&self.now(&p).await?);
        let got = v["view"]["fov_deg"].as_f64();
        if let (Some(f), Some(g)) = (a.fov_deg, got)
            && (f - g).abs() > 0.01
        {
            v["note"] = format!("fov_deg {f}: {g}, the preset's range holds it there").into()
        }
        ok(v)
    }

    pub(super) async fn view_frame(
        &self,
        a: FrameArgs,
        ctx: &RequestContext<RoleServer>,
    ) -> Result<CallToolResult, String> {
        let p = self.the_player()?;
        let sh = self.sh();
        let dir = paths::sub(&sh.agent, a.subdir.as_deref().unwrap_or(""))?;
        if state(&p).await?.open.is_none() {
            return Err(Error::Nothing.to_string());
        }
        let settled = self.settle(&p, STITCH, ctx).await;
        if !settled.map_err(|n| n.or(busy))?? {
            return Err(STITCHING.into());
        }
        let f = within(&p, DRAW, ready, |p| p.frame(PREVIEW)).await;
        let f = f.unwrap_or_else(|n| {
            Err(n.or(|| {
                format!(
                    "x5desk's window did not draw the frame within {}; call again",
                    secs(DRAW)
                )
            }))
        })?;
        if f.rgba.len() as u64 != f.w as u64 * f.h as u64 * 4 || f.w == 0 || f.h == 0 {
            return Err(format!(
                "x5desk's window drew a frame of {} x {} in {} bytes",
                f.w,
                f.h,
                f.rgba.len()
            ));
        }
        // named and answered from the draw's own account: the Viewer may show another file or view by now
        let stem = (f.path.file_stem()).map_or("x5".into(), |s| s.to_string_lossy().into_owned());
        let (agent, t, (w, h)) = (sh.agent.clone(), f.time_s, (f.w, f.h));
        let (pv, dst) = render::blocking(move || -> Result<_, String> {
            let pv = fitted(f.rgba, w, h)?;
            let dir = paths::make(&agent, &dir)?;
            let name = format!("{}_{t:.2}s_view_{}x{}.jpg", cut(&stem), pv.w, pv.h);
            let dst = save(&dir, &name, &pv.jpg)?;
            Ok((pv, dst))
        })
        .await??;
        let v = json!({
            "path": paths::shown(&dst),
            "width": pv.w,
            "height": pv.h,
            "bytes": pv.jpg.len(),
            "quality": pv.q,
            "frame": f.frame,
            "time_s": round(f.time_s, 3),
            "raft": f.raft,
            "recording": paths::shown(&f.path),
            "playing": f.playing,
            "view": look(&f.look),
        });
        Ok(CallToolResult::success(vec![
            ContentBlock::text(v.to_string()),
            ContentBlock::image(b64(&pv.jpg), "image/jpeg"),
        ]))
    }
}

#[cfg(test)]
mod tests;

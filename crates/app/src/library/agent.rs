//! The Viewer's player as agents drive it (`mcp::player::Player`, the `player` tier): [`Viewer`], attached to the
//! window's agents' host (`main::hosting`, unix). Its calls come on the host's blocking threads, never the UI thread,
//! and never wait for the window's frame but for an open: what the Library shows is in a slot it sets each time its
//! open item changes ([`Shown`]), and a call locks that player as the live outputs' thread does (GATE shared first
//! around GPU work, [`gate`], within a bound: a surface configure the window retries holds it for a frame), so calls
//! are served while the window draws nothing (hidden, minimised, covered). An open goes through the window's inbox
//! ([`Opening`], `inbox::Ask::Open`) to its `logic` pass, which also runs while it is hidden: checked again there (the
//! read roots and X5 extensions, no live output streaming the Viewer, no run on it that the open would end), then
//! [`Library::open_agent`]; the new player is settled from the host's thread ([`Player::settled`]: `tick(false)`, as
//! the outputs' thread ticks it). A change goes only to the player still shown, and only if it is the recording of
//! the file mcp read before the call (the slot read again under its lock and the file compared there: another open
//! meanwhile, before or after the call read the slot, refuses it) and asks for the window's next pass, which shows it
//! ([`Player::wake`]). Agents'
//! frames are the live outputs' draw ([`Player::picture`]), read back once the player is let go, never the user's
//! privacy preview. A view an agent sets is the Viewer's own controls' ([`aim`]): one that sets where it looks takes
//! over from a view that follows a subject (tracking, auto framing) as a drag does; a preset or zoom alone keeps it
//! following. Photos and plain videos are no recording here (`St::open` none).

use super::{Library, Work};
use crate::{
    export::Item,
    player::{self, Eye, Lens, Player},
};
use mcp::player::{self as mp, Aim, Error, Frame, Look, Open, St};
use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, TryLockError, Weak,
        atomic::{
            AtomicU8,
            Ordering::{AcqRel, Acquire},
        },
    },
    thread,
    time::{Duration, Instant},
};
use stitch::View;

/// How long an open the window took may take past [`mp::OPEN`] to be carried out (the host's own bound gives it
/// a few seconds more).
const APPLY: Duration = Duration::from_secs(3);
/// How long a call waits for GATE (a surface configure the window retries holds it from the end of its UI pass until
/// it configured again: a frame); a tenth of a second in unit tests, which hold a lock of their own past it.
const GPU: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 2000 });
/// An agent's frame's shape when the Viewer never drew (16:9), and the widest and narrowest it takes of the Viewer's.
const SHAPE: [f32; 3] = [16.0 / 9.0, 1.0, 2.4];

/// What the Library shows, as agents read it ([`Viewer`]): set by the Library on the UI thread each time its open item
/// changes, read on the host's threads.
#[derive(Default)]
pub struct Shown {
    /// the open recording's player, the Library's (shared with the live outputs); none: nothing, a photo, a plain video
    pub player: Weak<Mutex<Player>>,
    /// an agent's open opened it ("Opened by an agent" until the user opens another)
    pub by_agent: bool,
    /// the Viewer's last Grab still, while its job may run, and the player it grabbed from: counted only while that
    /// one shows
    pub grab: Option<(Weak<Mutex<Player>>, Arc<Item>)>,
}

pub type Slot = Arc<Mutex<Shown>>;

/// Asked, taken by the window's pass, given up by the open.
const ASKED: u8 = 0;
const TAKEN: u8 = 1;
const GAVE_UP: u8 = 2;

/// An agent's open on its way to the window's pass (`inbox::Ask::Open`): the recording, who claims it first (the
/// window takes it, or the open gives up at its bound: one compare-exchange decides, so one given up is never carried
/// out), its answer once carried out.
pub struct Opening {
    pub work: Work,
    at: Instant,
    claim: AtomicU8,
    done: Mutex<Option<Result<(), Error>>>,
    cv: Condvar,
}

impl Opening {
    pub fn new(work: Work) -> Opening {
        Opening {
            work,
            at: Instant::now(),
            claim: AtomicU8::new(ASKED),
            done: Mutex::default(),
            cv: Condvar::new(),
        }
    }

    /// The window's pass takes it: false once the open gave up, which is then never carried out.
    pub fn take(&self) -> bool {
        (self.claim.compare_exchange(ASKED, TAKEN, AcqRel, Acquire)).is_ok()
    }

    /// What came of it (the window's pass, once taken).
    pub fn answer(&self, r: Result<(), Error>) {
        *self.done.lock().unwrap_or_else(PoisonError::into_inner) = Some(r);
        self.cv.notify_all()
    }

    /// The open's wait ([`Viewer`]'s `open`): until `bound` from the ask for the window to take it (else given up,
    /// [`Error::Late`]: never carried out), then up to `apply` more for its answer.
    pub fn wait(&self, bound: Duration, apply: Duration) -> Result<(), Error> {
        let mut d = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(r) = d.take() {
                return r;
            }
            let taken = self.claim.load(Acquire) == TAKEN;
            let end = self.at + bound + if taken { apply } else { Duration::ZERO };
            let now = Instant::now();
            if now >= end {
                if taken {
                    return Err(Error::Failed(format!(
                        "x5desk's window took the open but did not finish it within {} s; it may still open: status \
                         or view_frame shows what the Viewer shows",
                        (bound + apply).as_secs()
                    )));
                }
                if (self.claim.compare_exchange(ASKED, GAVE_UP, AcqRel, Acquire)).is_ok() {
                    return Err(Error::Late(format!(
                        "x5desk's window did not take the open within {} s: withdrawn, nothing opened; call again",
                        bound.as_secs()
                    )));
                }
                // taken just now: its answer
                continue;
            }
            d = (self.cv.wait_timeout(d, end - now))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl std::fmt::Debug for Opening {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Opening")
            .field("work", &self.work)
            .finish_non_exhaustive()
    }
}

/// The same ask.
impl PartialEq for Opening {
    fn eq(&self, o: &Opening) -> bool {
        std::ptr::eq(self, o)
    }
}

/// x5desk's window's Viewer as the player tools drive it (module doc).
pub struct Viewer {
    slot: Slot,
    /// the live outputs streaming the Viewer's player now (`live::Live::streams`)
    streams: Box<dyn Fn() -> Option<String> + Send + Sync>,
    /// the read roots of the window's host now, once it is up (`mcp::window::Local::read_roots`; none: it ended)
    roots: OnceLock<Box<dyn Fn() -> Option<Vec<PathBuf>> + Send + Sync>>,
    /// GATE (a unit test's own lock in its place: [`Viewer::gated`])
    gpu: &'static RwLock<()>,
}

impl Viewer {
    /// Over the Library's slot `slot`, the live outputs' `streams`.
    pub fn new(slot: Slot, streams: impl Fn() -> Option<String> + Send + Sync + 'static) -> Viewer {
        Viewer {
            slot,
            streams: Box::new(streams),
            roots: OnceLock::new(),
            gpu: &crate::GATE,
        }
    }

    /// With lock `l` in place of GATE: a unit test holds it past [`GPU`] without holding up the other tests' GPU work.
    #[cfg(test)]
    pub fn gated(self, l: &'static RwLock<()>) -> Viewer {
        Viewer { gpu: l, ..self }
    }

    /// The read roots of the window's host, from its start on.
    pub fn roots(&self, f: impl Fn() -> Option<Vec<PathBuf>> + Send + Sync + 'static) {
        let _ = self.roots.set(Box::new(f));
    }

    /// The window's pass takes agent's open `o` (`App::logic`): unless it was given up, checked again and carried out
    /// ([`Library::open_agent`]), answered either way.
    pub fn take(&self, o: &Opening, lib: &mut Library) {
        if !o.take() {
            return;
        }
        let r = self.may_open(&o.work);
        o.answer(r.and_then(|()| lib.open_agent(o.work.clone()).map_err(Error::Failed)))
    }

    /// Whether an open of `w` may go on now: no live output streams the Viewer, nothing runs on it that the open would
    /// end (read under its player's lock), its files under the host's read roots with X5 recordings' extensions.
    fn may_open(&self, w: &Work) -> Result<(), Error> {
        self.streaming()?;
        let (p, _, grab) = self.shown();
        let runs = p.and_then(|p| locked(&p, |p| p.runs()));
        if let Some(r) = runs.or(grab) {
            return Err(Error::Busy(format!(
                "x5desk's Viewer runs {r} on the file it shows, which opening another would end; call again once it \
                 is done"
            )));
        }
        let roots = (self.roots.get().and_then(|f| f())).ok_or(Error::Closing)?;
        openable(w, &roots).map_err(Error::Failed)
    }

    /// The player shown, whether an agent opened it, a Grab still of that very player still running (not one of a
    /// player shown before, which is no longer the Viewer's).
    fn shown(&self) -> (Option<Arc<Mutex<Player>>>, bool, Option<&'static str>) {
        let s = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let p = s.player.upgrade();
        let grab = (s.grab.as_ref())
            .filter(|(w, i)| p.is_some() && Weak::ptr_eq(w, &s.player) && !i.over())
            .map(|_| "a frame grab (Grab still)");
        (p, s.by_agent, grab)
    }

    /// The player shown, or [`Error::Nothing`].
    fn current(&self) -> Result<Arc<Mutex<Player>>, Error> {
        self.shown().0.ok_or(Error::Nothing)
    }

    /// [`Error::Busy`] while a live output streams the Viewer.
    fn streaming(&self) -> Result<(), Error> {
        match (self.streams)() {
            Some(o) => Err(Error::Busy(format!(
                "x5desk's window is streaming this player; stop the output first ({o})"
            ))),
            None => Ok(()),
        }
    }

    /// `f` on the player shown ([`Viewer::change_on`]), if it plays file `on`.
    fn change(&self, on: &Path, f: impl FnOnce(&mut Player)) -> Result<(), Error> {
        self.change_on(&self.current()?, on, f)
    }

    /// `f` on player `p`, the one shown when the call read the slot, under its lock, unless a live output streams it,
    /// another open (the user's, another agent's) has replaced it in the slot since (read under that lock: the
    /// Library swaps players without it, so one replaced past the check only differs by being changed a moment before
    /// it went), or it is not the recording of file `on`, the one mcp read before the call (an open between that read
    /// and the slot's: one of the recording's files, so a switch to or from its proxy meanwhile still counts); the
    /// window's next pass asked for, which shows it ([`Player::wake`]).
    pub(super) fn change_on(
        &self,
        p: &Arc<Mutex<Player>>,
        on: &Path,
        f: impl FnOnce(&mut Player),
    ) -> Result<(), Error> {
        locked(p, |g| {
            self.streaming()?;
            {
                // the player's lock, then the slot's: nothing locks a player while holding the slot
                let s = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
                if !Weak::ptr_eq(&s.player, &Arc::downgrade(p)) {
                    return Err(match s.player.strong_count() {
                        0 => Error::Nothing,
                        _ => Error::Failed(mp::ANOTHER.into()),
                    });
                }
            }
            let w = &g.work;
            if w.main.first().map(PathBuf::as_path) != Some(on) && w.lrv.as_deref() != Some(on) {
                return Err(Error::Failed(mp::ANOTHER.into()));
            }
            f(g);
            g.wake();
            Ok(())
        })
    }
}

impl mp::Player for Viewer {
    fn state(&self) -> St {
        let (p, by_agent, grab) = self.shown();
        let streaming = (self.streams)();
        let (open, runs) = match &p {
            Some(p) => locked(p, |p| (Some(open(&p.shows(), by_agent)), p.runs())),
            None => (None, None),
        };
        St {
            open,
            streaming,
            running: runs.or(grab).map(String::from),
        }
    }

    fn open(&self, w: &Work) -> Result<(), Error> {
        let o = Arc::new(Opening::new(w.clone()));
        crate::inbox::push(crate::inbox::Ask::Open(o.clone()));
        o.wait(mp::OPEN, APPLY)
    }

    fn seek(&self, on: &Path, t: f64) -> Result<(), Error> {
        self.change(on, |p| p.seek_t(t))
    }

    fn play(&self, on: &Path) -> Result<(), Error> {
        self.change(on, Player::play)
    }

    fn pause(&self, on: &Path) -> Result<(), Error> {
        self.change(on, Player::pause)
    }

    fn view(&self, on: &Path, a: &Aim) -> Result<(), Error> {
        self.change(on, |p| {
            let (e, v, looked) = aim(p.eye, p.view(), a);
            p.set_view(e, v, looked)
        })
    }

    fn settle(&self) -> Result<bool, Error> {
        let p = self.current()?;
        // after the player: its Arc, maybe the last, dropped once GATE is let go (its decoders take GATE); GATE held
        // past the bound (a surface configure the window retries) is a step not settled yet: mcp steps on in its own
        let Ok(_g) = gate(self.gpu) else {
            return Ok(false);
        };
        Ok(locked(&p, |p| {
            p.tick(false);
            p.settled()
        }))
    }

    fn frame(&self, long: u32) -> Result<Frame, Error> {
        let p = self.current()?;
        let _g = gate(self.gpu)?;
        // drawn under the player's lock with what it is of, read back once it is let go (the readback waits for all
        // the GPU's work, which the window and the outputs' thread would wait for at the lock)
        let (d, f) = locked(&p, |p| {
            let s = p.shows();
            let none = || {
                Error::Failed(
                    "x5desk's Viewer shows no frame yet (a seek under way); call again".into(),
                )
            };
            let (k, t) = s.held.ok_or_else(none)?;
            let [w, h] = shape(s.eye.sphere, s.shape, long);
            let d = p.picture([w, h]).ok_or_else(none)?;
            let f = Frame {
                rgba: vec![],
                w,
                h,
                frame: k,
                time_s: t,
                raft: s.raft,
                path: s.path,
                playing: s.playing,
                look: look(s.eye, &s.view),
            };
            Ok((d, f))
        })?;
        Ok(Frame {
            rgba: d.read(),
            ..f
        })
    }
}

/// `f` on player `p` under its lock (as the live outputs' thread locks it), a panic in it raised again once the lock
/// is let go: the call's failure (mcp says so), never a poisoned lock that ends the window's next pass.
fn locked<T>(p: &Mutex<Player>, f: impl FnOnce(&mut Player) -> T) -> T {
    let mut g = p.lock().unwrap_or_else(PoisonError::into_inner);
    let r = catch_unwind(AssertUnwindSafe(|| f(&mut g)));
    drop(g);
    r.unwrap_or_else(|e| resume_unwind(e))
}

/// GATE (`l`) shared, as the live outputs take it around their GPU work, waited for [`GPU`] at most (`settle` then
/// answers not settled, `frame` that the window sets its picture up again).
fn gate(l: &'static RwLock<()>) -> Result<RwLockReadGuard<'static, ()>, Error> {
    let end = Instant::now() + GPU;
    loop {
        match l.try_read() {
            Ok(g) => return Ok(g),
            Err(TryLockError::Poisoned(p)) => return Ok(p.into_inner()),
            Err(TryLockError::WouldBlock) if Instant::now() < end => {
                thread::sleep(Duration::from_millis(5))
            }
            Err(TryLockError::WouldBlock) => {
                return Err(Error::Failed(
                    "x5desk's window is setting up its picture again (its GPU surface); call again"
                        .into(),
                ));
            }
        }
    }
}

/// The recording a player shows, as the tools answer it.
fn open(s: &player::Shows, by_agent: bool) -> Open {
    Open {
        path: s.path.clone(),
        proxy: s.proxy,
        duration_s: s.len,
        frames: s.frames,
        fps: s.fps,
        size: s.size,
        frame: s.k,
        time_s: s.t,
        playing: s.playing,
        look: look(s.eye, &s.view),
        by_agent,
    }
}

/// The Viewer's preset and view as the tools answer them: the yaw within 0° to 360°, the sphere's field of view 360°.
fn look(e: Eye, v: &View) -> Look {
    Look {
        lens: match e.lens {
            Lens::Planet => mp::Lens::TinyPlanet,
            Lens::Wide => mp::Lens::Wide,
            Lens::Linear => mp::Lens::Linear,
            Lens::Narrow => mp::Lens::Narrow,
        },
        dewarp: e.dewarp,
        sphere: e.sphere,
        yaw: v.yaw.rem_euclid(360.0) % 360.0,
        pitch: v.pitch,
        fov: if e.sphere { 360.0 } else { v.fov },
    }
}

/// `a` applied to the Viewer's preset `e` and view `v` as its controls apply it: the preset or the sphere turned to
/// as its buttons turn ([`Eye::turn`]: facing the same way; Dewarp alone keeps the pitch and the zoom), then aimed:
/// the yaw wrapped into 0° to 360°, the pitch within ±90°, the field of view within the preset's zoom range (the
/// sphere has none: its view keeps it). Whether it set where it looks (a yaw or a pitch: a view that follows a subject
/// gives up then, as for a drag).
pub fn aim(e: Eye, v: View, a: &Aim) -> (Eye, View, bool) {
    let to = Eye {
        lens: match a.lens {
            Some(mp::Lens::TinyPlanet) => Lens::Planet,
            Some(mp::Lens::Wide) => Lens::Wide,
            Some(mp::Lens::Linear) => Lens::Linear,
            Some(mp::Lens::Narrow) => Lens::Narrow,
            None => e.lens,
        },
        dewarp: a.dewarp.unwrap_or(e.dewarp),
        sphere: a.sphere.unwrap_or(e.sphere && a.lens.is_none()),
    };
    let mut v = match to == e {
        true => v,
        false => e.turn(to, &v),
    };
    if let Some(y) = a.yaw {
        v.yaw = y.rem_euclid(360.0) % 360.0
    }
    if let Some(p) = a.pitch {
        v.pitch = p.clamp(-90.0, 90.0)
    }
    if let Some(f) = a.fov.filter(|_| !to.sphere) {
        let [lo, hi] = to.fov();
        v.fov = f.clamp(lo, hi)
    }
    (to, v, a.yaw.is_some() || a.pitch.is_some())
}

/// An agent's frame's size, its long side `long`: the sphere 2:1, else the Viewer's picture's shape as drawn last
/// (`shape`, px), held within [`SHAPE`]'s, 16:9 when it never drew; each side at least 1 px.
pub fn shape(sphere: bool, [w, h]: [u32; 2], long: u32) -> [u32; 2] {
    let a = match (sphere, w > 0 && h > 0) {
        (true, _) => 2.0,
        (_, true) => (w as f32 / h as f32).clamp(SHAPE[1], SHAPE[2]),
        _ => SHAPE[0],
    };
    let short = ((long as f32 / a).round() as u32).max(1);
    [long.max(1), short]
}

/// Whether the window opens `w` for an agent: something to open, each file under the read roots `roots` as mcp's
/// `file_info` reads them (`mcp::paths::readable`), the main files `.insv` and the proxy `.lrv` (an X5 recording's).
pub fn openable(w: &Work, roots: &[PathBuf]) -> Result<(), String> {
    if w.main.is_empty() && w.lrv.is_none() {
        return Err("nothing to open".into());
    }
    let files = (w.main.iter().map(|f| (f, "insv"))).chain(w.lrv.iter().map(|f| (f, "lrv")));
    for (f, x) in files {
        let s = f
            .to_str()
            .ok_or_else(|| format!("{}: the path is no UTF-8", f.display()))?;
        mcp::paths::readable(s, roots)?;
        if cam::work::ext(f) != x {
            return Err(format!("{s}: not an X5 recording's .{x}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn eye(lens: Lens, dewarp: bool, sphere: bool) -> Eye {
        Eye {
            lens,
            dewarp,
            sphere,
        }
    }

    /// A view's fields (`View` has no `PartialEq`).
    fn vv(v: View) -> (stitch::Mode, [f32; 6]) {
        (v.mode, [v.yaw, v.pitch, v.roll, v.fov, v.panini, v.planet])
    }

    /// The tools' presets on the Viewer's (tiny_planet the Tiny Planet), turned to as its buttons turn them (facing
    /// the same way; Dewarp alone keeps the pitch and zoom), then aimed and held in range; the sphere and back; where
    /// it looks set or not; the view as answered.
    #[test]
    fn aims() {
        let e = Eye::default();
        let v = View {
            yaw: 30.0,
            pitch: 10.0,
            ..e.view()
        };
        let a = |x: Aim| aim(e, v, &x);
        // each preset, facing the same way
        for (m, l) in [
            (mp::Lens::TinyPlanet, Lens::Planet),
            (mp::Lens::Wide, Lens::Wide),
            (mp::Lens::Linear, Lens::Linear),
            (mp::Lens::Narrow, Lens::Narrow),
        ] {
            let (e2, v2, looked) = a(Aim {
                lens: Some(m),
                sphere: Some(false),
                ..Aim::default()
            });
            assert_eq!(e2, eye(l, true, false), "{m:?}");
            assert_eq!(vv(v2), vv(e.turn(e2, &v)), "{m:?}");
            assert_eq!(v2.yaw, 30.0);
            assert!(!looked);
            assert_eq!(look(e2, &v2).lens, m);
        }
        // Dewarp alone: the pitch and the zoom kept
        let (e2, v2, _) = a(Aim {
            dewarp: Some(false),
            ..Aim::default()
        });
        assert_eq!(e2, eye(Lens::Linear, false, false));
        assert_eq!((v2.yaw, v2.pitch, v2.fov), (30.0, 10.0, 100.0));
        assert_ne!(v2.mode, v.mode, "Linear without Dewarp bends");
        // aimed: wrapped, held within ±90° and the preset's zoom range; where it looks set
        let (e2, v2, looked) = a(Aim {
            yaw: Some(-30.0),
            pitch: Some(120.0),
            fov: Some(300.0),
            ..Aim::default()
        });
        assert_eq!(e2, e);
        assert_eq!((v2.yaw, v2.pitch, v2.fov), (330.0, 90.0, 140.0));
        assert!(looked);
        let (_, v2, looked) = a(Aim {
            fov: Some(10.0),
            ..Aim::default()
        });
        assert_eq!((v2.fov, looked), (50.0, false));
        let (e2, v2, looked) = a(Aim::default());
        assert_eq!((e2, vv(v2), looked), (e, vv(v), false));
        // the sphere: no zoom of its own (answered as 360°); a preset again leaves it
        let (e2, v2, _) = a(Aim {
            sphere: Some(true),
            fov: Some(200.0),
            ..Aim::default()
        });
        assert_eq!(e2, eye(Lens::Linear, true, true));
        assert_eq!(vv(v2), vv(e.turn(e2, &v)));
        assert_eq!(look(e2, &v2).fov, 360.0);
        assert!(look(e2, &v2).sphere);
        let (e3, v3, _) = aim(
            e2,
            v2,
            &Aim {
                lens: Some(mp::Lens::Narrow),
                sphere: Some(false),
                ..Aim::default()
            },
        );
        assert_eq!(e3, eye(Lens::Narrow, true, false));
        assert_eq!((v3.fov, v3.yaw), (70.0, 30.0));
        // a yaw alone keeps the sphere; a lens alone (no sphere said) leaves it
        assert!(
            aim(
                e2,
                v2,
                &Aim {
                    yaw: Some(5.0),
                    ..Aim::default()
                }
            )
            .0
            .sphere
        );
        let lens = Aim {
            lens: Some(mp::Lens::Wide),
            ..Aim::default()
        };
        assert!(!aim(e2, v2, &lens).0.sphere);
        // the view as answered: the yaw within 0° to 360°
        let l = look(e, &View { yaw: -90.0, ..v });
        assert_eq!(
            (l.yaw, l.pitch, l.fov, l.dewarp),
            (270.0, 10.0, 100.0, true)
        );
        assert_eq!(look(e, &View { yaw: 360.0, ..v }).yaw, 0.0);
    }

    /// An agent's frame: the sphere 2:1, the Viewer's shape held within 1:1 to 2.4:1, 16:9 before it drew.
    #[test]
    fn shapes() {
        assert_eq!(shape(true, [1000, 900], 1568), [1568, 784]);
        assert_eq!(shape(false, [0, 0], 1568), [1568, 882]);
        assert_eq!(shape(false, [1600, 1000], 1568), [1568, 980]);
        assert_eq!(shape(false, [500, 1000], 1568), [1568, 1568]);
        assert_eq!(shape(false, [5000, 1000], 1200), [1200, 500]);
        assert_eq!(shape(false, [10, 10], 1), [1, 1]);
    }

    /// The open's checks again in the window: the files under the read roots, `.insv` and `.lrv`; outside, another
    /// extension, a proxy in place of a main file, missing, relative, nothing: refused.
    #[test]
    fn checks() {
        let d = std::env::temp_dir().join(format!("x5desk-agent-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (inn, out) = (d.join("in"), d.join("out"));
        for x in [&inn, &out] {
            std::fs::create_dir_all(x).unwrap();
        }
        let f = |dir: &Path, n: &str| {
            let p = dir.join(n);
            std::fs::write(&p, b"x").unwrap();
            // plain, as an agent gives it: `readable` refuses the verbatim form
            PathBuf::from(mcp::paths::shown(&std::fs::canonicalize(p).unwrap()))
        };
        let main = f(&inn, "VID_20260116_152935_00_603.insv");
        let lrv = f(&inn, "LRV_20260116_152935_01_603.lrv");
        let photo = f(&inn, "IMG_20260116_152935_00_604.insp");
        let far = f(&out, "VID_20260116_152936_00_605.insv");
        let roots = [std::fs::canonicalize(&inn).unwrap()];
        let w = |main: Vec<&PathBuf>, lrv: Option<&PathBuf>| Work {
            main: main.into_iter().cloned().collect(),
            lrv: lrv.cloned(),
        };
        assert_eq!(openable(&w(vec![&main], Some(&lrv)), &roots), Ok(()));
        assert_eq!(openable(&w(vec![], Some(&lrv)), &roots), Ok(()));
        let no = |x: Work, why: &str| {
            let e = openable(&x, &roots).unwrap_err();
            assert!(e.contains(why), "{x:?}: {e}");
        };
        no(w(vec![&far], None), "not under a read root");
        no(w(vec![&main], Some(&far)), "not under a read root");
        no(w(vec![&photo], None), "not an X5 recording's .insv");
        no(w(vec![&lrv], None), "not an X5 recording's .insv");
        no(w(vec![], Some(&main)), "not an X5 recording's .lrv");
        no(
            w(vec![&inn.join("VID_gone_00_1.insv")], None),
            if cfg!(windows) {
                "cannot find the file"
            } else {
                "No such file"
            },
        );
        no(w(vec![&PathBuf::from("in/x.insv")], None), "absolute");
        no(w(vec![], None), "nothing to open");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// An open the window takes within the bound is answered with what came of it, also past the bound while it is
    /// carried out (taken before the wait, and while it waits); one it did not take by then is given up (`Late`)
    /// without waiting for the time to carry it out, and the window's later take finds it so: it is never carried
    /// out. One taken but never finished gives up after the time to carry it out. The order is the test's own (a take
    /// before the wait, a channel), the times only lower bounds or far apart.
    #[test]
    fn opening() {
        let ms = Duration::from_millis;
        let answered = |o: Arc<Opening>, at: Duration| {
            thread::spawn(move || {
                thread::sleep(at.saturating_sub(o.at.elapsed()));
                o.answer(Err(Error::Failed("no trailer".into())))
            })
        };
        // taken before the wait, answered past the bound
        let (b, apply) = (ms(200), ms(5000));
        let o = Arc::new(Opening::new(Work::default()));
        assert!(o.take());
        let w = answered(o.clone(), b + ms(300));
        assert_eq!(o.wait(b, apply), Err(Error::Failed("no trailer".into())));
        assert!(o.at.elapsed() >= b + ms(300));
        w.join().unwrap();
        // taken while it waits (the window's pass on its thread, long before the bound), answered past the bound
        let (b, apply) = (ms(2000), ms(5000));
        let o = Arc::new(Opening::new(Work::default()));
        let (tx, rx) = std::sync::mpsc::channel();
        let x = o.clone();
        let w = thread::spawn(move || {
            tx.send(x.take()).unwrap();
            thread::sleep((b + ms(300)).saturating_sub(x.at.elapsed()));
            x.answer(Ok(()))
        });
        assert_eq!(o.wait(b, apply), Ok(()));
        assert!(o.at.elapsed() >= b + ms(300));
        assert!(rx.recv().unwrap(), "taken");
        w.join().unwrap();
        // not taken in time: given up at the bound, not after the time to carry it out; never taken afterwards
        let (b, apply) = (ms(200), ms(5000));
        let o = Opening::new(Work::default());
        assert!(matches!(o.wait(b, apply), Err(Error::Late(_))));
        assert!(o.at.elapsed() >= b && o.at.elapsed() < b + apply);
        assert!(!o.take(), "given up: never carried out");
        // taken, never answered
        let (b, apply) = (ms(100), ms(200));
        let o = Opening::new(Work::default());
        assert!(o.take());
        let e = o.wait(b, apply);
        assert!(
            matches!(&e, Err(Error::Failed(s)) if s.contains("may still open")),
            "{e:?}"
        );
        assert!(o.at.elapsed() >= b + apply);
        // answered at once
        let o = Opening::new(Work::default());
        assert!(o.take());
        o.answer(Ok(()));
        assert_eq!(o.wait(b, apply), Ok(()));
    }

    /// The app's own refusals, as the window's pass checks an open again and `state` reads them: a live output
    /// streaming the Viewer (`Busy`, named); the host's read roots not there yet or gone (`Closing`); a file outside
    /// them (`Failed`); a Grab still running of a player no longer shown, none (the runs on the player shown, its
    /// Grab still and the refusals under its lock: `library::tests::agent_open`). With nothing open (or a photo, a
    /// plain video: no player in the slot) the calls answer `Nothing`.
    #[test]
    fn refusals() {
        let w = Work {
            main: vec![PathBuf::from("/nowhere/VID_20260116_152935_00_603.insv")],
            lrv: None,
        };
        let v = Viewer::new(Slot::default(), || Some("RTMP".into()));
        let out = "x5desk's window is streaming this player; stop the output first (RTMP)";
        assert_eq!(v.may_open(&w), Err(Error::Busy(out.into())));
        assert_eq!(mp::Player::state(&v).streaming.as_deref(), Some("RTMP"));
        // the host's read roots: not set yet, gone, the file outside them
        let v = Viewer::new(Slot::default(), || None);
        assert_eq!(v.may_open(&w), Err(Error::Closing));
        v.roots(|| None);
        assert_eq!(v.may_open(&w), Err(Error::Closing));
        let v = Viewer::new(Slot::default(), || None);
        v.roots(|| Some(vec![std::env::temp_dir()]));
        assert!(matches!(v.may_open(&w), Err(Error::Failed(_))));
        // a Grab still running of a player no longer shown: not the Viewer's (one of the player shown: agent_open)
        let slot = Slot::default();
        let job = Arc::new(Item::bare(crate::export::St::Queued));
        slot.lock().unwrap().grab = Some((Weak::new(), job));
        let v = Viewer::new(slot.clone(), || None);
        v.roots(|| Some(vec![std::env::temp_dir()]));
        assert_eq!(mp::Player::state(&v), St::default());
        assert!(matches!(v.may_open(&w), Err(Error::Failed(_))));
        // nothing open
        use mp::Player as _;
        let x = Path::new("/nowhere/VID_20260116_152935_00_603.insv");
        assert_eq!(v.seek(x, 1.0), Err(Error::Nothing));
        assert_eq!(v.play(x), Err(Error::Nothing));
        assert_eq!(v.pause(x), Err(Error::Nothing));
        assert_eq!(v.view(x, &Aim::default()), Err(Error::Nothing));
        assert_eq!(v.settle(), Err(Error::Nothing));
        assert_eq!(v.frame(100), Err(Error::Nothing));
    }
}

//! The seam to x5desk's window's player (M4b): what the player tools (`open_file`, `seek`, `play`, `pause`, `set_view`,
//! `view_frame`; the `player` tier) ask of the Viewer, as plain data. Only a host of x5desk's window has one
//! ([`crate::host::Attach::player`]); the app implements [`Player`] over its Library's player, an X5 recording's (a
//! photo or a plain video is no recording here: [`St::open`] none). mcp decides every refusal from [`Player::state`] (a
//! live output streaming the Viewer, a run of the Viewer's that an open would end, nothing open; the window not on
//! screen is `Attach::shown`), checks the paths, settles the player through [`Player::settle`] within its own bounds,
//! and encodes and saves the frame; the app reports state and acts. Agents never write the window's state beyond the
//! player itself: an open is not added to the recents, switches no tab and raises no window; a view set is not saved.
//!
//! Threading: the host calls every method on a blocking thread of its runtime (`spawn_blocking`), never on the
//! window's UI thread, with no lock of its own held. An implementation locks the player as the live outputs' thread
//! does (`Arc<Mutex<Player>>`) and never waits for the window's frame, but for [`Player::open`], which goes through the
//! window's inbox (its `logic` pass, also while it is hidden) and returns within [`OPEN`] whatever the window does (an
//! open answered late is withdrawn: [`Player::open`]). A panic in a call reads as the call's failure. The host bounds
//! every call on its side too (a few seconds; an open [`OPEN`] and a few more; a frame 10 s): past that the tool
//! answers that the window is busy and the call, still holding its blocking thread, ends unseen; a few such calls at
//! most (the host makes no new one while they hang, so none waits in a queue to run later).

use cam::work::Work;
use std::{
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

/// How long [`Player::open`] may take at most, the window's pass included (the host gives up a few seconds later).
pub const OPEN: Duration = Duration::from_secs(20);

/// What a change answers once another open replaced the file it was asked for ([`Player::seek`]).
pub const ANOTHER: &str = "x5desk's Viewer shows another file now (the user or another agent opened it meanwhile): \
                           nothing changed; call again";

/// The Viewer's lens presets (the app's `player::Lens`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lens {
    TinyPlanet,
    Wide,
    Linear,
    Narrow,
}

impl Lens {
    pub const ALL: [Lens; 4] = [Lens::TinyPlanet, Lens::Wide, Lens::Linear, Lens::Narrow];

    /// Its name for agents.
    pub fn name(self) -> &'static str {
        match self {
            Lens::TinyPlanet => "tiny_planet",
            Lens::Wide => "wide",
            Lens::Linear => "linear",
            Lens::Narrow => "narrow",
        }
    }
}

/// How the Viewer shows the picture now (the app's `player::Eye` and its view): a lens preset with or without Dewarp,
/// or the whole sphere (`sphere`, the preset kept for the way back), looking at `yaw` (degrees, 0 to 360) and `pitch`
/// (−90 down to 90 up) with field of view `fov`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub lens: Lens,
    pub dewarp: bool,
    pub sphere: bool,
    pub yaw: f32,
    pub pitch: f32,
    pub fov: f32,
}

/// A change of the view (`set_view`); what is none stays. The app turns to a new preset or the sphere as its own
/// controls do (the yaw kept; the pitch and zoom too for Dewarp alone), then aims: the pitch and the field of view
/// held within the preset's ranges. mcp checks that something is asked and that the numbers are finite (as `f32`
/// too), the yaw wrapped into 0° to 360°, the pitch within ±90° and the field of view within 1° to 360°.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Aim {
    pub lens: Option<Lens>,
    pub sphere: Option<bool>,
    pub dewarp: Option<bool>,
    pub yaw: Option<f32>,
    pub pitch: Option<f32>,
    pub fov: Option<f32>,
}

/// The X5 recording open in the Viewer.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    /// the file it plays: the recording's first main file, or its `.lrv` while it plays the proxy (`proxy`); after
    /// [`Player::open`] exactly that `Work`'s path as mcp gave it (canonical), which `open_file` knows its open by
    pub path: PathBuf,
    pub proxy: bool,
    /// its length, its frames, its rate, the picture's equirect size (the trailer's lens square, twice as wide)
    pub duration_s: f64,
    pub frames: usize,
    pub fps: f64,
    pub size: [u32; 2],
    /// the frame shown, or the one a seek goes to, and its time from the first frame
    pub frame: usize,
    pub time_s: f64,
    pub playing: bool,
    pub look: Look,
    /// an agent's open opened it (the Viewer says so until the user opens another)
    pub by_agent: bool,
}

/// What the Viewer shows and what keeps agents' changes off, as the window has it now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct St {
    /// the X5 recording open; none: nothing, or a photo or plain video (no recording for the player tools)
    pub open: Option<Open>,
    /// a running live output shows the Viewer's player (`Pick::Player`): its name (RTMP, Syphon, OBS, …); every
    /// player-changing tool is refused meanwhile, `view_frame` not
    pub streaming: Option<String>,
    /// what of the Viewer's player runs that opening another file would end: a Deep Track run, auto framing's
    /// analysis, a frame grab; `open_file` is refused meanwhile
    pub running: Option<String>,
}

/// A frame as the Viewer shows it, drawn off the screen (the live outputs' draw: its view, its stabilisation, the
/// paused frame's RAFT stitch once there; never the privacy preview's blur, which is the user's), and what it is of,
/// read under the same lock as the draw (mcp names and answers the frame from these alone: an open or a view set
/// meanwhile, by another agent or the user, does not name it).
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// RGBA8, `w` × `h`, rows packed
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
    /// its number and time from the first frame
    pub frame: usize,
    pub time_s: f64,
    /// the paused frame's RAFT stitch (else the preview's stitch)
    pub raft: bool,
    /// the file playing ([`Open::path`]), whether it plays, the view it is drawn with
    pub path: PathBuf,
    pub playing: bool,
    pub look: Look,
}

/// Why the window's player did not do it.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// the Viewer has no X5 recording open (nothing, a photo, a plain video)
    Nothing,
    /// refused under the player's own lock for what mcp checks before (a live output began streaming the Viewer, a
    /// run began), in the app's words
    Busy(String),
    /// the window did not take it within its bound ([`OPEN`]): withdrawn, never done afterwards; what it says
    Late(String),
    /// the window is closing: nothing done
    Closing,
    /// anything else, in the app's words: a file that does not open, a frame that could not be drawn
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Nothing => {
                f.write_str("x5desk's Viewer shows no X5 recording: open_file opens one")
            }
            Error::Busy(w) | Error::Late(w) | Error::Failed(w) => f.write_str(w),
            Error::Closing => f.write_str(crate::host::CLOSING),
        }
    }
}

/// x5desk's window's player as the player tools drive it (module doc: who calls, on which threads).
pub trait Player: Send + Sync + 'static {
    /// What the Viewer shows and what keeps agents off now; quick (the player's lock only).
    fn state(&self) -> St;
    /// Opens recording `w` in the Viewer in place of what it shows: exactly the files mcp checked (paired by
    /// `cam::work::pair` as the Library pairs them, each canonical under the read roots), paired by nothing again (the
    /// player's own `Work`); not added to the recents, no tab switched, the window not raised; marked opened by an
    /// agent. Through the window's inbox; returns once the player is open (not yet settled: [`Player::settle`]),
    /// within [`OPEN`]. An open answered [`Error::Late`] is withdrawn, never carried out afterwards (the agent may
    /// open another file or retry; the user may have opened one): the window's taking the ask and its giving up at
    /// the bound decide in one step which came first (a flag both claim by a compare-exchange; a sender's
    /// `is_closed()` checked before the window applies it leaves a race), the window dropping an ask given up; one the
    /// window took is answered once applied (a short part of its pass, within the host's few seconds past [`OPEN`]).
    fn open(&self, w: &Work) -> Result<(), Error>;
    /// Shows the frame at `t` (seconds from the first frame; past the end: the last), as the seek bar does.
    ///
    /// This and the other changes name the file mcp checked (`on`, the [`Open::path`] it read): another open between
    /// that read and the change (the user's, another agent's) would have it land on a file the agent never saw, so
    /// the app refuses it under the player's lock unless the Viewer still shows that recording (`on` one of its files:
    /// a switch to or from its proxy meanwhile is the same recording), [`Error::Failed`] with [`ANOTHER`].
    fn seek(&self, on: &Path, t: f64) -> Result<(), Error>;
    /// Plays from the frame shown (from the start once at the end), its sound too.
    fn play(&self, on: &Path) -> Result<(), Error>;
    fn pause(&self, on: &Path) -> Result<(), Error>;
    /// Changes the view ([`Aim`]); not saved anywhere. What a view that follows a subject (tracking, auto framing)
    /// does then is the app's.
    fn view(&self, on: &Path, a: &Aim) -> Result<(), Error>;
    /// One step of the player from the calling thread (its tick, as the live outputs' thread runs it): whether it is
    /// settled, a frame shown and, paused, its RAFT stitch made (the first compiles GPU kernels: 9 to 17 s).
    fn settle(&self) -> Result<bool, Error>;
    /// The frame shown, drawn off the screen with its long side `long` px in the Viewer's shape (the sphere 2:1), with
    /// what it is of ([`Frame`]); mcp shrinks a larger one. Called once [`Player::settle`] said so.
    fn frame(&self, long: u32) -> Result<Frame, Error>;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{
        path::Path,
        sync::{
            Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        },
    };

    /// A player that plays a 10 s, 300-frame recording of what it opens, its state set by the tests: its calls
    /// listed (`open <first file>`, `seek <t>`, `play`, `pause`, `view <aim>`, `settle`, `frame <long>`), the files of
    /// its last open kept (`opened`), not settled for the first `unsettled` steps (`usize::MAX`: never), its frames
    /// `size` big, a call failing with `fail` once, the call `stall` names (`state` and `settle` too) sleeping once
    /// before it answers, the next listed call panicking once `panic` is set, the Viewer showing what `swap` holds
    /// once the call it names (`state` once read, `frame` once drawn, `settle`, `seek` once sought) ran (another's
    /// open meanwhile; none: a photo), its listed calls hanging while `block` is set (a player stuck). A change naming
    /// another file than the one open is refused as the app refuses it ([`ANOTHER`]), after it is listed.
    pub(crate) struct Fake {
        pub st: Mutex<St>,
        pub calls: Mutex<Vec<String>>,
        pub opened: Mutex<Option<Work>>,
        pub unsettled: AtomicUsize,
        pub size: Mutex<[u32; 2]>,
        pub fail: Mutex<Option<Error>>,
        pub stall: Mutex<Option<(&'static str, Duration)>>,
        pub panic: AtomicBool,
        pub swap: Mutex<Option<(&'static str, Option<Open>)>>,
        pub block: AtomicBool,
    }

    impl Fake {
        pub(crate) fn new() -> Fake {
            Fake {
                st: Mutex::default(),
                calls: Mutex::default(),
                opened: Mutex::default(),
                unsettled: AtomicUsize::new(0),
                size: Mutex::new([2400, 1350]),
                fail: Mutex::default(),
                stall: Mutex::default(),
                panic: AtomicBool::new(false),
                swap: Mutex::default(),
                block: AtomicBool::new(false),
            }
        }

        /// The calls but `settle` (the host repeats those).
        pub(crate) fn calls(&self) -> Vec<String> {
            let v = self.calls.lock().unwrap();
            v.iter().filter(|c| *c != "settle").cloned().collect()
        }

        /// Sleeps once if `stall` names call `n`.
        fn stalls(&self, n: &str) {
            let d = {
                let mut s = self.stall.lock().unwrap();
                match *s {
                    Some((m, d)) if m == n => s.take().map(|_| d),
                    _ => None,
                }
            };
            if let Some(d) = d {
                std::thread::sleep(d)
            }
        }

        /// The Viewer shows what `swap` holds if it names call `n`.
        fn swaps(&self, n: &str) {
            let mut s = self.swap.lock().unwrap();
            if s.as_ref().is_some_and(|(m, _)| *m == n) {
                self.st.lock().unwrap().open = s.take().and_then(|(_, o)| o)
            }
        }

        fn call(&self, c: String) -> Result<(), Error> {
            let n = c.split(' ').next().unwrap_or_default().to_string();
            self.calls.lock().unwrap().push(c);
            self.stalls(&n);
            while self.block.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(5))
            }
            if self.panic.swap(false, Relaxed) {
                panic!("the fake player's {n} panics");
            }
            match self.fail.lock().unwrap().take() {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }

        /// The recording open, as `f` changes it, if it is the file `on` the change names (the app's check: none
        /// changed else).
        fn with(&self, on: &Path, f: impl FnOnce(&mut Open)) -> Result<(), Error> {
            let mut s = self.st.lock().unwrap();
            let o = s.open.as_mut().ok_or(Error::Nothing)?;
            if o.path != on {
                return Err(Error::Failed(ANOTHER.into()));
            }
            f(o);
            Ok(())
        }
    }

    /// A recording at frame 0, paused, Linear with Dewarp looking ahead.
    pub(crate) fn open(p: &Path, by_agent: bool) -> Open {
        Open {
            path: p.to_path_buf(),
            proxy: false,
            duration_s: 10.0,
            frames: 300,
            fps: 30.0,
            size: [7680, 3840],
            frame: 0,
            time_s: 0.0,
            playing: false,
            look: Look {
                lens: Lens::Linear,
                dewarp: true,
                sphere: false,
                yaw: 0.0,
                pitch: 0.0,
                fov: 100.0,
            },
            by_agent,
        }
    }

    impl Player for Fake {
        fn state(&self) -> St {
            self.stalls("state");
            let st = self.st.lock().unwrap().clone();
            self.swaps("state");
            st
        }
        fn open(&self, w: &Work) -> Result<(), Error> {
            let p = w.main.first().or(w.lrv.as_ref()).ok_or(Error::Nothing)?;
            self.call(format!("open {}", p.display()))?;
            *self.opened.lock().unwrap() = Some(w.clone());
            self.st.lock().unwrap().open = Some(open(p, true));
            Ok(())
        }
        fn seek(&self, on: &Path, t: f64) -> Result<(), Error> {
            self.call(format!("seek {t}"))?;
            let r = self.with(on, |o| {
                o.frame = ((t * o.fps) as usize).min(o.frames - 1);
                o.time_s = o.frame as f64 / o.fps;
            });
            self.swaps("seek");
            r
        }
        fn play(&self, on: &Path) -> Result<(), Error> {
            self.call("play".into())?;
            self.with(on, |o| o.playing = true)
        }
        fn pause(&self, on: &Path) -> Result<(), Error> {
            self.call("pause".into())?;
            self.with(on, |o| o.playing = false)
        }
        fn view(&self, on: &Path, a: &Aim) -> Result<(), Error> {
            self.call(format!("view {a:?}"))?;
            self.with(on, |o| {
                let l = &mut o.look;
                l.lens = a.lens.unwrap_or(l.lens);
                l.sphere = a.sphere.unwrap_or(l.sphere && a.lens.is_none());
                l.dewarp = a.dewarp.unwrap_or(l.dewarp);
                l.yaw = a.yaw.map_or(l.yaw, |y| y.rem_euclid(360.0));
                l.pitch = a.pitch.unwrap_or(l.pitch);
                // Linear's range
                l.fov = a.fov.map_or(l.fov, |f| f.clamp(50.0, 140.0));
            })
        }
        fn settle(&self) -> Result<bool, Error> {
            self.calls.lock().unwrap().push("settle".into());
            self.stalls("settle");
            self.swaps("settle");
            if self.st.lock().unwrap().open.is_none() {
                return Err(Error::Nothing);
            }
            let n = self.unsettled.load(Relaxed);
            if n == usize::MAX {
                return Ok(false);
            }
            Ok(self.unsettled.fetch_sub(n.min(1), Relaxed) == 0)
        }
        fn frame(&self, long: u32) -> Result<Frame, Error> {
            self.call(format!("frame {long}"))?;
            let o = self.st.lock().unwrap().open.clone().ok_or(Error::Nothing)?;
            let [w, h] = *self.size.lock().unwrap();
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    rgba.extend([(x * 255 / w) as u8, (y * 255 / h) as u8, 128, 255]);
                }
            }
            self.swaps("frame");
            Ok(Frame {
                rgba,
                w,
                h,
                frame: o.frame,
                time_s: o.time_s,
                raft: !o.playing,
                path: o.path,
                playing: o.playing,
                look: o.look,
            })
        }
    }
}

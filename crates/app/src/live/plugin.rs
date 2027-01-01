//! macOS and Windows: our OBS plugin, which X5Desk carries (macOS: `x5desk-obs.plugin`, signed, in X5Desk.app;
//! Windows: `x5desk-obs.dll` beside x5desk.exe), and its copy in OBS's plugin folder (macOS: the user's,
//! `~/Library/Application Support/obs-studio/plugins`; Windows: the machine's, `C:\ProgramData\obs-studio\plugins`, the
//! only one OBS looks in there). The OBS card says whether OBS has it and of which build, and installs it: a copy
//! beside the old one, swapped in by renames, so a binary OBS has mapped is never written in place. Reading the state
//! and the copy run on threads of their own, never the UI's; OBS loads the plugin at its start.

use super::note;
use crate::{l10n::t, theme::*};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod win;
#[cfg(target_os = "macos")]
use mac::*;
#[cfg(windows)]
use win::*;

/// The state is read again this often while the card shows: OBS's copy may change behind us (the script's install).
const AGAIN: Duration = Duration::from_secs(5);

/// A process's id.
#[cfg(target_os = "macos")]
type Pid = i32;
#[cfg(windows)]
type Pid = u32;

/// What OBS has of the plugin X5Desk carries; the versions as the card names them.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// X5Desk carries none: a dev run without the script's bundle
    None,
    /// OBS hasn't it; ours is this version
    Missing(String),
    /// OBS has ours, this version
    Current(String),
    /// OBS has another build: theirs, ours
    Outdated(String, String),
}

/// `ours` (None: X5Desk carries none) against OBS's copy at `theirs`, by their builds; a bundle without a version has
/// "?", never current.
pub fn state(ours: Option<&Path>, theirs: &Path) -> State {
    let Some(o) = ours else {
        return State::None;
    };
    let v = |b: &Path| version(b).unwrap_or_else(|| ("?".into(), "?".into()));
    let (ob, os) = v(o);
    if theirs.symlink_metadata().is_err() {
        return State::Missing(os);
    }
    match v(theirs) {
        (tb, _) if tb == ob && ob != "?" => State::Current(os),
        (_, ts) => State::Outdated(ts, os),
    }
}

/// The card's line for `s`, and its button: Install in OBS, Update in OBS, Reinstall (small), none.
pub fn line(s: &State) -> (String, Option<&'static str>) {
    match s {
        State::None => (
            tr!(
                "No OBS plugin here to install: {script} builds it",
                script = SCRIPT
            ),
            None,
        ),
        State::Missing(v) => (
            tr!(
                "OBS doesn't have the plugin yet: {file} {version}",
                file = BUNDLE,
                version = v
            ),
            Some("Install in OBS"),
        ),
        State::Current(v) => (
            tr!(
                "OBS has the plugin: {file} {version}",
                file = BUNDLE,
                version = v
            ),
            Some("Reinstall"),
        ),
        State::Outdated(have, ours) => (
            tr!(
                "OBS has {file} {have}; this X5Desk carries {ours}",
                file = BUNDLE,
                have,
                ours
            ),
            Some("Update in OBS"),
        ),
    }
}

/// What a [`Plug`] does, a test's own: where ours and OBS's copy are ([`ours`], [`theirs`]), the copy ([`install`]),
/// OBS's processes ([`obs_pids`]). Called on the Plug's threads only.
struct How {
    paths: Box<dyn Fn() -> (Option<PathBuf>, Option<PathBuf>) + Send + Sync>,
    copy: Box<Copies>,
    pids: Box<dyn Fn() -> Vec<Pid> + Send + Sync>,
}

/// [`install`] or a test's stand-in.
type Copies = dyn Fn(&Path, &Path) -> Result<(), String> + Send + Sync;

/// The OBS card's plugin line: what its threads found, when the state was last read, what it does.
pub struct Plug {
    sh: Arc<Mutex<Ps>>,
    at: Option<Instant>,
    how: Arc<How>,
}

#[derive(Default)]
struct Ps {
    /// the state and OBS's copy as last read (both None: no home); None before the first read
    read: Option<(Option<State>, Option<PathBuf>)>,
    /// an install runs
    busy: bool,
    /// a read runs
    reading: bool,
    /// installs begun: a read begun before one keeps what it found to itself
    n: u64,
    /// the last install's outcome: OBS's processes then (they load the old one until restarted), or why it failed
    done: Option<Result<Vec<Pid>, String>>,
}

impl Plug {
    pub fn new() -> Plug {
        Plug::with(How {
            paths: Box::new(|| (ours(), theirs())),
            copy: Box::new(install),
            pids: Box::new(obs_pids),
        })
    }

    /// Reads nothing yet: the card's first frame does, on a thread.
    fn with(how: How) -> Plug {
        Plug {
            sh: Default::default(),
            at: None,
            how: Arc::new(how),
        }
    }

    /// Reads the state on a thread of its own (not while an install or a read runs); and once the OBS that ran at the
    /// last install is gone (quit or restarted), the note to restart it goes. The card repaints when it changed.
    fn check(&mut self, ctx: &egui::Context) {
        self.at = Some(Instant::now());
        let n = {
            let mut s = self.sh.lock().unwrap();
            if s.busy || s.reading {
                return;
            }
            s.reading = true;
            s.n
        };
        let (sh, how, ctx) = (self.sh.clone(), self.how.clone(), ctx.clone());
        let r = thread::Builder::new()
            .name("obs plugin check".into())
            .spawn(move || {
                let (src, dest) = (how.paths)();
                let st = dest.as_deref().map(|d| state(src.as_deref(), d));
                let ran = match &sh.lock().unwrap().done {
                    Some(Ok(p)) => p.clone(),
                    _ => vec![],
                };
                let gone = !ran.is_empty() && !(how.pids)().iter().any(|p| ran.contains(p));
                let mut s = sh.lock().unwrap();
                s.reading = false;
                if s.n != n {
                    return;
                }
                let new = Some((st, dest));
                let mut changed = s.read != new;
                s.read = new;
                if gone && matches!(&s.done, Some(Ok(p)) if *p == ran) {
                    (s.done, changed) = (None, true);
                }
                drop(s);
                if changed {
                    ctx.request_repaint();
                }
            });
        if r.is_err() {
            self.sh.lock().unwrap().reading = false;
        }
    }

    /// The line and its button on the OBS card; the state read again every `AGAIN`. Nothing before the first read.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        if self.at.is_none_or(|t| t.elapsed() >= AGAIN) {
            self.check(ui.ctx());
        }
        let (read, busy, done) = {
            let s = self.sh.lock().unwrap();
            (s.read.clone(), s.busy, s.done.clone())
        };
        let Some(read) = read else { return };
        let (Some(state), Some(dest)) = read else {
            note(ui, t("No home folder (HOME) for OBS's plugins"), QUIET);
            return;
        };
        let (l, act) = line(&state);
        let c = match state {
            State::Current(_) => SECOND,
            _ => QUIET,
        };
        note(ui, &l, c);
        match &done {
            Some(Ok(p)) if !p.is_empty() && matches!(state, State::Current(_)) => note(
                ui,
                t("Installed while OBS ran: restart OBS to load it."),
                SECOND,
            ),
            Some(Err(e)) => note(ui, &tr!("Install in OBS failed: {e}", e), DANGER),
            _ => {}
        }
        let Some(act) = act else { return };
        let tip = tr!(
            "Copies {file} into OBS's plugin folder, {dir}",
            file = BUNDLE,
            dir = dest.parent().unwrap_or(&dest).display()
        );
        let r = match busy {
            true => btn(ui, None, "Installing…", false, false, None, false),
            false if act == "Reinstall" => crate::export::sheet::small(ui, act, true),
            false => btn(ui, None, act, false, false, None, true),
        };
        if r.on_hover_text(tip).clicked() && !busy {
            self.install(ui.ctx().clone());
        }
    }

    /// Installs on a thread of its own, then reads the state and which OBS ran; the card repaints when it is done.
    fn install(&mut self, ctx: egui::Context) {
        {
            let mut s = self.sh.lock().unwrap();
            if s.busy {
                return;
            }
            (s.busy, s.done, s.n) = (true, None, s.n + 1);
        }
        let (sh, how) = (self.sh.clone(), self.how.clone());
        let r = thread::Builder::new()
            .name("obs plugin install".into())
            .spawn(move || {
                let (src, dest) = (how.paths)();
                let done = match (&src, &dest) {
                    (Some(s), Some(d)) => (how.copy)(s, d).map(|()| (how.pids)()),
                    (None, _) => Err(t("X5Desk carries no OBS plugin").to_owned()),
                    (_, None) => Err(t("No home folder (HOME) for OBS's plugins").to_owned()),
                };
                let st = dest.as_deref().map(|d| state(src.as_deref(), d));
                let mut s = sh.lock().unwrap();
                (s.busy, s.done, s.read) = (false, Some(done), Some((st, dest)));
                drop(s);
                ctx.request_repaint();
            });
        if let Err(e) = r {
            let mut s = self.sh.lock().unwrap();
            (s.busy, s.done) = (false, Some(Err(e.to_string())));
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests;

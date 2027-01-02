//! macOS: our OBS plugin, `x5desk-obs.plugin`, which x5desk.app carries signed, and its copy in OBS's plugin folder
//! (`~/Library/Application Support/obs-studio/plugins`). The OBS card says whether OBS has it and of which build
//! (CFBundleVersion), and installs it: a copy without quarantine beside the old one, swapped in by renames, so a signed
//! binary OBS has mapped is never written in place. Reading the state and the copy run on threads of their own, never
//! the UI's; OBS loads the plugin at its start.

use super::note;
use crate::{l10n::t, theme::*};
// plutil, ditto and the OBS lookups get none of the window's sockets
use child::Only;
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

/// The bundle's name, in x5desk.app and in OBS's plugin folder.
pub const BUNDLE: &str = "x5desk-obs.plugin";
/// The script that builds it (a dev run's card names it).
pub const SCRIPT: &str = "packaging/macos/obs-plugin.sh";
/// The state is read again this often while the card shows: OBS's copy may change behind us (the script's install).
const AGAIN: Duration = Duration::from_secs(5);

/// Where the script puts the bundle by default: this checkout's target/obs-plugin, fixed at build time (dev builds and
/// tests), as `live::syphon::dev`.
pub fn dev() -> PathBuf {
    let ws = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2);
    ws.unwrap_or(Path::new("/"))
        .join("target/obs-plugin")
        .join(BUNDLE)
}

/// The plugin x5desk carries: in x5desk.app's Contents/PlugIns, then its Contents/Resources (the binary is in
/// Contents/MacOS), then at `$X5DESK_OBS_PLUGIN` (a .plugin), then where the script builds it ([`dev`]); the first
/// that has an Info.plist.
pub fn ours() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    let env = std::env::var_os("X5DESK_OBS_PLUGIN").map(PathBuf::from);
    find(exe.as_deref(), env, dev())
}

/// [`ours`] for a binary at `exe`.
fn find(exe: Option<&Path>, env: Option<PathBuf>, dev: PathBuf) -> Option<PathBuf> {
    let contents = exe.and_then(|e| e.parent()?.parent());
    let app = (contents.into_iter())
        .flat_map(|c| ["PlugIns", "Resources"].map(|d| c.join(d).join(BUNDLE)));
    app.chain(env).chain([dev]).find(|b| plist(b).is_file())
}

/// The home OBS's folders are in: the app's (`$CFFIXED_USER_HOME`, which OBS's Cocoa follows too, else `$HOME`), never
/// the user database's, so a run with a home of its own (the tests) installs there.
fn home() -> Option<PathBuf> {
    (["CFFIXED_USER_HOME", "HOME"].into_iter())
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|h| h.is_absolute())
}

/// OBS's copy under `home`: `Library/Application Support/obs-studio/plugins/x5desk-obs.plugin`.
pub fn at(home: &Path) -> PathBuf {
    home.join("Library/Application Support/obs-studio/plugins")
        .join(BUNDLE)
}

/// OBS's copy in this run's home ([`at`]).
pub fn theirs() -> Option<PathBuf> {
    home().map(|h| at(&h))
}

fn plist(b: &Path) -> PathBuf {
    b.join("Contents/Info.plist")
}

/// A bundle's version: its build (CFBundleVersion), which tells whether OBS has ours, and how the card names it, its
/// CFBundleShortVersionString before the build ("0.1.0 (20261206.143240)"). A binary Info.plist is read through
/// plutil, a process: never call this on the UI thread.
pub fn version(b: &Path) -> Option<(String, String)> {
    let p = plist(b);
    let d = std::fs::read(&p).ok()?;
    let x = match String::from_utf8(d) {
        Ok(s) if !s.starts_with("bplist") => s,
        _ => {
            let o = Command::new("/usr/bin/plutil")
                .stdio_only()
                .args(["-convert", "xml1", "-o", "-"])
                .arg(&p)
                .output()
                .ok()?;
            o.status.success().then_some(())?;
            String::from_utf8(o.stdout).ok()?
        }
    };
    let build = xml(&x, "CFBundleVersion")?;
    let shown = match xml(&x, "CFBundleShortVersionString") {
        Some(s) if s != build => format!("{s} ({build})"),
        _ => build.clone(),
    };
    Some((build, shown))
}

/// The string of `key` in an XML plist.
fn xml(s: &str, key: &str) -> Option<String> {
    let k = format!("<key>{key}</key>");
    let r = s[s.find(&k)? + k.len()..]
        .trim_start()
        .strip_prefix("<string>")?;
    let v = r[..r.find("</string>")?].trim();
    (!v.is_empty()).then(|| v.to_owned())
}

/// What OBS has of the plugin x5desk carries; the versions as the card names them.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// x5desk carries none: a dev run without the script's bundle
    None,
    /// OBS hasn't it; ours is this version
    Missing(String),
    /// OBS has ours, this version
    Current(String),
    /// OBS has another build: theirs, ours
    Outdated(String, String),
}

/// `ours` (None: x5desk carries none) against OBS's copy at `theirs`, by their builds; a bundle without a version has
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

/// Installs begun in this process: each one's siblings have names of their own, so what an earlier one couldn't
/// remove (an immutable file in OBS's old bundle) never stands in a later one's way.
static RUNS: AtomicU64 = AtomicU64::new(0);

/// Copies `ours` to `theirs`, in OBS's plugin folder (made if missing): `ditto --noqtn` into a sibling, its quarantine
/// removed (a quarantined x5desk.app's would make macOS refuse the plugin), then the old bundle renamed aside, the new
/// one renamed into place and the old one removed. A signed binary OBS has mapped is never written in place. On an
/// error the sibling goes and OBS's copy stays as it was; what earlier installs left (killed midway) goes first.
pub fn install(ours: &Path, theirs: &Path) -> Result<(), String> {
    let dir = theirs
        .parent()
        .ok_or_else(|| t("no folder for OBS's plugins").to_owned())?;
    let io = |p: &Path, e: std::io::Error| tr!("{path}: {e}", path = p.display(), e);
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    let (pid, n) = (std::process::id(), RUNS.fetch_add(1, Relaxed));
    let (new, old) = (
        dir.join(format!(".{BUNDLE}.new-{pid}-{n}")),
        dir.join(format!(".{BUNDLE}.old-{pid}-{n}")),
    );
    for p in [&new, &old] {
        rm(p).map_err(|e| io(p, e))?;
    }
    tidy(dir);
    let o = Command::new("/usr/bin/ditto")
        .stdio_only()
        .arg("--noqtn")
        .arg(ours)
        .arg(&new)
        .output()
        .map_err(|e| tr!("ditto: {e}", e))?;
    if !o.status.success() {
        let _ = rm(&new);
        // its message starts with its name already
        let e = String::from_utf8_lossy(&o.stderr);
        let e = e.trim();
        let e = e.strip_prefix("ditto: ").unwrap_or(e);
        return Err(tr!("ditto: {e}", e));
    }
    if let Err(e) = unquarantine(&new) {
        let _ = rm(&new);
        return Err(io(&new, e));
    }
    let had = theirs.symlink_metadata().is_ok();
    if had && let Err(e) = std::fs::rename(theirs, &old) {
        let _ = rm(&new);
        return Err(io(theirs, e));
    }
    if let Err(e) = std::fs::rename(&new, theirs) {
        if had {
            let _ = std::fs::rename(&old, theirs);
        }
        let _ = rm(&new);
        return Err(io(theirs, e));
    }
    // the new one is in place: a leftover (not named *.plugin) OBS doesn't load
    let _ = rm(&old);
    Ok(())
}

/// The pid in the name of what an install leaves beside OBS's copy while it runs, `.x5desk-obs.plugin.new-<pid>-<n>`
/// or `.old-<pid>-<n>` (`n`: the process's install, [`RUNS`]).
fn left(name: &str) -> Option<i32> {
    let r = name.strip_prefix('.')?.strip_prefix(BUNDLE)?;
    let r = (r.strip_prefix(".new-")).or_else(|| r.strip_prefix(".old-"))?;
    let (pid, n) = r.split_once('-')?;
    n.parse::<u64>().ok()?;
    pid.parse().ok().filter(|&p| p > 0)
}

/// Removes in `dir` what installs of processes now gone left ([`left`]); another running x5desk's is left alone.
fn tidy(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(left) else {
            continue;
        };
        // SAFETY: signal 0 sends nothing; EPERM: the process runs as someone else
        let gone = unsafe { libc::kill(pid, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone {
            let _ = rm(&e.path());
        }
    }
}

/// Removes com.apple.quarantine from `p` and all it holds (links not followed). ditto's `--noqtn` leaves it on the
/// files: on APFS it clones them, attributes and all (measured on macOS 27.2, even with `--noextattr`).
fn unquarantine(p: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes())?;
    // SAFETY: both are NUL-terminated strings that outlive the call
    let r = unsafe {
        libc::removexattr(
            c.as_ptr(),
            c"com.apple.quarantine".as_ptr(),
            libc::XATTR_NOFOLLOW,
        )
    };
    let e = std::io::Error::last_os_error();
    if r != 0 && e.raw_os_error() != Some(libc::ENOATTR) {
        return Err(e);
    }
    if p.symlink_metadata()?.is_dir() {
        for f in std::fs::read_dir(p)? {
            unquarantine(&f?.path())?;
        }
    }
    Ok(())
}

/// Removes `p`, a bundle or a file, if it is there.
fn rm(p: &Path) -> std::io::Result<()> {
    match p.symlink_metadata() {
        Err(_) => Ok(()),
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
    }
}

/// OBS's processes: those of its bundle identifier (lsappinfo) and those named OBS (pgrep); none while it doesn't
/// run. Two processes: never on the UI thread.
pub fn obs_pids() -> Vec<i32> {
    let out = |c: &str, a: &[&str]| {
        (Command::new(c).stdio_only().args(a).output().ok())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    let app = out(
        "/usr/bin/lsappinfo",
        &["info", "-only", "pid", "com.obsproject.obs-studio"],
    );
    pids(&app, &out("/usr/bin/pgrep", &["-x", "OBS"]))
}

/// The pids in lsappinfo's `info -only pid` output ("pid = 123") and pgrep's (one a line), each once.
fn pids(lsappinfo: &str, pgrep: &str) -> Vec<i32> {
    let num = |s: &str| {
        let d = s.trim_start();
        d[..d.find(|c: char| !c.is_ascii_digit()).unwrap_or(d.len())]
            .parse()
            .ok()
    };
    let app = lsappinfo.split("pid =").skip(1).filter_map(num);
    let mut v: Vec<i32> = app.chain(pgrep.lines().filter_map(num)).collect();
    v.sort_unstable();
    v.dedup();
    v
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
                "OBS has {file} {have}; this x5desk carries {ours}",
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
    pids: Box<dyn Fn() -> Vec<i32> + Send + Sync>,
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
    done: Option<Result<Vec<i32>, String>>,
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
                    (None, _) => Err(t("x5desk carries no OBS plugin").to_owned()),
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

#[cfg(test)]
mod tests;

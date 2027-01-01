//! macOS: the plugin is a signed bundle, copied by `ditto`, its build in its Info.plist.

use crate::l10n::t;
// plutil, ditto and the OBS lookups get none of the window's sockets
use child::Only;
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// The bundle's name, in X5Desk.app and in OBS's plugin folder.
pub(super) const BUNDLE: &str = "x5desk-obs.plugin";
/// The script that builds it (a dev run's card names it).
pub(super) const SCRIPT: &str = "packaging/macos/obs-plugin.sh";
/// Where the script puts the bundle by default: this checkout's target/obs-plugin, fixed at build time (dev builds and
/// tests), as `live::syphon::dev`.
pub(super) fn dev() -> PathBuf {
    let ws = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2);
    ws.unwrap_or(Path::new("/"))
        .join("target/obs-plugin")
        .join(BUNDLE)
}

/// The plugin X5Desk carries: in X5Desk.app's Contents/PlugIns, then its Contents/Resources (the binary is in
/// Contents/MacOS), then at `$X5DESK_OBS_PLUGIN` (a .plugin), then where the script builds it ([`dev`]); the first
/// that has an Info.plist.
pub(super) fn ours() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    let env = std::env::var_os("X5DESK_OBS_PLUGIN").map(PathBuf::from);
    find(exe.as_deref(), env, dev())
}

/// [`ours`] for a binary at `exe`.
pub(super) fn find(exe: Option<&Path>, env: Option<PathBuf>, dev: PathBuf) -> Option<PathBuf> {
    let contents = exe.and_then(|e| e.parent()?.parent());
    let app = (contents.into_iter())
        .flat_map(|c| ["PlugIns", "Resources"].map(|d| c.join(d).join(BUNDLE)));
    app.chain(env).chain([dev]).find(|b| plist(b).is_file())
}

/// The home OBS's folders are in: the app's (`$CFFIXED_USER_HOME`, which OBS's Cocoa follows too, else `$HOME`), never
/// the user database's, so a run with a home of its own (the tests) installs there.
pub(super) fn home() -> Option<PathBuf> {
    (["CFFIXED_USER_HOME", "HOME"].into_iter())
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|h| h.is_absolute())
}

/// OBS's copy under `home`: `Library/Application Support/obs-studio/plugins/x5desk-obs.plugin`.
pub(super) fn at(home: &Path) -> PathBuf {
    home.join("Library/Application Support/obs-studio/plugins")
        .join(BUNDLE)
}

/// OBS's copy in this run's home ([`at`]).
pub(super) fn theirs() -> Option<PathBuf> {
    home().map(|h| at(&h))
}

pub(super) fn plist(b: &Path) -> PathBuf {
    b.join("Contents/Info.plist")
}

/// A bundle's version: its build (CFBundleVersion), which tells whether OBS has ours, and how the card names it, its
/// CFBundleShortVersionString before the build ("0.1.0 (20261206.143240)"). A binary Info.plist is read through
/// plutil, a process: never call this on the UI thread.
pub(super) fn version(b: &Path) -> Option<(String, String)> {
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
pub(super) fn xml(s: &str, key: &str) -> Option<String> {
    let k = format!("<key>{key}</key>");
    let r = s[s.find(&k)? + k.len()..]
        .trim_start()
        .strip_prefix("<string>")?;
    let v = r[..r.find("</string>")?].trim();
    (!v.is_empty()).then(|| v.to_owned())
}

/// Installs begun in this process: each one's siblings have names of their own, so what an earlier one couldn't
/// remove (an immutable file in OBS's old bundle) never stands in a later one's way.
pub(super) static RUNS: AtomicU64 = AtomicU64::new(0);

/// Copies `ours` to `theirs`, in OBS's plugin folder (made if missing): `ditto --noqtn` into a sibling, its quarantine
/// removed (a quarantined X5Desk.app's would make macOS refuse the plugin), then the old bundle renamed aside, the new
/// one renamed into place and the old one removed. A signed binary OBS has mapped is never written in place. On an
/// error the sibling goes and OBS's copy stays as it was; what earlier installs left (killed midway) goes first.
pub(super) fn install(ours: &Path, theirs: &Path) -> Result<(), String> {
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
pub(super) fn left(name: &str) -> Option<i32> {
    let r = name.strip_prefix('.')?.strip_prefix(BUNDLE)?;
    let r = (r.strip_prefix(".new-")).or_else(|| r.strip_prefix(".old-"))?;
    let (pid, n) = r.split_once('-')?;
    n.parse::<u64>().ok()?;
    pid.parse().ok().filter(|&p| p > 0)
}

/// Removes in `dir` what installs of processes now gone left ([`left`]); another running X5Desk's is left alone.
pub(super) fn tidy(dir: &Path) {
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
pub(super) fn unquarantine(p: &Path) -> std::io::Result<()> {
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
pub(super) fn rm(p: &Path) -> std::io::Result<()> {
    match p.symlink_metadata() {
        Err(_) => Ok(()),
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
    }
}

/// OBS's processes: those of its bundle identifier (lsappinfo) and those named OBS (pgrep); none while it doesn't
/// run. Two processes: never on the UI thread.
pub(super) fn obs_pids() -> Vec<i32> {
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
pub(super) fn pids(lsappinfo: &str, pgrep: &str) -> Vec<i32> {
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

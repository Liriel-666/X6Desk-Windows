//! Windows: the plugin is one DLL. OBS looks for it in `%ProgramData%\obs-studio\plugins\x5desk-obs\bin\64bit`: the
//! place OBS 32 reads and OBS 33 still does, for every user of the machine (a portable OBS reads its own `obs-plugins`
//! only). Windows lets every user make files and folders under `C:\ProgramData`, so installing needs no administrator
//! rights, unless another user, or an installer with such rights, put a copy there first.

use crate::l10n::t;
use std::{
    hash::Hasher,
    io::ErrorKind,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
};

/// The DLL's name, beside x5desk.exe and in OBS's plugin folder: OBS names the module after it.
pub(super) const BUNDLE: &str = "x5desk-obs.dll";
/// What builds it (a dev run's card names it).
pub(super) const SCRIPT: &str = "cargo build --release -p obs";

/// The plugin X5Desk carries: beside x5desk.exe, then at `$X5DESK_OBS_PLUGIN` (a .dll), then where cargo builds it,
/// `x5desk_obs.dll` beside x5desk.exe.
pub(super) fn ours() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    let env = std::env::var_os("X5DESK_OBS_PLUGIN").map(PathBuf::from);
    find(exe.as_deref()?.parent()?, env)
}

/// [`ours`] for a binary in `dir`.
fn find(dir: &Path, env: Option<PathBuf>) -> Option<PathBuf> {
    ([
        Some(dir.join(BUNDLE)),
        env,
        Some(dir.join("x5desk_obs.dll")),
    ]
    .into_iter())
    .flatten()
    .find(|p| p.is_file())
}

/// OBS's copy under `data`, the machine's ProgramData.
fn at(data: &Path) -> PathBuf {
    data.join(r"obs-studio\plugins\x5desk-obs\bin\64bit")
        .join(BUNDLE)
}

/// OBS's copy. OBS asks the shell for the folder, which `%ProgramData%` names too.
pub(super) fn theirs() -> Option<PathBuf> {
    let d = std::env::var_os("ProgramData").map(PathBuf::from);
    Some(at(&d
        .filter(|d| d.is_absolute())
        .unwrap_or(r"C:\ProgramData".into())))
}

/// A DLL's build, by its bytes, and how the card names it: it has no version resource, and nothing else in it tells one
/// build from another. SipHash with fixed keys: the same in every run.
pub(super) fn version(b: &Path) -> Option<(String, String)> {
    let d = std::fs::read(b).ok().filter(|d| !d.is_empty())?;
    #[allow(deprecated)]
    let mut h = std::hash::SipHasher::new();
    h.write(&d);
    let v = format!("{:016x}", h.finish());
    let shown = format!("({})", &v[..8]);
    Some((v, shown))
}

/// Installs begun in this process: each one's siblings have names of their own.
static RUNS: AtomicU64 = AtomicU64::new(0);

/// Copies `ours` to `theirs` in OBS's plugin folder (made if missing): the bytes into a sibling, without the mark of a
/// downloaded file that a system copy would keep, then the old DLL renamed aside (Windows allows that while OBS has it
/// loaded, though neither writing nor removing it), the new one renamed into place and the old one removed, or by a
/// later install once OBS let go of it. On an error the sibling goes and OBS's copy stays as it was.
pub(super) fn install(ours: &Path, theirs: &Path) -> Result<(), String> {
    let dir = theirs
        .parent()
        .ok_or_else(|| t("no folder for OBS's plugins").to_owned())?;
    let io = |p: &Path, e: std::io::Error| match e.kind() {
        ErrorKind::PermissionDenied => tr!(
            "{path}: {e} Another user or an administrator put it there: an administrator can replace it.",
            path = p.display(),
            e
        ),
        _ => tr!("{path}: {e}", path = p.display(), e),
    };
    let d = std::fs::read(ours).map_err(|e| io(ours, e))?;
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    tidy(dir);
    let (pid, n) = (std::process::id(), RUNS.fetch_add(1, Relaxed));
    let [new, old] = ["new", "old"].map(|w| dir.join(format!(".{BUNDLE}.{w}-{pid}-{n}")));
    if let Err(e) = std::fs::write(&new, d) {
        let _ = std::fs::remove_file(&new);
        return Err(io(&new, e));
    }
    let had = theirs.symlink_metadata().is_ok();
    if had && let Err(e) = std::fs::rename(theirs, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(io(theirs, e));
    }
    if let Err(e) = std::fs::rename(&new, theirs) {
        if had {
            let _ = std::fs::rename(&old, theirs);
        }
        let _ = std::fs::remove_file(&new);
        return Err(io(theirs, e));
    }
    // OBS loads `<folder>.dll` only: a leftover isn't one
    let _ = std::fs::remove_file(&old);
    Ok(())
}

/// Whether a file name is what an install leaves beside OBS's copy, `.x5desk-obs.dll.new-<pid>-<n>` or `.old-…`: that
/// pid, and whether it is an old copy.
fn left(name: &str) -> Option<(u32, bool)> {
    let r = name.strip_prefix('.')?.strip_prefix(BUNDLE)?;
    let old = r.starts_with(".old-");
    let r = r
        .strip_prefix(".new-")
        .or_else(|| r.strip_prefix(".old-"))?;
    let (pid, n) = r.split_once('-')?;
    n.parse::<u64>().ok()?;
    Some((pid.parse().ok()?, old))
}

/// Removes in `dir` the old copies OBS let go of, and what installs of processes now gone left.
fn tidy(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let run = processes();
    for e in rd.flatten() {
        if let Some((pid, old)) = e.file_name().to_str().and_then(left)
            && (old || !run.iter().any(|p| p.0 == pid))
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The processes running: id and file name.
fn processes() -> Vec<(u32, String)> {
    let mut v = vec![];
    let mut e = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: the snapshot is ours, closed by its OwnedHandle; `e` says its size and is written by the calls
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return v;
        }
        let h = OwnedHandle::from_raw_handle(h);
        let mut ok = Process32FirstW(h.as_raw_handle(), &mut e);
        while ok != 0 {
            let n = e.szExeFile.iter().position(|&c| c == 0);
            let n = &e.szExeFile[..n.unwrap_or(e.szExeFile.len())];
            let name = std::ffi::OsString::from_wide(n);
            v.push((e.th32ProcessID, name.to_string_lossy().into_owned()));
            ok = Process32NextW(h.as_raw_handle(), &mut e);
        }
    }
    v
}

/// OBS's processes; none while it doesn't run.
pub(super) fn obs_pids() -> Vec<u32> {
    (processes().into_iter())
        .filter(|p| p.1.eq_ignore_ascii_case("obs64.exe"))
        .map(|p| p.0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{super::*, *};

    /// A directory of the test's in the temp dir, removed with what it holds.
    struct Rm(PathBuf);

    impl Rm {
        fn new(name: &str) -> Rm {
            let d =
                std::env::temp_dir().join(format!("x5desk-plugin-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Rm(d)
        }
    }

    impl Drop for Rm {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Beside x5desk.exe, then `$X5DESK_OBS_PLUGIN`, then cargo's; and OBS's folder, in ProgramData.
    #[test]
    fn found() {
        let d = Rm::new("found");
        let env = d.0.join("env.dll");
        let f = || find(&d.0, Some(env.clone()));
        assert_eq!(f(), None);
        for n in ["x5desk_obs.dll", "env.dll", BUNDLE] {
            std::fs::write(d.0.join(n), n).unwrap();
            assert_eq!(f(), Some(d.0.join(n)));
        }
        assert_eq!(
            at(Path::new(r"C:\ProgramData")),
            Path::new(r"C:\ProgramData\obs-studio\plugins\x5desk-obs\bin\64bit\x5desk-obs.dll")
        );
        println!("OBS's copy: {}", theirs().unwrap().display());
    }

    /// Missing, installed, outdated, updated; the old DLL loaded by a process stays aside, and goes at the next install
    /// after it; an install that fails leaves OBS's copy as it was and nothing beside it.
    #[test]
    fn installs() {
        let d = Rm::new("install");
        let (o, th) = (d.0.join("ours.dll"), at(&d.0.join("data")));
        let dir = th.parent().unwrap();
        let put = |v: &str| std::fs::write(&o, v).unwrap();
        let names = || {
            let mut v: Vec<_> = (std::fs::read_dir(dir).unwrap())
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            v.sort();
            v
        };
        assert_eq!(state(None, &th), State::None);
        put("one");
        let one = version(&o).unwrap().1;
        assert_eq!(state(Some(&o), &th), State::Missing(one.clone()));
        install(&o, &th).unwrap();
        assert_eq!(state(Some(&o), &th), State::Current(one.clone()));
        put("two");
        let two = version(&o).unwrap().1;
        assert_eq!(state(Some(&o), &th), State::Outdated(one, two.clone()));
        // what a killed install left, and one of a process that runs: this one
        let me = format!(".{BUNDLE}.new-{}-99", std::process::id());
        for n in [&format!(".{BUNDLE}.new-4294967294-0"), &me] {
            std::fs::write(dir.join(n), "x").unwrap();
        }
        install(&o, &th).unwrap();
        assert_eq!(state(Some(&o), &th), State::Current(two));
        assert_eq!(names(), [me.clone(), BUNDLE.into()]);
        std::fs::remove_file(dir.join(me)).unwrap();
        // no source; no folder can be made where a file is
        assert!(install(&d.0.join("none"), &th).is_err());
        assert!(install(&o, &o.join(r"x\y.dll")).is_err());
        assert_eq!(names(), [BUNDLE]);
        // a DLL that is loaded: the system's own, as OBS would have ours
        let sys = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        std::fs::copy(sys.join(r"System32\version.dll"), &th).unwrap();
        let mut w: Vec<u16> =
            std::os::windows::ffi::OsStrExt::encode_wide(th.as_os_str()).collect();
        w.push(0);
        // SAFETY: a NUL-terminated path; the handle is freed once
        let h = unsafe { windows_sys::Win32::System::LibraryLoader::LoadLibraryW(w.as_ptr()) };
        assert!(!h.is_null());
        install(&o, &th).unwrap();
        assert_eq!(std::fs::read(&th).unwrap(), b"two");
        println!("while loaded: {:?}", names());
        // SAFETY: loaded above
        unsafe { windows_sys::Win32::Foundation::FreeLibrary(h) };
        install(&o, &th).unwrap();
        assert_eq!(names(), [BUNDLE]);
    }

    #[test]
    fn names() {
        assert_eq!(left(".x5desk-obs.dll.new-123-0"), Some((123, false)));
        assert_eq!(left(".x5desk-obs.dll.old-7-12"), Some((7, true)));
        for n in [
            "x5desk-obs.dll",
            ".x5desk-obs.dll.new-1",
            ".x5desk-obs.dll.new-1x-0",
            ".x5desk-obs.dll.tmp-1-0",
        ] {
            assert_eq!(left(n), None, "{n}");
        }
        let me = std::process::id();
        assert!(processes().iter().any(|p| p.0 == me && !p.1.is_empty()));
        println!("OBS's processes: {:?}", obs_pids());
    }
}

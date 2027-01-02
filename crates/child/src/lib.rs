//! Every child process x5desk starts gets its stdio only ([`stdio_only`]), and what the process inherited at its
//! start ([`inherit`]): no other descriptor of the process stays the child's past its exec, also not one another
//! thread made just then. macOS makes std's sockets, socket pairs and pipes close-on-exec only after it made them
//! (`FIOCLEX`), so a child spawned on another thread at that moment kept such one for its life: x5desk's window's
//! endpoint listener, which then stayed connectable after the window closed it, or one end of a pair, whose peer then
//! never saw its end. Linux makes them so at once (`SOCK_CLOEXEC`, `O_CLOEXEC`); the same cleanup runs there, and
//! is what a test can show there (`tests::other_thread`). Elsewhere (Windows: std makes every handle uninheritable at
//! once) a command is left as it is.
//!
//! From its fork to its exec a child still holds a copy of every descriptor, close-on-exec or not, as any spawn's
//! does (`posix_spawn`'s too, in the kernel); no cleanup shortens that moment (mcp's tests: `remote::FORKS`).

use std::process::Command;

/// What this process inherited, as [`inherit`] noted it at its start.
#[cfg(unix)]
static INHERITED: std::sync::OnceLock<Vec<Fd>> = std::sync::OnceLock::new();

/// Notes the descriptors this process inherited, before it opens anything of its own (open without close-on-exec
/// above stdio, each with its file: [`inherited`]): [`stdio_only`]'s children keep those while each is still the same
/// file, such as an AppImage runtime's keepalive pipe and mount dir (its FUSE daemon unmounts at the pipe's last
/// close: a child running from the mount, a render worker that outlives a crashed window, keeps it), as `x5desk mcp`'s
/// start again does. x5desk's window calls it first in its main, `x5desk mcp` at its serve's start (after the hand-over
/// of a start again, whose descriptors are its own) and the render worker at its own (for its gpu-check child); the
/// first call counts.
pub fn inherit() {
    #[cfg(unix)]
    let _ = INHERITED.set(inherited());
}

/// `c`'s child gets its stdio only: every other descriptor of this process is closed at its exec, marked
/// close-on-exec between its fork and its exec (Linux `close_range(CLOSE_RANGE_CLOEXEC)`, else `fcntl` on each up to
/// [`bound`]: async-signal-safe, no allocation, no lock), but for what the process inherited ([`inherit`]). Marking
/// rather than closing keeps std's own pipe for an exec's error, so a child that does not start still says so. Its
/// stdio is set up before (the pipes of `Stdio::piped`, `output`'s); a descriptor another pre-exec hook of `c` sets up
/// later is the hook's to keep. With it std forks for the spawn (no `posix_spawn`); `exec` runs it too. Not unix: `c`
/// as it is.
pub fn stdio_only(c: &mut Command) -> &mut Command {
    #[cfg(unix)]
    return keeping(c, INHERITED.get().cloned().unwrap_or_default());
    #[cfg(not(unix))]
    c
}

/// [`stdio_only`] as a method, for a command built in one chain: `Command::new("ffmpeg").stdio_only().args(…)`.
pub trait Only {
    /// [`stdio_only`].
    fn stdio_only(&mut self) -> &mut Self;
}

impl Only for Command {
    fn stdio_only(&mut self) -> &mut Command {
        stdio_only(self)
    }
}

/// A descriptor and its file's identity (device, inode), as [`inherited`] found it.
#[cfg(unix)]
pub type Fd = (i32, (u64, u64));

/// The descriptors open now.
#[cfg(unix)]
pub fn fds() -> Vec<i32> {
    let d = std::fs::read_dir("/dev/fd").into_iter().flatten().flatten();
    d.filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect()
}

/// Descriptor `n`'s file's identity, if it is open (fstat(2) alone: also between a fork and an exec).
#[cfg(unix)]
pub fn ident(n: i32) -> Option<(u64, u64)> {
    // SAFETY: a zeroed stat is a valid value; fstat(2) only writes into ours
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        (libc::fstat(n, &mut st) == 0).then_some((st.st_dev as u64, st.st_ino as u64))
    }
}

/// The descriptors above stdio open now without FD_CLOEXEC, each with its file: as a process finds them before it
/// opens anything, what it inherited (std, tokio and x5desk open with CLOEXEC), such as an AppImage runtime's
/// keepalive pipe (its FUSE daemon ends at the read end's close, the mount with it) and mount dir.
#[cfg(unix)]
pub fn inherited() -> Vec<Fd> {
    // SAFETY: F_GETFD only reads descriptor `n`'s flags
    let plain = |n: i32| unsafe { libc::fcntl(n, libc::F_GETFD) } == 0;
    (fds().into_iter())
        .filter(|&n| n > 2 && plain(n))
        .filter_map(|n| Some((n, ident(n)?)))
        .collect()
}

/// [`stdio_only`], the descriptors of `keep` left open at the exec while each is still the same file.
#[cfg(unix)]
pub fn keeping(c: &mut Command, keep: Vec<Fd>) -> &mut Command {
    keeping_by(c, keep, close_range)
}

/// [`keeping`] with `range` as close_range(2): a test's fails as a kernel's before 5.11 does, so the `fcntl` loop runs.
#[cfg(unix)]
pub fn keeping_by(c: &mut Command, keep: Vec<Fd>, range: Range) -> &mut Command {
    use std::os::unix::process::CommandExt;
    let max = bound();
    // SAFETY: the closure runs in the child between its fork and its exec and calls only close_range(2), fstat(2) and
    // fcntl(2), all async-signal-safe; it allocates nothing (`keep` was made before the fork) and takes no lock
    unsafe {
        c.pre_exec(move || {
            cloexec_above(2, max, range);
            for &(n, id) in &keep {
                if ident(n) == Some(id) {
                    libc::fcntl(n, libc::F_SETFD, 0);
                }
            }
            Ok(())
        })
    }
}

/// Descriptor numbers past the highest open that other threads may take while a child starts (the lowest free
/// number is handed out first).
#[cfg(unix)]
pub const ROOM: i32 = 1024;

/// One past the highest descriptor a child may get: the highest open now (`/dev/fd`) and [`ROOM`], within the soft
/// `RLIMIT_NOFILE` (a terminal's may be 2^20: a loop to it takes about 0.1 s); that limit (at most 2^20) when
/// `/dev/fd` can't be listed.
#[cfg(unix)]
pub fn bound() -> i32 {
    // SAFETY: a zeroed rlimit is a valid value; getrlimit(2) writes only into ours
    let mut r: libc::rlimit = unsafe { std::mem::zeroed() };
    let lim: libc::rlim_t = match unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) } {
        0 => r.rlim_cur,
        _ => 1 << 16,
    };
    let lim = lim.min(1 << 20) as i32;
    let top = (std::fs::read_dir("/dev/fd").ok()).map(|d| {
        d.flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
            .max()
            .unwrap_or(2)
    });
    match top {
        // one open above a lowered limit too
        Some(t) => (t + 1 + ROOM).min(lim).max(t + 1),
        None => lim,
    }
}

/// close_range(2) marking every descriptor from the one given up close-on-exec: 0, else -1 (errno says why).
#[cfg(unix)]
pub type Range = fn(libc::c_uint) -> libc::c_long;

/// [`Range`] by the kernel: Linux 5.11 and later (ENOSYS before).
#[cfg(target_os = "linux")]
pub fn close_range(lo: libc::c_uint) -> libc::c_long {
    // SAFETY: close_range(2) on this process's own descriptor table, with a flag that only marks them
    unsafe {
        libc::syscall(
            libc::SYS_close_range,
            lo,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    }
}

/// [`Range`] where there is none to call: the `fcntl` loop always runs.
#[cfg(all(unix, not(target_os = "linux")))]
pub fn close_range(_: libc::c_uint) -> libc::c_long {
    -1
}

/// Marks every descriptor above `lo` close-on-exec (in a child between its fork and its exec): all of them by `range`,
/// else those under `max`.
#[cfg(unix)]
fn cloexec_above(lo: i32, max: i32, range: Range) {
    if range((lo + 1) as libc::c_uint) == 0 {
        return;
    }
    for n in lo + 1..max {
        // SAFETY: F_SETFD on a descriptor number changes only whether an exec closes it (EBADF for one not open)
        unsafe { libc::fcntl(n, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
}

#[cfg(all(test, unix))]
mod tests;

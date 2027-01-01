//! `x5desk mcp …`, which the app hands its arguments after `mcp` before anything of its own runs or prints:
//! - `x5desk mcp [--sim] [--tiers a,b] [--allow-dir DIR]…` serves MCP on stdio: the stdout guard first (`out`), then
//!   the front (`front`) electing a host on the endpoint (`endpoint`). `--tiers` only narrows, and only this
//!   process's client (`front`); `--allow-dir` adds read roots of the host (each must exist). `--sim`: the simulated
//!   camera in temp dirs, no endpoint unless `X5DESK_MCP_ENDPOINT` names one, the tiers from `X5DESK_MCP_TIERS` (else
//!   `read,local,camera`). `X5DESK_TEST` likewise uses no endpoint, and without `--sim` keeps the agent
//!   folder and log in a temp dir (`Opts::dir`: a real camera, so `X5DESK_MCP_TIERS` gives at most `read,local`; with
//!   its token `realcam` only, else none: `Opts::nocam`, no USB bus, mount table or connect), with its token
//!   `mcp-dir=<dir>` in `<dir>`, which several processes (x5desk's window's `agents=` too) share, its tiers then from
//!   `<dir>/mcp` as a host reads its tiers file (the window test's real-X5 run, `X5_CAMERA_WINDOW`); its token
//!   `mcp-print` prints a line through `println!` before serving, which the guard sends to stderr; with `--sim`, its
//!   token `mcp-sim-dir` keeps the simulated camera's dirs in `$TMPDIR/x5desk-mcp-<pid>` (process tests read the agent
//!   folder after the end), `mcp-sim-dir=<dir>` in `<dir>`, which several processes (x5desk's window's `msim=` too)
//!   share: one camera (`sim`'s `usb.lock`), one fake card (`sim::ALBUM`) and one kept state; `mcp-sim-rate=<MB/s>`
//!   the simulated camera's rate per tunnel connection. Once its host yielded to x5desk's window while its backend
//!   holds a GPU device (`front::Elect::restarts`, unix), the process starts itself again (`exec`: its pid, stdio and
//!   arguments), handing over the client's handshake, what stdin's reader took and nobody passed on, and the
//!   protocol's stdout (`X5DESK_MCP_AGAIN`; stdout itself stays stderr's), so the device goes with the old image (every
//!   descriptor it opened is closed at the exec; one it inherited is kept: an AppImage runtime's keepalive pipe and
//!   mount dir); the new one proxies to the window (its token `mcp-noexec`: an exec that fails, so the process goes on
//!   as it is), and ends (1) if it cannot read the hand-over. Not when poll(2) cannot wait on stdin (macOS's ttys):
//!   its reader would not stop; nor once the executable's path names another file (macOS: an update in place).
//! - `x5desk mcp enable --tiers read,local[,camera][,delete][,untested][,player]` writes `<config>/x5desk/mcp` (the
//!   set replaced) and prints what is enabled; `x5desk mcp disable` turns every tier off.
//! - `x5desk mcp --print-config` prints the Claude Code command and Claude Desktop's `mcpServers` entry for this
//!   executable, under an AppImage the AppImage (`$APPIMAGE`); refused from a disk image (`/Volumes/`), a translocated
//!   copy (`/AppTranslocation/`) or an AppImage's mount (`/.mount_`, `/appimage_extracted_`), gone later.
//! - `x5desk mcp gpu-check [--skip=<adapter>]…` (not in the usage): the GPU self-test child a host's backend runs
//!   before it opens the device itself, passing over the adapters the host skips (`render::Adapter` as JSON): a
//!   [`trying`] line on stdout before it touches each adapter, then [`gpu_check`]'s line. It ends at stdin's EOF (its
//!   parent gone) and after 25 s.
//! - `x5desk mcp render-worker` (not in the usage): the helper child that renders for a host of x5desk's window
//!   (`remote::Remote` starts it), so a GPU fault in agents' work never reaches the window. The stdout guard first,
//!   then the app's backend behind `worker`'s protocol: JSON lines on stdin and stdout, `"v": 1` in each, its own
//!   `gpu-check` child for the self-test; driver prints on stderr, which the parent passes on to its host's log. It
//!   ends at stdin's EOF (its runs cancelled, up to 0.5 s; the parent closes it at its host's end, and once it retired
//!   the worker: its device lost or a lane wedged) and after 5 min with no run and no request (`host::TRIM`, from its
//!   last run's end or answer).
//! - `--gpu <gpu>` (and `--gpu list`) the app takes out of the arguments before (`video::PICK`; the host hands it to
//!   its `gpu-check` child), so the usage names it but [`parse`] never sees it.
//!
//! Wrong arguments: the usage on stderr, exit 2. A server that could not start exits 1, one whose client went (stdin's
//! end, once the open requests are answered; SIGTERM, SIGINT and SIGHUP unless started with them ignored (`nohup`);
//! Windows: Ctrl-C, Ctrl-Break, its console closed, logoff, shutdown) 0.

use crate::{
    Opts, Tiers, config,
    front::{Elect, Front, Lines},
    out,
    render::{Adapter, Backend, GpuInfo, NO_GPU, panicked},
    sim,
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs::File,
    io::{Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const USAGE: &str = "\
usage: x5desk mcp [--sim] [--tiers <tiers>] [--allow-dir <dir>]... [--gpu <gpu>]  serve MCP on stdin and stdout
       x5desk mcp enable --tiers <tiers>  enable tiers for agents (replaces the enabled set)
       x5desk mcp disable                 turn every tier off
       x5desk mcp --print-config          how to add x5desk to Claude Code and Claude Desktop
       x5desk mcp --gpu list              the GPUs, with what they decode and encode
<tiers>: a comma list of read, local, camera, delete, untested, player (the last three only by their names); when
         serving, --tiers only narrows. untested: modes and settings x5desk has not run on an X5; player: the
         x5desk window's Viewer (open, seek, play, view, its picture), only while the window is open
<gpu>:   the GPU stills and exports run on: its index in --gpu list or a part of its name (radeon, 4090); without
         --gpu, the faster one
";

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Cmd {
    Serve {
        sim: bool,
        tiers: Option<Tiers>,
        allow: Vec<PathBuf>,
    },
    Enable(Tiers),
    Disable,
    Print,
    Help,
    /// the adapters to pass over
    GpuCheck(Vec<Adapter>),
    RenderWorker,
}

/// The value of flag `f` at `a[i]` (`f=v`, or `f v`) and how many arguments it took; none: not that flag. The app's
/// `--gpu` too.
pub fn value(a: &[OsString], i: usize, f: &str) -> Option<Result<(OsString, usize), String>> {
    let x = a[i].to_str()?;
    if x == f {
        return Some(
            a.get(i + 1)
                .map(|v| (v.clone(), 2))
                .ok_or(format!("{f} needs a value")),
        );
    }
    let v = x.strip_prefix(f)?.strip_prefix('=')?;
    Some(Ok((v.into(), 1)))
}

fn tiers(v: &OsString) -> Result<Tiers, String> {
    Tiers::parse(v.to_str().ok_or("--tiers: not text")?)
}

fn parse(a: &[OsString]) -> Result<Cmd, String> {
    let word = |i: usize| a.get(i).and_then(|x| x.to_str());
    match (word(0), a.len()) {
        (Some("enable"), _) => {
            return match a.get(1).and_then(|_| value(a, 1, "--tiers")) {
                Some(Ok((v, n))) if 1 + n == a.len() => Ok(Cmd::Enable(tiers(&v)?)),
                Some(Err(e)) => Err(e),
                _ => Err("enable takes --tiers <tiers>".into()),
            };
        }
        (Some("disable"), 1) => return Ok(Cmd::Disable),
        (Some("render-worker"), 1) => return Ok(Cmd::RenderWorker),
        (Some("--print-config"), 1) => return Ok(Cmd::Print),
        (Some("-h" | "--help" | "help"), 1) => return Ok(Cmd::Help),
        (Some("gpu-check"), n) => {
            let skip = |i| match value(a, i, "--skip") {
                Some(Ok((v, 1))) => (v.to_str().and_then(|v| serde_json::from_str(v).ok()))
                    .ok_or(format!("--skip: not an adapter: {v:?}")),
                _ => Err(format!("gpu-check takes --skip=<adapter>, not {:?}", a[i])),
            };
            return (1..n)
                .map(skip)
                .collect::<Result<_, _>>()
                .map(Cmd::GpuCheck);
        }
        _ => {}
    }
    let (mut sim, mut t, mut allow, mut i) = (false, None::<Tiers>, vec![], 0);
    while i < a.len() {
        if word(i) == Some("--sim") {
            (sim, i) = (true, i + 1);
            continue;
        }
        if let Some(r) = value(a, i, "--tiers") {
            let (v, n) = r?;
            let x = tiers(&v)?;
            (t, i) = (Some(t.map_or(x, |o| o.and(x))), i + n);
            continue;
        }
        if let Some(r) = value(a, i, "--allow-dir") {
            let (v, n) = r?;
            allow.push(PathBuf::from(v));
            i += n;
            continue;
        }
        return Err(format!("unknown argument {:?}", a[i]));
    }
    Ok(Cmd::Serve {
        sim,
        tiers: t,
        allow,
    })
}

/// Runs `x5desk mcp` with the arguments after `mcp`; returns the exit code. `b`: the GPU tools' backend (the app's
/// engine; none: no GPU tools).
pub fn main(args: Vec<OsString>, b: Backend) -> i32 {
    match parse(&args) {
        Ok(Cmd::Help) => {
            print!("{USAGE}");
            0
        }
        Ok(Cmd::Enable(t)) => match config::enable(t) {
            Ok((p, t)) => {
                println!(
                    "x5desk mcp: enabled: {t} ({}); running servers follow within 2 s",
                    p.display()
                );
                0
            }
            Err(e) => {
                eprintln!("x5desk mcp: {e}");
                1
            }
        },
        Ok(Cmd::Disable) => match config::disable() {
            Ok(p) => {
                println!("x5desk mcp: every tier off ({})", p.display());
                0
            }
            Err(e) => {
                eprintln!("x5desk mcp: {e}");
                1
            }
        },
        Ok(Cmd::Print) => print_config(),
        Ok(Cmd::GpuCheck(skip)) => gpu_cmd(&b, &skip),
        Ok(Cmd::RenderWorker) => worker_cmd(b),
        Ok(Cmd::Serve { sim, tiers, allow }) => serve(sim, tiers, allow, b),
        Err(e) => {
            eprint!("x5desk mcp: {e}\n{USAGE}");
            2
        }
    }
}

/// Why a client config naming `exe` would break once the disk image is ejected or the app moved.
fn refused(exe: &Path) -> Option<String> {
    let s = exe.to_string_lossy();
    if s.contains("/AppTranslocation/") {
        Some(format!(
            "{s}: macOS runs this x5desk from a temporary copy (App Translocation, a downloaded app not moved yet): \
             move x5desk.app to /Applications in Finder, open it from there once, then run \
             /Applications/x5desk.app/Contents/MacOS/x5desk mcp --print-config"
        ))
    } else if s.starts_with("/Volumes/") {
        Some(format!(
            "{s}: x5desk runs from a disk image or another volume: copy x5desk.app to /Applications, then run \
             /Applications/x5desk.app/Contents/MacOS/x5desk mcp --print-config"
        ))
    } else if s.contains("/.mount_") || s.contains("/appimage_extracted_") {
        Some(format!(
            "{s}: x5desk runs from its AppImage's mount, which goes when it ends: run the AppImage file itself with \
             mcp --print-config"
        ))
    } else {
        None
    }
}

/// `s` as one shell word: POSIX quoting, on Windows double quotes.
fn quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || b"/._-+:@%,=".contains(&b) || (cfg!(windows) && b == b'\\')
        });
    match (plain, cfg!(windows)) {
        (true, _) => s.into(),
        (false, true) => format!("\"{s}\""),
        (false, false) => format!("'{}'", s.replace('\'', r"'\''")),
    }
}

/// The Claude Code command that adds the executable at `exe`: `--print-config`'s first, the app's Settings' too.
pub fn claude_code(exe: &str) -> String {
    format!(
        "claude mcp add --transport stdio x5desk -- {} mcp",
        quote(exe)
    )
}

/// The client configs for the executable at `exe`.
fn configs(exe: &str) -> String {
    let j = json!({ "mcpServers": { "x5desk": { "command": exe, "args": ["mcp"] } } });
    format!(
        "# Claude Code\n{}\n\n\
         # Claude Desktop: in claude_desktop_config.json, edited while Claude Desktop is quit (running, it may\n\
         # write the file over and drop the entry)\n{}\n",
        claude_code(exe),
        serde_json::to_string_pretty(&j).unwrap_or_default()
    )
}

/// The executable a client config names for `exe`: inside an AppImage's mount (`dir`, the runtime's `$APPDIR`) the
/// AppImage file (`img`, `$APPIMAGE`), which outlives it.
fn named(exe: PathBuf, img: Option<OsString>, dir: Option<OsString>) -> PathBuf {
    match (img.map(PathBuf::from), dir.map(PathBuf::from)) {
        (Some(i), Some(d)) if i.is_absolute() && d.is_absolute() && exe.starts_with(&d) => i,
        _ => exe,
    }
}

/// This executable as a client config names it. Err: why it can't (gone once the disk image is ejected, the app
/// moved or the AppImage ended; not UTF-8; not found).
pub fn exe_path() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("where is this executable? {e}"))?;
    let exe = named(
        exe,
        std::env::var_os("APPIMAGE"),
        std::env::var_os("APPDIR"),
    );
    if let Some(why) = refused(&exe) {
        return Err(why);
    }
    (exe.to_str().map(Into::into)).ok_or_else(|| format!("{}: not a UTF-8 path", exe.display()))
}

fn print_config() -> i32 {
    match exe_path() {
        Ok(s) => {
            print!("{}", configs(&s));
            0
        }
        Err(e) => {
            eprintln!("x5desk mcp: {e}");
            1
        }
    }
}

/// The self-test's outcome, `skip` passed over and `on` told of each other adapter first: the device's info, or the
/// step that failed (None: before any) and why.
fn selftest(
    b: &Backend,
    skip: &[Adapter],
    on: &dyn Fn(&Adapter),
) -> Result<GpuInfo, (Option<u8>, String)> {
    let r = b.render.as_ref().ok_or((None, NO_GPU.to_string()))?;
    match catch_unwind(AssertUnwindSafe(|| r.selftest(skip, on))) {
        Ok(r) => r.map_err(|(s, w)| (Some(s), w)),
        Err(p) => Err((None, format!("the self-test panicked: {}", panicked(&*p)))),
    }
}

fn line(r: &Result<GpuInfo, (Option<u8>, String)>) -> String {
    match r {
        Ok(i) => json!({ "v": 1, "ok": true, "info": i }),
        Err((step, why)) => json!({ "v": 1, "ok": false, "step": step, "why": why }),
    }
    .to_string()
}

/// What `x5desk mcp gpu-check` prints last: `{"v":1,"ok":true,"info":GpuInfo}` or
/// `{"v":1,"ok":false,"step":…,"why":…}` on one line. A panic in the self-test is a failure without a step.
pub fn gpu_check(b: &Backend) -> String {
    line(&selftest(b, &[], &|_| {}))
}

/// What `x5desk mcp gpu-check` prints before it touches adapter `a`: `{"v":1,"trying":Adapter}` on one line.
pub fn trying(a: &Adapter) -> String {
    json!({ "v": 1, "trying": a }).to_string()
}

/// The adapter the child named last in its stdout `out` ([`trying`]), the one it was testing if it crashed or hung.
pub fn gpu_trying(out: &str) -> Option<Adapter> {
    out.lines().rev().find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        serde_json::from_value(v.get("trying")?.clone()).ok()
    })
}

/// [`gpu_check`]'s line read back, as the parent gets it from the child's stdout.
pub fn gpu_checked(l: &str) -> Result<GpuInfo, (Option<u8>, String)> {
    let bad = |e: String| (None, format!("the GPU check's answer: {e}"));
    let v: Value = serde_json::from_str(l.trim()).map_err(|e| bad(e.to_string()))?;
    if v["v"] != 1 {
        return Err(bad(format!("version {}", v["v"])));
    }
    match v["ok"].as_bool() {
        Some(true) => serde_json::from_value(v["info"].clone()).map_err(|e| bad(e.to_string())),
        Some(false) => Err((
            v["step"].as_u64().map(|s| s as u8),
            v["why"].as_str().unwrap_or("no reason given").to_string(),
        )),
        None => Err(bad("no ok".into())),
    }
}

/// Ends the process now: no atexit, no driver teardown (an ICD's destructors may hang or crash).
pub(crate) fn quit(code: i32) -> ! {
    #[cfg(unix)]
    // SAFETY: _exit(2) only ends the process; what had to be written was flushed, stderr is unbuffered.
    unsafe {
        libc::_exit(code)
    }
    #[cfg(not(unix))]
    std::process::exit(code)
}

/// `x5desk mcp gpu-check`: stdout guarded (a driver's prints go to stderr), the self-test (`skip` passed over, a
/// [`trying`] line out before each other adapter is touched, so the parent knows which one a crash or hang was on),
/// its line, gone. It also ends at stdin's EOF (the parent gone: a SIGKILLed host takes it along) and after 25 s (a
/// driver that hangs).
fn gpu_cmd(b: &Backend, skip: &[Adapter]) -> i32 {
    let mut out = match out::guard() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("x5desk mcp gpu-check: {e}");
            return 1;
        }
    };
    fn gone(why: &str) -> ! {
        eprintln!("x5desk mcp gpu-check: {why}");
        quit(1)
    }
    let _ = std::thread::Builder::new()
        .name("x5-gpu-stdin".into())
        .spawn(move || {
            let (mut i, mut b) = (std::io::stdin(), [0; 256]);
            loop {
                match i.read(&mut b) {
                    Ok(0) => gone("stdin closed: the parent is gone"),
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => gone(&format!("stdin: {e}")),
                }
            }
        });
    let _ = std::thread::Builder::new()
        .name("x5-gpu-limit".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(25));
            gone("no answer within 25 s")
        });
    // one write each, unbuffered: in the pipe before the device opens
    let on = |a: &Adapter| {
        eprintln!("x5desk mcp gpu-check: testing {}", a.name);
        if let Err(e) = (&out).write_all(format!("{}\n", trying(a)).as_bytes()) {
            gone(&format!("stdout: {e}"))
        }
    };
    let r = selftest(b, skip, &on);
    if let Err(e) = writeln!(out, "{}", line(&r)).and_then(|_| out.flush()) {
        gone(&format!("stdout: {e}"))
    }
    quit(if r.is_ok() { 0 } else { 1 })
}

/// `x5desk mcp render-worker`: SIGCHLD as it should be for its `gpu-check` child, stdout guarded, then the worker over
/// the app's backend until stdin's end or its idle exit; gone without teardown (a lane may be in the driver).
fn worker_cmd(b: Backend) -> i32 {
    #[cfg(unix)]
    reap_own();
    // what it inherited from the window (an AppImage runtime's keepalive pipe): kept by its gpu-check child
    #[cfg(unix)]
    crate::remote::inherit();
    let out = match out::guard() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("x5desk mcp render-worker: {e}");
            return 1;
        }
    };
    let code = crate::worker::serve(b.render, std::io::stdin(), out, crate::host::TRIM, exe());
    quit(code)
}

/// The `gpu-check` child's executable (and the render worker's, x5desk's window's): this one (Linux by
/// /proc/self/exe, which still names it once the file is replaced or gone).
pub fn exe() -> Option<PathBuf> {
    match cfg!(target_os = "linux") {
        true => Some("/proc/self/exe".into()),
        false => std::env::current_exe().ok(),
    }
}

/// Whether the comma list `X5DESK_TEST` has token `t`.
fn token(test: Option<&str>, t: &str) -> bool {
    test.is_some_and(|x| x.split(',').any(|w| w.trim() == t))
}

/// The value of token `t=<value>` in the comma list `X5DESK_TEST`, the last one's.
fn valued<'a>(test: Option<&'a str>, t: &str) -> Option<&'a str> {
    let w = test?.split(',').map(str::trim);
    w.filter_map(|w| w.strip_prefix(t)?.strip_prefix('='))
        .next_back()
}

/// A test-hook host without `--sim` reaches a real camera only with the token `realcam`.
fn nocam(test: Option<&str>, sim: bool) -> bool {
    test.is_some() && !sim && !token(test, "realcam")
}

/// A test-hook host without `--sim`: its agent folder, log and kept files in `mine` (this process's), or with the
/// token `mcp-dir=<dir>` in that dir, which several processes share (x5desk's window's `agents=` too), and then its
/// tiers from `<dir>/mcp` as a host reads its tiers file (the environment gives a real camera at most `read,local`;
/// the file, the test's own, as `x5desk mcp enable` writes one, may give more). None for the others.
fn hook_dir(
    test: Option<&str>,
    sim: bool,
    mine: PathBuf,
) -> (Option<PathBuf>, Option<config::Source>) {
    if test.is_none() || sim {
        return (None, None);
    }
    match valued(test, "mcp-dir").map(PathBuf::from) {
        Some(d) => (Some(d.clone()), Some(config::Source::File(d.join("mcp")))),
        None => (Some(mine), None),
    }
}

/// stdin's reader as [`stop`] finds it: what it cut into lines, the line under way; stopped, it reads no more.
struct In {
    stop: bool,
    ls: Lines,
}

/// stdin's lines, `first` (handed over by the process before) first, then read on a thread of their own going on with
/// the line under way `ls`. Unix: it waits for stdin outside its lock (poll(2)) and reads what is there under it, so
/// once [`stop`] holds it nothing more is taken off stdin (a process that starts again hands the rest over); a
/// non-blocking one is read on at EAGAIN (until stage 6 its first EAGAIN ended the session as its end does). A stdin
/// poll(2) cannot wait on ([`pollable`]: macOS's ttys and other devices), and stdin elsewhere: a blocking read outside
/// the lock that nobody stops (it goes with the process, which never starts again then; non-blocking, it ends at
/// EAGAIN).
fn reader(ls: Lines, first: Vec<Vec<u8>>) -> (mpsc::UnboundedReceiver<Vec<u8>>, Arc<Mutex<In>>) {
    reader_at(0, ls, first)
}

/// [`reader`] of descriptor `fd` (unix; elsewhere stdin).
fn reader_at(
    fd: i32,
    ls: Lines,
    first: Vec<Vec<u8>>,
) -> (mpsc::UnboundedReceiver<Vec<u8>>, Arc<Mutex<In>>) {
    let (tx, rx) = mpsc::unbounded_channel();
    for l in first {
        let _ = tx.send(l);
    }
    let st = Arc::new(Mutex::new(In { stop: false, ls }));
    let s2 = st.clone();
    let _ = std::thread::Builder::new()
        .name("x5-mcp-stdin".into())
        .spawn(move || {
            let (mut b, polls) = (vec![0; 1 << 16], pollable(fd));
            loop {
                #[cfg(unix)]
                if polls && !readable(fd) {
                    match s2.lock().unwrap_or_else(PoisonError::into_inner).stop {
                        true => return,
                        false => continue,
                    }
                }
                // not waited for in poll(2): read before the lock
                let before = (!polls).then(|| read_fd(fd, &mut b));
                let mut g = s2.lock().unwrap_or_else(PoisonError::into_inner);
                if g.stop {
                    return;
                }
                // stdin is readable: no wait under the lock
                let r = before.unwrap_or_else(|| read_fd(fd, &mut b));
                match r {
                    Ok(0) => return,
                    Ok(n) => {
                        for l in g.ls.push(&b[..n]) {
                            if tx.send(l).is_err() {
                                return;
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    // polled: another reader of the descriptor took it first; else a non-blocking stdin ends it
                    Err(e) if polls && e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => return,
                }
            }
        });
    (rx, st)
}

/// One read of descriptor `fd` (elsewhere stdin) into `b`.
fn read_fd(fd: i32, b: &mut [u8]) -> std::io::Result<usize> {
    #[cfg(unix)]
    {
        // SAFETY: `fd` is only read into our buffer, never closed here (ManuallyDrop)
        let mut i = std::mem::ManuallyDrop::new(unsafe {
            <File as std::os::fd::FromRawFd>::from_raw_fd(fd)
        });
        i.read(b)
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        std::io::stdin().read(b)
    }
}

/// Whether poll(2) waits on descriptor `fd`: not on macOS's ttys and other devices (POLLNVAL at once: its BUGS), nor
/// on a closed one; elsewhere never (no poll).
fn pollable(fd: i32) -> bool {
    #[cfg(unix)]
    {
        let mut p = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd of ours, its count 1, no wait
        (unsafe { libc::poll(&mut p, 1, 0) } >= 0) && p.revents & libc::POLLNVAL == 0
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        false
    }
}

/// Whether `fd` has something to read (its end too), waited for as long as it takes (false: a signal came first). A
/// stopped reader ends at the next input, which it leaves to the next reader.
#[cfg(unix)]
fn readable(fd: i32) -> bool {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd of ours, its count 1
    unsafe { libc::poll(&mut p, 1, -1) > 0 }
}

/// Stops stdin's reader ([`reader`]): what it read and nobody took yet, the lines `rx` holds and the line under way
/// (and whether that one is dropped to its end). Nothing more is taken off stdin after it.
fn stop(
    st: &Mutex<In>,
    rx: &mut mpsc::UnboundedReceiver<Vec<u8>>,
) -> (Vec<Vec<u8>>, Vec<u8>, bool) {
    let mut g = st.lock().unwrap_or_else(PoisonError::into_inner);
    g.stop = true;
    let (rest, skip) = g.ls.rest();
    let mut v = vec![];
    while let Ok(l) = rx.try_recv() {
        v.push(l)
    }
    (v, rest, skip)
}

/// The protocol's writer on a thread of its own: each line written whole and flushed. The second channel gives `f`
/// back once it ended (all written, or the client's end of stdout gone); dropped there unless taken.
fn writer(
    mut f: File,
) -> std::io::Result<(
    std::sync::mpsc::Sender<Vec<u8>>,
    std::sync::mpsc::Receiver<File>,
)> {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let (dtx, drx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("x5-mcp-stdout".into())
        .spawn(move || {
            for l in rx {
                if f.write_all(&l).and_then(|_| f.flush()).is_err() {
                    break;
                }
            }
            let _ = dtx.send(f);
        })?;
    Ok((tx, drx))
}

/// Whether signal `s` is ignored now (`SIG_IGN` inherited, as under `nohup`).
#[cfg(unix)]
fn ignored(s: libc::c_int) -> bool {
    // SAFETY: a zeroed sigaction is a valid value; with a null new action sigaction(2) only reads the current one into
    // `old`, which is ours.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(s, std::ptr::null(), &mut old) == 0 && old.sa_sigaction == libc::SIG_IGN
    }
}

/// SIGCHLD back to its default when started with it ignored: Linux then reaps our children itself, and waiting for
/// the `gpu-check` child fails (ECHILD). Before any thread of ours runs.
#[cfg(unix)]
fn reap_own() {
    if ignored(libc::SIGCHLD) {
        // SAFETY: SIG_DFL is a valid disposition; no handler of ours is replaced
        unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
    }
}

/// Cancels `stop` at SIGTERM, SIGINT or SIGHUP (its terminal closed); SIGINT and SIGHUP not when started with them
/// ignored (`nohup`, a background job of a shell without job control), which tokio's handler would undo. Windows:
/// Ctrl-C, Ctrl-Break, its console closed, the user logging off, the system shutting down (tokio holds the console
/// handler meanwhile, so the host gets the few seconds Windows allows).
fn signals(stop: CancellationToken) {
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{Signal, SignalKind, signal};
            let on = |k: SignalKind, n| (!ignored(n)).then(|| signal(k).ok()).flatten();
            let (mut t, mut i, mut h) = (
                signal(SignalKind::terminate()).ok(),
                on(SignalKind::interrupt(), libc::SIGINT),
                on(SignalKind::hangup(), libc::SIGHUP),
            );
            async fn recv(s: &mut Option<Signal>) {
                match s {
                    Some(s) => drop(s.recv().await),
                    None => std::future::pending().await,
                }
            }
            tokio::select! {
                _ = recv(&mut t) => {}
                _ = recv(&mut i) => {}
                _ = recv(&mut h) => {}
            }
        }
        #[cfg(windows)]
        {
            use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_logoff, ctrl_shutdown};
            let (Ok(mut b), Ok(mut c), Ok(mut l), Ok(mut s)) =
                (ctrl_break(), ctrl_close(), ctrl_logoff(), ctrl_shutdown())
            else {
                return;
            };
            tokio::select! {
                r = tokio::signal::ctrl_c() => if r.is_err() { return },
                _ = b.recv() => {}
                _ = c.recv() => {}
                _ = l.recv() => {}
                _ = s.recv() => {}
            }
        }
        // first: a closed terminal fails the write
        stop.cancel();
        let _ = writeln!(std::io::stderr(), "x5desk mcp: stopping");
    });
}

fn serve(sim: bool, narrow: Option<Tiers>, allow: Vec<PathBuf>, backend: Backend) -> i32 {
    #[cfg(unix)]
    reap_own();
    // started again by itself: what the process before handed over, and the protocol's stdout (read before the guard,
    // whose copy of stdout would be stderr's then)
    let (h, w) = handover();
    let again = w.is_some();
    // a hand-over refused (said): a front without the client's handshake would serve it uninitialised; its client
    // sees stdout's end instead
    if again && h.is_none() {
        return 1;
    }
    let mut h = h.unwrap_or_default();
    // the executable as it is now: a start again runs it only while it is still this file (macOS names it by its path)
    #[cfg(unix)]
    let me = exe_ident();
    // stdout is the protocol's from here on: whatever else prints goes to stderr (started again: it does already)
    let out = match w.map_or_else(out::guard, Ok) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("x5desk mcp: {e}");
            return 1;
        }
    };
    // what the process inherited, before it opens anything of its own: kept open at a start again, and by the children
    // it starts with their stdio only (`remote::stdio_only`: the GPU check's)
    #[cfg(unix)]
    let kept = inherited();
    #[cfg(unix)]
    crate::remote::inherit();
    let test = std::env::var("X5DESK_TEST").ok();
    if token(test.as_deref(), "mcp-print") {
        println!("x5desk mcp: X5DESK_TEST=mcp-print: a line printed on stdout");
    }
    // an --allow-dir is checked now, also by a process that only proxies (it may host later); started again, only said
    // (its client's session goes on)
    for d in &allow {
        if let Err(e) = std::fs::canonicalize(d) {
            eprintln!("x5desk mcp: --allow-dir {}: {e}", d.display());
            if !again {
                return 1;
            }
        }
    }
    let mine = std::env::temp_dir().join(format!("x5desk-mcp-{}", std::process::id()));
    let (dir, tiers) = hook_dir(test.as_deref(), sim, mine.clone());
    if let Some(d) = &dir {
        eprintln!(
            "x5desk mcp: X5DESK_TEST: the agent folder and the log in {}",
            d.display()
        );
    }
    let nocam = nocam(test.as_deref(), sim);
    if nocam {
        eprintln!(
            "x5desk mcp: {}: no USB bus, mount table or connect (--sim simulates the X5; realcam reaches the real one)",
            cam::camera::NOREAL
        );
    }
    // the simulated camera's dirs kept, so a process test reads them after the end: in the dir it names, which several
    // processes share, or in one of this process's
    let named = valued(test.as_deref(), "mcp-sim-dir").map(PathBuf::from);
    let keep = match named.clone() {
        _ if !sim => None,
        Some(d) => Some(d),
        None => token(test.as_deref(), "mcp-sim-dir").then_some(mine),
    };
    if let Some(d) = &keep {
        eprintln!(
            "x5desk mcp: X5DESK_TEST=mcp-sim-dir: the simulated camera's dirs in {}",
            d.display()
        );
    }
    let ep = endpoint(sim || test.is_some());
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        eprintln!(
            "x5desk mcp: serving MCP on stdin and stdout, for MCP clients (`x5desk mcp --print-config`)"
        );
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("x5-mcp")
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("x5desk mcp: {e}");
            return 1;
        }
    };
    let d = sim::Opts::default();
    let o = Opts {
        sim: sim.then(|| sim::Opts {
            dir: keep,
            // one fake card for the processes on a dir named
            share: named.is_some(),
            rate: rate(test.as_deref()).unwrap_or(d.rate),
            ..d
        }),
        narrow,
        allow,
        tiers,
        dir,
        nocam,
        backend,
        gpu_child: exe(),
        ..Default::default()
    };
    // started again only where stdin's reader stops (poll(2) waits on it): unix, not macOS's devices (`/dev/tty`)
    let (mut out, mut restarts, mut trims) = (out, pollable(0), false);
    let noexec = token(test.as_deref(), "mcp-noexec");
    // one listener for the process's signals, also after a start again that failed (the loop goes on in process)
    let sig = CancellationToken::new();
    {
        let _rt = rt.enter();
        signals(sig.clone());
    }
    loop {
        let (mut stdin, inp) = reader(Lines::with(h.rest, h.skip), h.lines);
        let s = (h.init, h.inited);
        let at = Elect::new(o.clone(), ep.clone())
            .restarts(restarts)
            .trims(trims);
        let (code, next) = rt.block_on(run(at, o.narrow, out, s, &mut stdin, &sig));
        let Some(((init, inited), w)) = next else {
            // the host's tasks dropped (a `--sim` host's temp dir goes with them); stdin's thread goes with the
            // process
            rt.shutdown_timeout(Duration::from_secs(2));
            return code;
        };
        // what stdin's reader took and the front did not pass on goes to the process started again, with the handshake
        let (lines, rest, skip) = stop(&inp, &mut stdin);
        h = Handover {
            v: HANDOVER,
            init,
            inited,
            lines,
            rest,
            skip,
        };
        #[cfg(unix)]
        {
            let e;
            (e, out) = exec_again(w, &h, &kept, me.as_ref(), noexec);
            eprintln!(
                "x5desk mcp: starting again: {e}; this process goes on as it is (its GPU device kept, its idle \
                 memory freed)"
            );
        }
        #[cfg(not(unix))]
        {
            let _ = noexec;
            out = w;
        }
        // as an election after a yield in process: the GPU's idle memory freed once the next one is done
        (restarts, trims) = (false, true);
    }
}

/// `mcp-sim-rate=<MB/s>`: the simulated camera's rate per tunnel connection (a download uses 4).
fn rate(test: Option<&str>) -> Option<u64> {
    let r = valued(test, "mcp-sim-rate")?.parse::<f64>().ok();
    r.filter(|r| *r > 0.0).map(|r| (r * 1e6) as u64)
}

/// The endpoint, or none (tests, or an error said on stderr: this process then hosts alone).
fn endpoint(test: bool) -> Option<PathBuf> {
    crate::endpoint::path(test).unwrap_or_else(|e| {
        eprintln!("x5desk mcp: endpoint: {e}; hosting without it");
        None
    })
}

/// The client's handshake as a front kept it: its `initialize` and `notifications/initialized`.
type Shake = (Option<Value>, Option<Vec<u8>>);

/// The client's lines on `stdin` to and from its hosts (`at`, this process's `--tiers` `narrow`), written to `out`;
/// `s`: the client's handshake as a process before kept it (started again); `stop`: cancelled by a signal
/// ([`signals`]). The exit code, and when the process is to start again ([`Elect::restarts`]; not after a signal) the
/// handshake and `out` back, all written to it.
async fn run(
    at: Elect,
    narrow: Option<Tiers>,
    out: File,
    s: Shake,
    stdin: &mut mpsc::UnboundedReceiver<Vec<u8>>,
    stop: &CancellationToken,
) -> (i32, Option<(Shake, File)>) {
    let (otx, done) = match writer(out) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("x5desk mcp: {e}");
            return (1, None);
        }
    };
    let mut f = Front::resumed(at, narrow, s.0, s.1);
    let r = f.run(stdin, &otx, stop).await;
    // the listener closed first, then the host: the camera released, downloads' `.part` kept
    f.end().await;
    // all the client was sent, written: before a start again whatever it takes (the exec would cut a line under way)
    drop(otx);
    let again = r.is_ok() && f.again;
    // the writer's copy of stdout back (else dropped here: the client sees stdout's end now)
    let w = written(&done, stop, again);
    match (r, w) {
        (Ok(()), Some(w)) if again && !stop.is_cancelled() => (0, Some((f.handshake(), w))),
        (Ok(()), _) => (0, None),
        (Err(e), _) => {
            eprintln!("x5desk mcp: {e}");
            (1, None)
        }
    }
}

/// The protocol's writer's file once it wrote everything (`done`: it ended, also once the client's end is gone):
/// waited for up to 2 s, with `all` until it did or `stop` is cancelled (a signal: the process ends then).
fn written(
    done: &std::sync::mpsc::Receiver<File>,
    stop: &CancellationToken,
    all: bool,
) -> Option<File> {
    let end = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        match done.recv_timeout(Duration::from_millis(100)) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let on = match all {
                    true => !stop.is_cancelled(),
                    false => std::time::Instant::now() < end,
                };
                if !on {
                    return None;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            Ok(f) => return Some(f),
        }
    }
}

/// The version of [`Handover`]'s format.
const HANDOVER: u32 = 1;

/// The environment variable of a process started again: `<pid>:<fd>:<fd>`, its pid (an exec keeps it, a child's
/// differs: the variable stays in the environment), [`Handover`]'s descriptor and the protocol's stdout.
#[cfg(unix)]
const AGAIN: &str = "X5DESK_MCP_AGAIN";

/// What a front hands the process it starts again after its host yielded to x5desk's window (`front::Elect::restarts`:
/// the same pid, stdio and arguments, without the GPU device): the client's handshake, the lines stdin's reader took
/// and nobody passed on, the line under way. In an unlinked temp file whose descriptor `X5DESK_MCP_AGAIN` names.
#[derive(serde::Serialize, serde::Deserialize, Default, Debug, PartialEq)]
struct Handover {
    v: u32,
    init: Option<Value>,
    inited: Option<Vec<u8>>,
    lines: Vec<Vec<u8>>,
    rest: Vec<u8>,
    skip: bool,
}

/// What the process before handed over when it started this one again ([`AGAIN`], this process's): the hand-over
/// (read by [`handed`], its descriptor closed; none when it refused it, which ends the process: [`serve`]) and the
/// protocol's stdout (closed at an exec again); neither on a plain start, or (said) for a value of another process's
/// or that names no open descriptor above stdio.
fn handover() -> (Option<Handover>, Option<File>) {
    #[cfg(unix)]
    {
        use std::os::fd::FromRawFd;
        let Ok(v) = std::env::var(AGAIN) else {
            return (None, None);
        };
        // SAFETY: F_GETFD only reads whether descriptor `fd` is open
        let open = |fd: i32| unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0;
        let (h, o) = match again_fds(&v, std::process::id()) {
            Ok((h, o)) if open(h) && open(o) => (h, o),
            Ok(_) => {
                eprintln!("x5desk mcp: {AGAIN}={v}: no open descriptor; starting afresh");
                return (None, None);
            }
            Err(why) => {
                eprintln!("x5desk mcp: {AGAIN}={v}: {why}; starting afresh");
                return (None, None);
            }
        };
        // SAFETY: the descriptors the process before left open for this image alone: owned (and closed) here
        let (h, o) = unsafe { (File::from_raw_fd(h), File::from_raw_fd(o)) };
        // SAFETY: F_SETFD on our own descriptor: only whether an exec closes it
        unsafe {
            libc::fcntl(
                std::os::fd::AsRawFd::as_raw_fd(&o),
                libc::F_SETFD,
                libc::FD_CLOEXEC,
            )
        };
        (handed(h), Some(o))
    }
    #[cfg(not(unix))]
    (None, None)
}

/// [`AGAIN`]'s value `v` in process `me`: the hand-over's descriptor and stdout's, each above stdio; else why not.
#[cfg(unix)]
fn again_fds(v: &str, me: u32) -> Result<(i32, i32), &'static str> {
    let fd = |s: &str| s.parse::<i32>().ok().filter(|&n| n > 2);
    match v.split(':').collect::<Vec<_>>()[..] {
        [p, h, o] => match (p.parse::<u32>(), fd(h), fd(o)) {
            (Ok(p), _, _) if p != me => Err("another process's"),
            (Ok(_), Some(h), Some(o)) if h != o => Ok((h, o)),
            (Ok(_), _, _) => Err("no descriptors above stdio"),
            _ => Err("not <pid>:<fd>:<fd>"),
        },
        _ => Err("not <pid>:<fd>:<fd>"),
    }
}

/// Said when [`handed`] refuses a hand-over: the process ends ([`serve`]).
#[cfg(unix)]
const UNHANDED: &str = "the client's session not handed over; ending";

/// The hand-over in `f` (closed here): an unlinked regular file, as [`handover_file`] leaves it, read whole, of a
/// known version; none (said) otherwise.
#[cfg(unix)]
fn handed(mut f: File) -> Option<Handover> {
    use std::os::unix::fs::MetadataExt;
    if !f.metadata().is_ok_and(|m| m.is_file() && m.nlink() == 0) {
        eprintln!("x5desk mcp: {AGAIN}: not an unlinked file; {UNHANDED}");
        return None;
    }
    let mut b = vec![];
    let h = f.read_to_end(&mut b).map_err(|e| e.to_string());
    match h.and_then(|_| serde_json::from_slice::<Handover>(&b).map_err(|e| e.to_string())) {
        Ok(h) if h.v == HANDOVER => {
            eprintln!(
                "x5desk mcp: started again: its client's handshake and {} lines taken over",
                h.lines.len()
            );
            Some(h)
        }
        Ok(h) => {
            eprintln!("x5desk mcp: {AGAIN}: version {} unknown; {UNHANDED}", h.v);
            None
        }
        Err(e) => {
            eprintln!("x5desk mcp: {AGAIN}: {e}; {UNHANDED}");
            None
        }
    }
}

/// `h` in an unlinked 0600 temp file, at its start (a file that could not be unlinked is an error: it would stay).
#[cfg(unix)]
fn handover_file(h: &Handover) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let p = std::env::temp_dir().join(format!(
        "x5desk-mcp-again-{}-{}",
        std::process::id(),
        crate::job::random()
    ));
    let at = |e: std::io::Error| std::io::Error::new(e.kind(), format!("{}: {e}", p.display()));
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&p)
        .map_err(at)?;
    std::fs::remove_file(&p).map_err(at)?;
    serde_json::to_writer(&mut f, h)?;
    std::io::Seek::rewind(&mut f)?;
    Ok(f)
}

// what the process inherited, found as the children of `child::stdio_only` keep it
#[cfg(unix)]
use child::{Fd, fds, ident, inherited};

/// Marks every descriptor above stdio FD_CLOEXEC but `keep` and those of `kept` that still are the same file: an exec
/// closes what the process opened itself (a GPU driver's too, also one opened without CLOEXEC), not what it inherited.
#[cfg(unix)]
fn closing(kept: &[Fd], keep: &[i32]) {
    for n in fds() {
        let same = kept.iter().any(|k| k.0 == n && ident(n) == Some(k.1));
        if n > 2 && !keep.contains(&n) && !same {
            // SAFETY: F_SETFD on a descriptor number: it changes only whether the exec closes it
            unsafe { libc::fcntl(n, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
    }
}

/// This process's executable ([`exe`]) and its file's identity (device, inode), as [`serve`] found them at its start.
#[cfg(unix)]
type Exe = (PathBuf, (u64, u64));

/// [`exe`] and its file's identity now.
#[cfg(unix)]
fn exe_ident() -> Option<Exe> {
    use std::os::unix::fs::MetadataExt;
    let p = exe()?;
    let m = std::fs::metadata(&p).ok()?;
    Some((p, (m.dev(), m.ino())))
}

/// Starts this process again (`exec`: its pid, stdio and arguments; every descriptor it opened closed at it, so the
/// GPU device goes with the old image, the ones it inherited (`kept`) not), `h` in an unlinked temp file and the
/// protocol's stdout `w` named by [`AGAIN`]; stdout itself stays stderr's, so nothing another thread prints meanwhile
/// reaches the client. Only while its executable `me` is still the file it started from: macOS names it by its path,
/// where an update in place would start another binary (Linux's /proc/self/exe is the running one). Returns only when
/// it did not start: why, and `w` (closed at an exec again). `noexec` (`X5DESK_TEST=mcp-noexec`): an exec that fails.
#[cfg(unix)]
fn exec_again(
    w: File,
    h: &Handover,
    kept: &[Fd],
    me: Option<&Exe>,
    noexec: bool,
) -> (String, File) {
    use std::os::{fd::AsRawFd, unix::fs::MetadataExt, unix::process::CommandExt};
    let Some((exe, id)) = me else {
        return ("no executable".into(), w);
    };
    let now = std::fs::metadata(exe).map(|m| (m.dev(), m.ino()));
    if now.ok().as_ref() != Some(id) {
        return (format!("{} is another file now", exe.display()), w);
    }
    let exe = match noexec {
        true => PathBuf::from("/nonexistent/x5desk-mcp-noexec"),
        false => exe.clone(),
    };
    let f = match handover_file(h) {
        Ok(f) => f,
        Err(e) => return (e.to_string(), w),
    };
    let (fd, o) = (f.as_raw_fd(), w.as_raw_fd());
    closing(kept, &[fd, o]);
    // SAFETY: F_SETFD on a descriptor of ours: whether the exec closes it
    let set = |n: i32, fl: i32| unsafe { libc::fcntl(n, libc::F_SETFD, fl) } >= 0;
    if !set(fd, 0) || !set(o, 0) {
        let e = std::io::Error::last_os_error().to_string();
        set(o, libc::FD_CLOEXEC);
        return (e, w);
    }
    let mut a = std::env::args_os();
    let mut c = std::process::Command::new(exe);
    if let Some(a0) = a.next() {
        c.arg0(a0);
    }
    let v = format!("{}:{fd}:{o}", std::process::id());
    // SAFETY: a zeroed sigaction is a valid value; with a null new action sigaction(2) only reads the current one into
    // `old`, which is ours
    let pipe = unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        (libc::sigaction(libc::SIGPIPE, std::ptr::null(), &mut old) == 0).then_some(old)
    };
    let e = c.args(a).env(AGAIN, v).exec();
    // std set SIGPIPE to SIG_DFL for the new image and leaves it so when execvp fails: a write to the client's closed
    // stdout would then kill this process instead of failing (EPIPE), and its host would never end in order
    if let Some(p) = pipe {
        // SAFETY: the action read above, as it was
        unsafe { libc::sigaction(libc::SIGPIPE, &p, std::ptr::null_mut()) };
    }
    // the children it starts from now on get none of the protocol's stdout
    set(o, libc::FD_CLOEXEC);
    (e.to_string(), w)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A stopped reader takes nothing more off its descriptor: the lines it cut that nobody took and the line under
    /// way come back from `stop` (what a process that starts again hands over), and what is written after it stays
    /// for the next reader; the lines handed over come first in that one, which goes on with the line under way.
    #[cfg(unix)]
    #[test]
    fn reader_stops() {
        use std::os::fd::{AsRawFd, FromRawFd};
        let mut fds = [0; 2];
        // SAFETY: pipe(2) fills our two-element array with descriptors we own from here on
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // SAFETY: each descriptor owned by one File alone
        let (r, mut w) = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
        let (mut rx, st) = reader_at(r.as_raw_fd(), Lines::default(), vec![b"first\n".to_vec()]);
        w.write_all(b"{\"a\":1}\n{\"b\":2}\n{\"c\"").unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        let mut got = vec![];
        while got.len() < 2 && std::time::Instant::now() < end {
            match rx.try_recv() {
                Ok(l) => got.push(l),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert_eq!(got, [b"first\n".to_vec(), b"{\"a\":1}\n".to_vec()]);
        // the reader has cut the third line's start too once the second is in the channel
        while std::time::Instant::now() < end && st.lock().unwrap().ls.rest_len() < 4 {
            std::thread::sleep(Duration::from_millis(10))
        }
        let (lines, rest, skip) = stop(&st, &mut rx);
        assert_eq!(
            (lines, rest, skip),
            (vec![b"{\"b\":2}\n".to_vec()], b"{\"c\"".to_vec(), false)
        );
        w.write_all(b":3}\n").unwrap();
        // the stopped reader woke at it and took nothing
        std::thread::sleep(Duration::from_millis(400));
        let (mut rx2, _st2) = reader_at(
            r.as_raw_fd(),
            Lines::with(b"{\"c\"".to_vec(), false),
            vec![b"x\n".to_vec()],
        );
        let mut v = vec![];
        while v.len() < 2 && std::time::Instant::now() < end {
            match rx2.try_recv() {
                Ok(l) => v.push(l),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert_eq!(v, [b"x\n".to_vec(), b"{\"c\":3}\n".to_vec()]);
        // its end: the second reader gone (its sender dropped) before the descriptor closes, so no thread of this test
        // reads a descriptor number another test opens next
        drop(w);
        let gone = loop {
            match rx2.try_recv() {
                Err(mpsc::error::TryRecvError::Disconnected) => break true,
                _ if std::time::Instant::now() >= end => break false,
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        assert!(gone, "the reader ended at the end of its pipe");
        drop(r);
    }

    /// poll(2) waits on pipes and ptys (a terminal's stdin), not on macOS's devices (`/dev/null`, `/dev/tty`: POLLNVAL
    /// at once). A reader of one of those reads outside the lock, so `stop` never waits for its input; non-blocking,
    /// it ends at EAGAIN (as before stage 6) rather than spinning. `/dev/tty` in a child of this test under
    /// `script(1)` (a terminal of its own), whose stdin is kept open: its end would end the tty's input.
    #[cfg(unix)]
    #[test]
    fn tty_reader() {
        use std::os::fd::{AsRawFd, FromRawFd};
        #[cfg(target_os = "macos")]
        if std::env::var_os("X5_MCP_TTY").is_some() {
            use std::os::unix::fs::OpenOptionsExt;
            let t = File::open("/dev/tty").unwrap();
            assert!(!pollable(t.as_raw_fd()), "poll(2) waits on /dev/tty");
            let (mut rx, st) = reader_at(t.as_raw_fd(), Lines::default(), vec![]);
            // a reader holding the lock in read(2) would by now
            std::thread::sleep(Duration::from_millis(300));
            let (tx, done) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = stop(&st, &mut rx);
                let _ = tx.send(());
            });
            let stopped = done.recv_timeout(Duration::from_secs(2)).is_ok();
            assert!(stopped, "stop waited for the tty's input");
            let n = (File::options().read(true))
                .custom_flags(libc::O_NONBLOCK)
                .open("/dev/tty")
                .unwrap();
            let (mut rx, _st) = reader_at(n.as_raw_fd(), Lines::default(), vec![]);
            let end = std::time::Instant::now() + Duration::from_secs(2);
            let ended = loop {
                match rx.try_recv() {
                    Err(mpsc::error::TryRecvError::Disconnected) => break true,
                    _ if std::time::Instant::now() >= end => break false,
                    _ => std::thread::sleep(Duration::from_millis(10)),
                }
            };
            assert!(ended, "a non-blocking tty's reader spins on EAGAIN");
            // never closed: a close waits for the first reader's read(2) (macOS); the process ends
            std::mem::forget((t, n));
            return;
        }
        let mut fds = [0; 2];
        // SAFETY: pipe(2) fills our two-element array with descriptors we own from here on
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // SAFETY: each descriptor owned by one File alone
        let p = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
        assert!(pollable(p.0.as_raw_fd()));
        // SAFETY: posix_openpt gives a descriptor we own; grantpt, unlockpt and ptsname only read it (ptsname's static
        // buffer copied at once; no other test calls it)
        let m = unsafe {
            let m = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            assert!(m >= 0 && libc::grantpt(m) == 0 && libc::unlockpt(m) == 0);
            let n = std::ffi::CStr::from_ptr(libc::ptsname(m)).to_owned();
            (
                File::from_raw_fd(m),
                std::path::PathBuf::from(n.to_str().unwrap()),
            )
        };
        let s = (File::options().read(true).write(true).open(&m.1)).unwrap();
        assert!(pollable(s.as_raw_fd()), "a pty's slave");
        let null = File::open("/dev/null").unwrap();
        assert_eq!(pollable(null.as_raw_fd()), !cfg!(target_os = "macos"));
        #[cfg(target_os = "macos")]
        {
            let mut c = std::process::Command::new("/usr/bin/script");
            // its stdio only: no socket another test makes meanwhile goes with it (`remote::stdio_only`)
            crate::remote::stdio_only(&mut c);
            let c = c
                .args(["-q", "/dev/null"])
                .arg(std::env::current_exe().unwrap())
                .args([
                    "cli::tests::tty_reader",
                    "--exact",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("X5_MCP_TTY", "1")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            let mut c = crate::remote::spawn(c).unwrap();
            let (keep, pid) = (c.stdin.take(), c.id());
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(c.wait_with_output()));
            let o = rx
                .recv_timeout(Duration::from_secs(60))
                .unwrap_or_else(|_| {
                    // SAFETY: kill(2) on the script(1) this test started; it takes its child along
                    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
                    panic!("the tty child still runs")
                });
            let o = o.unwrap();
            drop(keep);
            let said = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
            assert!(o.status.success() && said.contains("1 passed"), "{said}");
        }
        drop((p, m, s, null));
    }

    /// The protocol's writer waited for before a start again until it wrote everything (an exec would cut a line under
    /// way), however long, unless a signal comes; else up to 2 s. Its file comes back once it ended.
    #[test]
    fn written_all() {
        let stop = CancellationToken::new();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2500));
            let _ = tx.send(File::open(std::env::current_exe().unwrap()).unwrap());
        });
        let t0 = std::time::Instant::now();
        assert!(written(&rx, &stop, true).is_some(), "all written");
        assert!(t0.elapsed() >= Duration::from_millis(2500));
        t.join().unwrap();
        // a writer that never ends (its client reads nothing more): the bound, not a wait without one
        let (_tx, rx) = std::sync::mpsc::channel();
        let t0 = std::time::Instant::now();
        assert!(written(&rx, &stop, false).is_none());
        let took = t0.elapsed();
        assert!(
            took >= Duration::from_secs(2) && took < Duration::from_secs(10),
            "{took:?}"
        );
        let s2 = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            s2.cancel()
        });
        assert!(
            written(&rx, &stop, true).is_none(),
            "a signal ends the wait"
        );
    }

    /// The hand-over's variable counts only in the process that set it (its pid: an exec keeps it, a child inherits
    /// the variable with another) and names two descriptors above stdio.
    #[cfg(unix)]
    #[test]
    fn again_value() {
        assert_eq!(again_fds("42:5:7", 42), Ok((5, 7)));
        assert_eq!(again_fds("42:5:7", 43), Err("another process's"));
        for v in ["42:1:7", "42:5:2", "42:5:5", "42:x:7", "42:5:-1"] {
            assert_eq!(again_fds(v, 42), Err("no descriptors above stdio"), "{v}");
        }
        for v in ["", "5", "x", "42:5", "42:5:7:8", "-1:5:7", "a:5:7"] {
            assert_eq!(again_fds(v, 42), Err("not <pid>:<fd>:<fd>"), "{v}");
        }
    }

    /// The tests that mark this process's descriptors CLOEXEC (`closing`), one at a time, and apart from those that
    /// need an inheritable one of theirs left so (`remote::tests::reach`).
    #[cfg(unix)]
    pub(crate) static FDS: Mutex<()> = Mutex::new(());

    /// A start again whose exec failed leaves SIGPIPE as it was (Rust's start ignores it), not as std sets it for the
    /// new image (SIG_DFL), so a write to a client's closed stdout fails instead of killing the process; the protocol's
    /// stdout is CLOEXEC again.
    #[cfg(unix)]
    #[test]
    fn exec_failed() {
        use std::os::fd::AsRawFd;
        let _l = FDS.lock().unwrap_or_else(PoisonError::into_inner);
        let pipe = || {
            // SAFETY: a zeroed sigaction is a valid value; a null new action only reads the current one into ours
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                assert_eq!(
                    libc::sigaction(libc::SIGPIPE, std::ptr::null(), &mut old),
                    0
                );
                old.sa_sigaction
            }
        };
        assert_eq!(pipe(), libc::SIG_IGN, "as Rust's start leaves it");
        let (_r, w) = std::io::pipe().unwrap();
        let w = File::from(std::os::fd::OwnedFd::from(w));
        let me = exe_ident().unwrap();
        let (e, w) = exec_again(w, &Handover::default(), &inherited(), Some(&me), true);
        let after = pipe();
        // back before any assert, so no other test of this process meets SIG_DFL
        // SAFETY: SIG_IGN, as Rust's start sets it
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
        assert!(e.contains("No such file"), "{e}");
        assert_eq!(after, libc::SIG_IGN, "SIGPIPE after the failed exec");
        // SAFETY: F_GETFD only reads the flags of a descriptor this test owns
        let fl = unsafe { libc::fcntl(w.as_raw_fd(), libc::F_GETFD) };
        assert_eq!(fl, libc::FD_CLOEXEC);
    }

    /// No start again once the executable's path names another file than at the start (macOS: x5desk updated in
    /// place): said, and nothing exec'd (the file here is not executable, so an exec would fail otherwise).
    #[cfg(unix)]
    #[test]
    fn exec_moved() {
        use std::os::unix::fs::MetadataExt;
        let _l = FDS.lock().unwrap_or_else(PoisonError::into_inner);
        let p = std::env::temp_dir().join(format!("x5desk-mcp-moved-{}", std::process::id()));
        std::fs::write(&p, b"old").unwrap();
        let m = std::fs::metadata(&p).unwrap();
        let me = (p.clone(), (m.dev(), m.ino()));
        let n = p.with_extension("new");
        std::fs::write(&n, b"new").unwrap();
        std::fs::rename(&n, &p).unwrap();
        let (_r, w) = std::io::pipe().unwrap();
        let w = File::from(std::os::fd::OwnedFd::from(w));
        let (e, _w) = exec_again(w, &Handover::default(), &inherited(), Some(&me), false);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(e, format!("{} is another file now", p.display()));
    }

    /// What a start again closes: the descriptors the process opened, not those it inherited (open without CLOEXEC when
    /// `serve` began; an AppImage's keepalive pipe), unless one of those numbers is another file by then.
    #[cfg(unix)]
    #[test]
    fn inherited_kept() {
        use std::os::fd::{AsRawFd, OwnedFd};
        let _l = FDS.lock().unwrap_or_else(PoisonError::into_inner);
        let pipe = || {
            let (r, w) = std::io::pipe().unwrap();
            (OwnedFd::from(r), OwnedFd::from(w))
        };
        // SAFETY: F_GETFD on a descriptor this test owns only reads its flags
        let flags = |f: &OwnedFd| unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GETFD) };
        // SAFETY: F_SETFD on a descriptor this test owns: only whether an exec closes it
        let plain =
            |f: &OwnedFd| assert_eq!(unsafe { libc::fcntl(f.as_raw_fd(), libc::F_SETFD, 0) }, 0);
        let (r1, w1) = pipe();
        plain(&r1);
        let kept = inherited();
        assert!(kept.iter().any(|k| k.0 == r1.as_raw_fd()), "{kept:?}");
        assert!(
            !kept.iter().any(|k| k.0 == w1.as_raw_fd()),
            "CLOEXEC: not inherited"
        );
        // opened later without CLOEXEC (a driver's), and a number of the inherited that is another file now
        let ((r2, _w2), (r3, _w3)) = (pipe(), pipe());
        plain(&r2);
        plain(&r3);
        let mut stale = kept.clone();
        stale.push((r3.as_raw_fd(), (u64::MAX, u64::MAX)));
        plain(&w1);
        closing(&stale, &[w1.as_raw_fd()]);
        assert_eq!(flags(&r1), 0, "inherited: kept open at the exec");
        assert_eq!(flags(&w1), 0, "kept by the caller");
        assert_eq!(
            flags(&r2),
            libc::FD_CLOEXEC,
            "opened later: closed at the exec"
        );
        assert_eq!(
            flags(&r3),
            libc::FD_CLOEXEC,
            "another file by now: closed at the exec"
        );
    }

    /// What a process hands the one it starts again: in an unlinked file, read back as written; a file still linked
    /// (or not regular), a version this binary does not know and a file that does not parse are refused (the process
    /// then ends: `serve`, `app/tests/mcp.rs` `again_refused`).
    #[cfg(unix)]
    #[test]
    fn handover_format() {
        let h = Handover {
            v: HANDOVER,
            init: Some(json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize" })),
            inited: Some(b"{\"method\":\"notifications/initialized\"}\n".to_vec()),
            lines: vec![b"{\"id\":1}\n".to_vec(), vec![0xff, b'\n']],
            rest: b"{\"i".to_vec(),
            skip: false,
        };
        assert_eq!(handed(handover_file(&h).unwrap()), Some(h));
        let newer = Handover {
            v: HANDOVER + 1,
            ..Default::default()
        };
        assert_eq!(handed(handover_file(&newer).unwrap()), None);
        let p = std::env::temp_dir().join(format!("x5desk-mcp-linked-{}", std::process::id()));
        let ok = Handover {
            v: HANDOVER,
            ..Default::default()
        };
        std::fs::write(&p, serde_json::to_vec(&ok).unwrap()).unwrap();
        assert_eq!(handed(File::open(&p).unwrap()), None, "still linked");
        std::fs::remove_file(&p).unwrap();
        let f = handover_file(&Handover::default()).unwrap();
        f.set_len(3).unwrap();
        assert_eq!(handed(f), None, "cut short");
        assert_eq!(handed(File::open("/dev/null").unwrap()), None, "not a file");
    }

    fn p(s: &str) -> Result<Cmd, String> {
        parse(&s.split_whitespace().map(OsString::from).collect::<Vec<_>>())
    }

    /// A test-hook host without `--sim` reaches no real camera unless `realcam` asks for it; `--sim` and a host
    /// without the hook are as they were.
    #[test]
    fn real_camera() {
        assert!(nocam(Some(""), false) && nocam(Some("mcp-print,gpu-open-fail"), false));
        assert!(!nocam(Some("mcp-print, realcam"), false));
        assert!(!nocam(Some("mcp-sim-dir"), true) && !nocam(None, false) && !nocam(None, true));
    }

    /// `mcp-sim-dir=<dir>` names a dir (the last one counts), apart from the bare token.
    #[test]
    fn sim_dir() {
        let t = Some("mcp-print, mcp-sim-dir=/a/b,realcam");
        assert_eq!(valued(t, "mcp-sim-dir"), Some("/a/b"));
        assert!(!token(t, "mcp-sim-dir"));
        assert_eq!(
            valued(Some("mcp-sim-dir=/x,mcp-sim-dir=/y"), "mcp-sim-dir"),
            Some("/y")
        );
        assert_eq!(valued(Some("mcp-sim-dir"), "mcp-sim-dir"), None);
        assert_eq!(valued(Some("mcp-sim-dirs=/x"), "mcp-sim-dir"), None);
        assert_eq!(valued(None, "mcp-sim-dir"), None);
    }

    /// A test-hook host without `--sim` keeps its files in its own dir with its tiers from the environment (a real
    /// camera's at most `read,local`), or with `mcp-dir=<dir>` in that dir with its tiers from `<dir>/mcp`;
    /// `--sim` and a host without the hook have none of it (`mcp-sim-dir=` is not `mcp-dir=`).
    #[test]
    fn hook_dirs() {
        let mine = || PathBuf::from("/tmp/x5desk-mcp-1");
        let (d, t) = hook_dir(Some("realcam"), false, mine());
        assert_eq!(d, Some(mine()));
        assert!(t.is_none());
        let (d, t) = hook_dir(Some("realcam, mcp-dir=/a/b,mcp-print"), false, mine());
        assert_eq!(d.as_deref(), Some(Path::new("/a/b")));
        assert!(
            matches!(&t, Some(config::Source::File(f)) if f == Path::new("/a/b/mcp")),
            "{t:?}"
        );
        let (d, t) = hook_dir(Some("mcp-sim-dir=/a/b"), false, mine());
        assert_eq!((d, t.is_none()), (Some(mine()), true));
        for (test, sim) in [(Some("mcp-dir=/a"), true), (None, false), (None, true)] {
            let (d, t) = hook_dir(test, sim, mine());
            assert!(d.is_none() && t.is_none(), "{test:?} {sim}");
        }
    }

    #[test]
    fn args() {
        let t = |s: &str| Tiers::parse(s).unwrap();
        assert_eq!(
            p(""),
            Ok(Cmd::Serve {
                sim: false,
                tiers: None,
                allow: vec![]
            })
        );
        assert_eq!(
            p("--sim --tiers read,local --allow-dir /a --allow-dir=/b --tiers=read,camera"),
            Ok(Cmd::Serve {
                sim: true,
                tiers: Some(t("read")),
                allow: vec!["/a".into(), "/b".into()]
            }),
            "--tiers twice: both narrow"
        );
        assert_eq!(
            p("enable --tiers read,local"),
            Ok(Cmd::Enable(t("read,local")))
        );
        assert_eq!(p("enable --tiers=delete"), Ok(Cmd::Enable(t("delete"))));
        assert_eq!(
            p("enable --tiers read,player"),
            Ok(Cmd::Enable(t("read,player")))
        );
        assert_eq!(
            p("--tiers player"),
            Ok(Cmd::Serve {
                sim: false,
                tiers: Some(t("player")),
                allow: vec![]
            })
        );
        assert!(USAGE.contains("untested, player"));
        assert_eq!(p("disable"), Ok(Cmd::Disable));
        assert_eq!(p("--print-config"), Ok(Cmd::Print));
        assert_eq!(p("--help"), Ok(Cmd::Help));
        assert_eq!(p("gpu-check"), Ok(Cmd::GpuCheck(vec![])));
        assert_eq!(p("render-worker"), Ok(Cmd::RenderWorker));
        let a = |n: &str, v| Adapter {
            name: n.into(),
            vendor: v,
            device: 2,
            driver: "x 1.0".into(),
        };
        let skip =
            |a: &Adapter| OsString::from(format!("--skip={}", serde_json::to_string(a).unwrap()));
        let args = ["gpu-check".into(), skip(&a("A", 1)), skip(&a("B: c", 3))];
        assert_eq!(
            parse(&args),
            Ok(Cmd::GpuCheck(vec![a("A", 1), a("B: c", 3)]))
        );
        for bad in [
            "--bogus",
            "file.insv",
            "--tiers",
            "--tiers all",
            "--allow-dir",
            "enable",
            "enable read",
            "enable --tiers read extra",
            "disable now",
            "--print-config --sim",
            "--simx",
            "gpu-check --sim",
            "--sim gpu-check",
            "gpu-check --skip",
            "gpu-check --skip {}",
            "gpu-check --skip=4090",
            "render-worker --sim",
            "--sim render-worker",
        ] {
            assert!(p(bad).is_err(), "{bad}");
        }
        assert!(p("--tiers all").unwrap_err().contains("unknown tier"));
    }

    /// The self-test child's line: one JSON line of version 1, read back as it was, whether it passed, failed at a
    /// step, panicked or had no backend.
    #[test]
    fn gpu_line() {
        use crate::render::{Backend, tests::Fake};
        use std::sync::Arc;
        let b = |f| Backend {
            render: Some(Arc::new(f)),
        };
        let l = gpu_check(&b(Fake::Ok));
        assert!(!l.contains('\n'), "{l}");
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!((&v["v"], &v["ok"]), (&json!(1), &json!(true)), "{l}");
        assert_eq!(v["info"]["adapter"], "Fake GPU");
        assert_eq!(
            gpu_checked(&format!("{l}\n")),
            Ok(crate::render::tests::info())
        );
        let l = gpu_check(&b(Fake::Fails));
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(
            (&v["v"], &v["ok"], &v["step"]),
            (&json!(1), &json!(false), &json!(3)),
            "{l}"
        );
        let e = gpu_checked(&l).unwrap_err();
        assert_eq!(e.0, Some(3));
        assert!(e.1.contains("cannot decode"), "{e:?}");
        let e = gpu_checked(&gpu_check(&b(Fake::Panics))).unwrap_err();
        assert_eq!(e.0, None);
        assert!(e.1.contains("panicked: the driver went away"), "{e:?}");
        assert_eq!(
            gpu_checked(&gpu_check(&Backend::default())),
            Err((None, NO_GPU.to_string()))
        );
        // the lines before it name the adapters tried, the last one the one a crash or hang was on
        let a = |n: &str| Adapter {
            name: n.into(),
            ..Default::default()
        };
        let out = format!("{}\n{}\n", trying(&a("A")), trying(&a("B")));
        assert_eq!(gpu_trying(&out), Some(a("B")));
        assert_eq!(gpu_trying(&format!("{out}{l}\n")), Some(a("B")));
        assert_eq!(gpu_trying(&l), None);
        assert_eq!(gpu_trying(""), None);
        for bad in [
            "",
            "x5desk: oops",
            r#"{"v":2,"ok":true}"#,
            r#"{"v":1}"#,
            r#"{"v":1,"ok":true}"#,
        ] {
            let e = gpu_checked(bad).unwrap_err();
            assert!(
                e.0.is_none() && e.1.starts_with("the GPU check's answer"),
                "{bad}: {e:?}"
            );
        }
    }

    /// A server started with SIGCHLD ignored (Linux then reaps its children itself) waits for its `gpu-check` child: in
    /// a child process of this test, whose disposition it changes.
    #[cfg(unix)]
    #[test]
    fn reaps() {
        if std::env::var_os("X5_MCP_REAP").is_some() {
            // SAFETY: SIG_IGN is a valid disposition, in a process that runs this test alone
            unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
            reap_own();
            let mut sh = std::process::Command::new("/bin/sh");
            let mut c =
                crate::remote::spawn(crate::remote::stdio_only(&mut sh).args(["-c", "exit 3"]))
                    .unwrap();
            assert_eq!(c.wait().unwrap().code(), Some(3));
            return;
        }
        let mut c = std::process::Command::new(std::env::current_exe().unwrap());
        crate::remote::stdio_only(&mut c);
        c.args([
            "cli::tests::reaps",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("X5_MCP_REAP", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
        let o = (crate::remote::spawn(&mut c).unwrap())
            .wait_with_output()
            .unwrap();
        let said = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success() && said.contains("1 passed"), "{said}");
    }

    #[test]
    fn tokens() {
        assert!(token(Some("mcp-print, mcp-sim-dir"), "mcp-sim-dir"));
        assert!(!token(Some("mcp-sim-dirs"), "mcp-sim-dir"));
        assert!(!token(None, "mcp-print"));
    }

    #[test]
    fn print_config() {
        assert!(
            refused(Path::new(
                "/Volumes/x5desk/x5desk.app/Contents/MacOS/x5desk"
            ))
            .is_some()
        );
        let tr = "/private/var/folders/x/T/AppTranslocation/ABC/d/x5desk.app/Contents/MacOS/x5desk";
        assert!(refused(Path::new(tr)).unwrap().contains("Translocation"));
        assert_eq!(
            refused(Path::new("/Applications/x5desk.app/Contents/MacOS/x5desk")),
            None
        );
        // AppImages are Linux's
        #[cfg(unix)]
        {
            // an AppImage: the file, never its mount; without the runtime's variables the mount is refused
            let (m, img) = ("/tmp/.mount_x5deskAbC12", "/home/a/x5desk.AppImage");
            let bin = PathBuf::from(m).join("usr/bin/x5desk");
            let os = |s: &str| Some(OsString::from(s));
            assert_eq!(named(bin.clone(), os(img), os(m)), PathBuf::from(img));
            assert_eq!(named(bin.clone(), None, None), bin);
            assert_eq!(named(bin.clone(), os("x5desk.AppImage"), os(m)), bin);
            assert!(refused(&bin).unwrap().contains("AppImage"));
            let x = PathBuf::from("/tmp/appimage_extracted_0520453c/usr/bin/x5desk");
            assert!(refused(&x).is_some());
            assert_eq!(
                named(x, os(img), os("/tmp/appimage_extracted_0520453c")),
                PathBuf::from(img)
            );
            let usr = PathBuf::from("/usr/bin/x5desk");
            assert_eq!(named(usr.clone(), os(img), os(m)), usr);
            assert_eq!(refused(&usr), None);
        }
        let exe = "/Users/a b/it's/x5desk";
        let c = configs(exe);
        // Claude Desktop on Linux writes its config over while it runs: an entry added then is dropped
        assert!(c.contains("edited while Claude Desktop is quit"), "{c}");
        if !cfg!(windows) {
            assert!(
                c.contains(r"x5desk -- '/Users/a b/it'\''s/x5desk' mcp"),
                "{c}"
            );
            assert!(configs("/usr/bin/x5desk").contains("x5desk -- /usr/bin/x5desk mcp"));
        }
        let j: serde_json::Value = serde_json::from_str(&c[c.find('{').unwrap()..]).unwrap();
        assert_eq!(
            j["mcpServers"]["x5desk"],
            json!({ "command": exe, "args": ["mcp"] })
        );
    }
}

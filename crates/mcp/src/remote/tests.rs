//! `Remote` and the render worker as the window's host uses them, without the app: the worker is this test binary run
//! again as a child (`worker` below, with `X5_MCP_WORKER` naming its fake's mode), the same loop `x5desk mcp
//! render-worker` runs over a fake backend whose runs make frames by themselves; a few children are `/bin/sh` scripts
//! (one that ends at once, one that speaks another version), one speaks the protocol by hand (a race the loop does not
//! make at will). Hosts on simulated cameras, files in temp dirs.

use super::*;
use crate::{
    Host, Opts, Tiers,
    config::Source,
    host::{Attach, CLOSED},
    render::{Backend, Kind, Phase, Want},
    renders::Renders,
    server::render::tests::{REC, cat, info},
    sim,
    window::{
        END, HostSt, Hosting,
        tests::{Cli, Dir, Win, client, end, until, wopts},
    },
};
use child::{ROOM, Range, bound, close_range, keeping, keeping_by};
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering::SeqCst},
};

/// `k=<n>` in mode `m`.
fn num(m: &str, k: &str) -> Option<u64> {
    (m.split(',')).find_map(|w| w.strip_prefix(k)?.strip_prefix('=')?.parse().ok())
}

/// The worker child's fake backend, its mode from `X5_MCP_WORKER` (`frames=<n>`, `ms=<n>`, `submit-ms=<n>`,
/// `trim-ms=<n>`, `probe-fail`, `lose`, `lose-still`, `stall`, `stall-still`, `start-dies`, `start-held`, `no-raft`,
/// `gate=<dir>`): plans as the host's fake's (a still one frame, an export `frames`, 10 by default), each check said on
/// stderr with its RAFT wish; a start that comes up in 50 ms, said in its log (its cache dir too) and on stderr
/// (`start-dies`: the process ends there, exit code 5; `start-held`: the first waits up to 10 s for its halt, which it
/// says in its log and fails with, else comes up; `no-raft`: its GPU without RAFT; `gate`: it waits up to 10 s for
/// `<dir>/start`); a submit
/// said on stderr with its file, answered after `submit-ms` (0; `gate`: once `<dir>/submit` is there, up to 10 s);
/// runs that make a frame every `ms` (50) into their `.part` and publish it (a still as a JPEG),
/// stopped at the next frame by a cancel (an export with `lose`, a still with `lose-still`, fails as a lost device
/// after 2 frames or its one, an export with `stall` or a still with `stall-still` makes none and takes no cancel);
/// probes and trims (after `trim-ms`, 0) said in the log (a probe with `probe-fail` fails and the device reads dead);
/// a wedge in the GPU's info.
struct Auto {
    frames: u64,
    ms: u64,
    submit: u64,
    trim: u64,
    fail: bool,
    lose: bool,
    lose_still: bool,
    stall: bool,
    stall_still: bool,
    dies: bool,
    /// `start-held`, until its first start
    held: AtomicBool,
    no_raft: bool,
    gate: Option<PathBuf>,
    gpu: Mutex<GpuSt>,
    log: Mutex<Option<Say>>,
}

impl Auto {
    fn new(m: &str) -> Auto {
        let on = |f: &str| m.split(',').any(|w| w == f);
        Auto {
            frames: num(m, "frames").unwrap_or(10),
            ms: num(m, "ms").unwrap_or(50),
            submit: num(m, "submit-ms").unwrap_or(0),
            trim: num(m, "trim-ms").unwrap_or(0),
            fail: on("probe-fail"),
            lose: on("lose"),
            lose_still: on("lose-still"),
            stall: on("stall"),
            stall_still: on("stall-still"),
            dies: on("start-dies"),
            held: AtomicBool::new(on("start-held")),
            no_raft: on("no-raft"),
            gate: (m.split(',')).find_map(|w| Some(PathBuf::from(w.strip_prefix("gate=")?))),
            gpu: Mutex::new(GpuSt::Off),
            log: Mutex::default(),
        }
    }

    /// Waits up to 10 s for `<gate>/<f>` (no gate: nothing to wait for).
    fn pass(&self, f: &str) {
        let Some(g) = &self.gate else { return };
        let end = Instant::now() + Duration::from_secs(10);
        while !g.join(f).exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10))
        }
    }

    fn say(&self, l: &str) {
        if let Some(f) = self.log.lock().unwrap().clone() {
            f(l.into())
        }
    }
}

/// A start's log sink.
type Say = Arc<dyn Fn(String) + Send + Sync>;

/// A run of the fake: the state its thread sets, its stop.
struct ARun {
    st: Mutex<RunSt>,
    stop: AtomicBool,
}

impl Run for ARun {
    fn state(&self) -> RunSt {
        self.st.lock().unwrap().clone()
    }
    fn cancel(&self) {
        self.stop.store(true, Relaxed)
    }
}

impl Render for Auto {
    fn catalog(&self) -> Catalog {
        cat()
    }
    fn check(&self, r: &Req) -> Result<Plan, String> {
        eprintln!("fake: check raft={:?}", r.want.raft);
        let still = r.kind == Kind::Still;
        let stem = r.files[0].file_stem().unwrap().to_str().unwrap();
        Ok(Plan {
            frames: if still { 1 } else { self.frames },
            secs: 0.4,
            size: [64, 32],
            codec: (!still).then(|| "h265".into()),
            ten_bit: false,
            raft: r.want.raft.unwrap_or(true),
            blur: vec![],
            search: 0,
            mbps: None,
            qp: None,
            tracks: vec![],
            stem: format!("{stem}_{}", if still { "still" } else { "p360" }),
            ext: if still { "jpg" } else { "mp4" },
            bytes: 1000,
            settings: json!({ "width": 64, "height": 32, "blur": [] }),
        })
    }
    fn start(&self, s: &Start) -> Result<GpuInfo, String> {
        if self.dies {
            crate::cli::quit(5)
        }
        if self.held.swap(false, Relaxed) {
            (s.log)("fake: start held".into());
            let end = Instant::now() + Duration::from_secs(10);
            while !s.halt.load(Relaxed) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(10))
            }
            if s.halt.load(Relaxed) {
                (s.log)("fake: start halted".into());
                return Err("fake: the start halted".into());
            }
        }
        self.pass("start");
        std::thread::sleep(Duration::from_millis(50));
        *self.log.lock().unwrap() = Some(s.log.clone());
        (s.log)("fake: up".into());
        if let Some(c) = &s.cubecl {
            (s.log)(format!("fake: cubecl {c:?}"))
        }
        eprintln!("fake: on stderr");
        let mut i = info();
        if self.no_raft {
            i.raft = Some("fake: no RAFT".into())
        }
        *self.gpu.lock().unwrap() = GpuSt::Ready(i.clone());
        Ok(i)
    }
    fn gpu(&self) -> GpuSt {
        self.gpu.lock().unwrap().clone()
    }
    fn selftest(&self, _: &[Adapter], _: &dyn Fn(&Adapter)) -> Result<GpuInfo, (u8, String)> {
        Err((1, "no self-test here".into()))
    }
    fn probe(&self) -> Result<(), String> {
        self.say("fake: probed");
        if !self.fail {
            return Ok(());
        }
        let w = "fake: the readback timed out";
        *self.gpu.lock().unwrap() = GpuSt::Dead(w.into());
        Err(w.into())
    }
    fn submit(
        &self,
        r: Req,
        p: &Plan,
        dst: &Path,
        part: media::part::Part,
        _: Lane,
    ) -> Result<Arc<dyn Run>, String> {
        eprintln!("fake: submitting {}", dst.display());
        self.pass("submit");
        std::thread::sleep(Duration::from_millis(self.submit));
        let run = Arc::new(ARun {
            st: Mutex::new(RunSt::Queued),
            stop: AtomicBool::new(false),
        });
        let (x, frames, ms, still) = (run.clone(), p.frames, self.ms, r.kind == Kind::Still);
        let lose = if still { self.lose_still } else { self.lose };
        let stall = if still { self.stall_still } else { self.stall };
        let (dst, mut f) = (dst.to_path_buf(), part.f);
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let set = |s: RunSt| *x.st.lock().unwrap() = s;
            // no rate yet: an endless eta crosses the pipe too
            let at = |phase, done, eta| RunSt::Running {
                phase,
                done,
                total: frames,
                fps: 1000.0 / ms as f64,
                eta,
                concealed: 0,
                searched: 0,
            };
            std::thread::sleep(Duration::from_millis(20));
            set(at(Phase::Setup, 0, f64::INFINITY));
            if stall {
                set(at(Phase::Frames, 0, f64::INFINITY));
                loop {
                    std::thread::sleep(Duration::from_millis(ms))
                }
            }
            let mut i = 0;
            while i < frames && !x.stop.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(ms));
                if !still {
                    let _ = f.write_all(&[i as u8; 512]);
                }
                i += 1;
                set(at(Phase::Frames, i, (frames - i) as f64 * ms as f64 / 1e3));
                if lose && i == frames.min(2) {
                    return set(RunSt::Failed("fake: the GPU device was lost".into()));
                }
            }
            if still {
                let px: Vec<u8> = (0..64 * 32).flat_map(|k| [k as u8, 9, 99, 255]).collect();
                let _ = f.write_all(&media::jpeg::encode(&px, 64, 32, 90, None).unwrap());
            }
            set(at(Phase::Finishing, i, 0.0));
            let part = media::part::of(&dst);
            set(
                match media::part::finish(&part, &dst, &f, &x.stop, Ok(())) {
                    Ok(()) => RunSt::Done {
                        frames: i,
                        secs: t0.elapsed().as_secs_f64(),
                        bytes: std::fs::metadata(&dst).map_or(0, |m| m.len()),
                        concealed: 0,
                        found: None,
                    },
                    Err(e) if e == media::part::CANCELLED => RunSt::Cancelled,
                    Err(e) => RunSt::Failed(e),
                },
            )
        });
        Ok(run)
    }
    fn wedge(&self, lane: Lane, _: &str) {
        if let GpuSt::Ready(i) = &mut *self.gpu.lock().unwrap() {
            i.wedged.push(lane)
        }
    }
    fn trim(&self) {
        std::thread::sleep(Duration::from_millis(self.trim));
        self.say("fake: trimmed")
    }
}

/// The worker child: this test binary run again with `X5_MCP_WORKER` set (else nothing), the loop `x5desk mcp
/// render-worker` runs over [`Auto`], idle after `idle=<ms>` (a minute by default); `leave-on-request`: its first
/// request but a trim finds the idle exit decided (`worker::LEAVE`); `linger=<s>`: a grandchild holds its protocol's
/// pipe open for that long (its end not seen meanwhile, as a teardown hanging in the driver hides it); `ok-at-eof`,
/// `bye-at-request`: [`by_hand`] instead.
#[test]
fn worker() {
    let Ok(m) = std::env::var("X5_MCP_WORKER") else {
        return;
    };
    let on = |f: &str| m.split(',').any(|w| w == f);
    let idle = Duration::from_millis(num(&m, "idle").unwrap_or(60_000));
    let out = crate::out::guard().unwrap();
    if let Some(s) = num(&m, "linger") {
        // never waited for: this worker `_exit`s first, which leaves it to init
        #[allow(clippy::zombie_processes)]
        let _ = spawn(
            stdio_only(Command::new("/bin/sleep").arg(s.to_string()))
                .stdin(Stdio::null())
                .stdout(out.try_clone().unwrap()),
        )
        .unwrap();
    }
    if on("ok-at-eof") || on("bye-at-request") {
        by_hand(out, on("bye-at-request"))
    }
    crate::worker::LEAVE.store(on("leave-on-request"), Relaxed);
    let r: Arc<dyn Render> = Arc::new(Auto::new(&m));
    let code = crate::worker::serve(Some(r), std::io::stdin(), out, idle, None);
    crate::cli::quit(code)
}

/// A worker by hand (`ok-at-eof`), for a race the loop does not make at will: a start answered with the fake's info, a
/// submit said on stderr and answered only at stdin's end, just before it ends; anything else answered `ok`. With
/// `bye` (`bye-at-request`) its first request goes unanswered: a log line, then the idle exit's `bye`, and it ends.
fn by_hand(mut out: std::fs::File, bye: bool) -> ! {
    let mut input = std::io::stdin().lock();
    let mut l = String::new();
    while input.read_line(&mut l).is_ok_and(|n| n > 0) {
        if bye {
            let _ = writeln!(out, "{}", json!({ "v": V, "log": "by hand: leaving" }));
            let _ = writeln!(out, "{}", json!({ "v": V, "bye": "idle" }));
            crate::cli::quit(0)
        }
        let v: Value = serde_json::from_str(&l).unwrap_or_default();
        l.clear();
        let ok = match v["call"].as_str() {
            Some("start") => serde_json::to_value(info()).unwrap(),
            Some("submit") => {
                eprintln!("by hand: submit read");
                let _ = std::io::copy(&mut input, &mut std::io::sink());
                Value::Null
            }
            _ => Value::Null,
        };
        let _ = writeln!(out, "{}", json!({ "v": V, "id": v["id"], "ok": ok }));
        if v["call"] == "submit" {
            crate::cli::quit(0)
        }
    }
    crate::cli::quit(0)
}

/// A Remote whose child is [`worker`] in mode `m`, and how many children it started.
fn remote(m: &str) -> (Arc<Remote>, Arc<AtomicUsize>) {
    let m = m.to_string();
    remote_by(move |_| m.clone())
}

/// A Remote whose `n`th child (from 0) is [`worker`] in mode `m(n)`, and how many children it started.
fn remote_by(
    m: impl Fn(usize) -> String + Send + Sync + 'static,
) -> (Arc<Remote>, Arc<AtomicUsize>) {
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let r = Remote::new(cat(), move || {
        let m = m(n2.fetch_add(1, SeqCst));
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args([
            "remote::tests::worker",
            "--exact",
            "--nocapture",
            "--test-threads=1",
            "-q",
        ])
        .env("X5_MCP_WORKER", &m);
        c
    });
    (Arc::new(r), n)
}

/// A Remote whose child is shell script `s`, and how many it started.
fn sh(s: &str) -> (Arc<Remote>, Arc<AtomicUsize>) {
    let (s, n) = (s.to_string(), Arc::new(AtomicUsize::new(0)));
    let n2 = n.clone();
    let r = Remote::new(cat(), move || {
        n2.fetch_add(1, SeqCst);
        let mut c = Command::new("/bin/sh");
        c.args(["-c", &s]);
        c
    });
    (Arc::new(r), n)
}

/// The worker gets its stdio only: a descriptor of the window's left inheritable when it starts (as macOS leaves std's
/// sockets and pipes a moment before it marks them close-on-exec) is not its: a socket pair's peer sees its end once
/// this side closes its own, and a listener closed here refuses connections, whatever the child runs meanwhile.
#[test]
fn stdio_alone() {
    use std::{
        io::Read,
        os::{
            fd::AsRawFd,
            unix::net::{UnixListener, UnixStream},
        },
    };
    let d = Dir::new("rfd");
    let (a, b) = UnixStream::pair().unwrap();
    let l = UnixListener::bind(d.0.join("l")).unwrap();
    for fd in [a.as_raw_fd(), l.as_raw_fd()] {
        // SAFETY: F_SETFD on descriptors of this test's own: inheritable, as std's are just after socket(2) on macOS
        assert_eq!(unsafe { libc::fcntl(fd, libc::F_SETFD, 0) }, 0);
    }
    // and an inheritable copy of the pair's end far above the others (under the limit): the cleanup reaches it too
    let b0 = bound();
    let at = (b0 - ROOM - 1 + 700).clamp(3, b0 - 1);
    // SAFETY: F_DUPFD copies our descriptor to the lowest free number from `at`, inheritable; closed below
    let high = unsafe { libc::fcntl(a.as_raw_fd(), libc::F_DUPFD, at) };
    assert!(high >= at, "{high}");
    let (r, n) = sh("exec sleep 30");
    let Ok(Some(k)) = r.kid(true) else {
        panic!("no child")
    };
    assert_eq!((n.load(SeqCst), k.gone()), (1, false));
    // before its peer closes (macOS refuses socket options on a socket whose peer is gone: EINVAL)
    b.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    {
        // with no other test's child being started (it would hold copies until its exec: `FORKS`)
        let _f = no_forks();
        drop((a, l));
        // SAFETY: the copy made above, ours alone
        assert_eq!(unsafe { libc::close(high) }, 0);
    }
    let mut x = [0u8; 1];
    let got = (&b).read(&mut x).map_err(|e| e.kind());
    assert_eq!(got, Ok(0), "the pair's other end is closed everywhere");
    let c = UnixStream::connect(d.0.join("l")).map_err(|e| e.kind());
    assert_eq!(
        c.err(),
        Some(std::io::ErrorKind::ConnectionRefused),
        "nothing listens"
    );
    assert!(
        matches!(k.proc.lock().unwrap().try_wait(), Ok(None)),
        "it still runs"
    );
    drop((k, r));
}

/// What the process inherited stays its children's ([`inherit`], here [`keeping`]'s list): a descriptor kept while it
/// is the same file reaches the child, one not kept does not, nor a kept number that names another file now.
#[test]
fn inherited_stay() {
    use std::{
        fs::File,
        io::Read,
        os::fd::{AsRawFd, FromRawFd},
    };
    // inheritable, as an inherited descriptor is (pipe(2): no close-on-exec)
    let pipe = || {
        let mut p = [0; 2];
        // SAFETY: pipe(2) writes two descriptors into ours, each owned by a File below
        assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
        // SAFETY: the descriptors just made, ours alone
        unsafe { (File::from_raw_fd(p[0]), File::from_raw_fd(p[1])) }
    };
    let ((mut ra, wa), (mut rb, wb), (mut rc, wc)) = (pipe(), pipe(), pipe());
    let (a, b, c) = (wa.as_raw_fd(), wb.as_raw_fd(), wc.as_raw_fd());
    let id = |n| child::ident(n).unwrap();
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(format!("echo a >&{a}; echo b >&{b}; echo c >&{c}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let st = spawn(keeping(&mut cmd, vec![(a, id(a)), (c, id(a))])).and_then(|mut k| k.wait());
    assert!(st.is_ok(), "{st:?}");
    drop((wa, wb, wc));
    let got = |r: &mut File| {
        let mut s = String::new();
        r.read_to_string(&mut s).unwrap();
        s
    };
    assert_eq!(
        (got(&mut ra), got(&mut rb), got(&mut rc)),
        ("a\n".to_string(), String::new(), String::new())
    );
}

/// What a shell started through [`keeping_by`] with `range` finds of this process's inheritable descriptors (pipe
/// write ends): `k` kept, `u` not, `h` a copy of `u` far up under the bound the cleanup took, and `p` one made past
/// that bound after it was taken (as another thread may while a child starts: [`ROOM`]; none where the limit leaves no
/// room). The shell writes the names of the unkept ones it finds open to its stdout, `e` to its stderr and `k` to `k`:
/// what each got, and whether there was a `p`.
fn reach(range: Range) -> ((String, String, String), bool) {
    use std::{
        fs::File,
        io::Read,
        os::fd::{AsRawFd, FromRawFd},
    };
    let pipe = || {
        let mut p = [0; 2];
        // SAFETY: pipe(2) writes two descriptors into ours, each owned by a File below; inheritable, as inherited are
        assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
        // SAFETY: the descriptors just made, ours alone
        unsafe { (File::from_raw_fd(p[0]), File::from_raw_fd(p[1])) }
    };
    // a copy of `u` from `at` up, inheritable (F_DUPFD), owned; None past the limit
    let copy = |u: i32, at: i32| {
        // SAFETY: F_DUPFD copies our descriptor to the lowest free number from `at`; the copy is the File's alone
        let n = unsafe { libc::fcntl(u, libc::F_DUPFD, at) };
        (n >= at).then(|| unsafe { File::from_raw_fd(n) })
    };
    // nothing marks them close-on-exec meanwhile (cli's start again)
    let _l = crate::cli::tests::FDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ((mut rk, wk), (_ru, wu)) = (pipe(), pipe());
    let (k, u) = (wk.as_raw_fd(), wu.as_raw_fd());
    // SAFETY: a zeroed rlimit is a valid value; getrlimit(2) writes only into ours
    let mut r: libc::rlimit = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) }, 0);
    if r.rlim_cur < 1 << 16 && r.rlim_cur < r.rlim_max {
        // room for `p` above other tests' high copies (`stdio_alone`'s): a soft limit of 1024 or 4096 leaves little;
        // other tests' bound is the highest open number's while that is under this limit
        r.rlim_cur = r.rlim_max.min(1 << 16);
        // SAFETY: setrlimit(2) with a soft limit under the hard one, for this process; where it fails (macOS past
        // kern.maxfilesperproc) `p` may find no room, which only Linux's tests need
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &r) };
    }
    let b0 = bound();
    let h = copy(u, (b0 - ROOM - 1 + 700).clamp(3, b0 - 1)).unwrap();
    let mut sh = Command::new("/bin/sh");
    keeping_by(&mut sh, vec![(k, child::ident(k).unwrap())], range);
    // past the bound just taken even if other tests closed their highest since: the bound then was at most `ROOM`
    // above theirs, which is under ours now plus `ROOM`
    let p = copy(u, bound() + ROOM);
    let (h, pn) = (h.as_raw_fd(), p.as_ref().map_or(-1, |f| f.as_raw_fd()));
    // each probe in a subshell of its own: a redirection the shell itself undoes later first saves the descriptor it
    // replaces at the lowest free number from 10, which may be a probed one that is closed
    let probe = |n: i32, s: &str| format!("(exec 2>/dev/null; exec >&{n}) && echo {s}; ");
    let mut s = format!(
        "echo k >&{k}; echo e >&2; {}{}",
        probe(u, "u"),
        probe(h, "h")
    );
    if p.is_some() {
        s += &probe(pn, "p");
    }
    // whatever the last probe found
    s += "exit 0";
    sh.args(["-c", &s]).stdin(Stdio::null());
    let o = spawn(sh.stdout(Stdio::piped()).stderr(Stdio::piped()))
        .and_then(|k| k.wait_with_output())
        .unwrap();
    assert!(o.status.success(), "{o:?}");
    drop((wk, wu, p));
    // what the shell wrote is there now; a copy of `k` another test's child took would keep the pipe from its end
    // SAFETY: F_SETFL on our own descriptor
    assert_eq!(
        unsafe { libc::fcntl(rk.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) },
        0
    );
    let mut x = [0u8; 16];
    let n = rk.read(&mut x).unwrap_or(0);
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    ((text(&o.stdout), text(&o.stderr), text(&x[..n])), pn >= 0)
}

/// On Linux 5.11 and later the cleanup is close_range(2)'s: what it marks has no top, so even a descriptor made past
/// the `fcntl` loop's bound after it was taken reaches no child.
#[cfg(target_os = "linux")]
#[test]
fn cloexec_range() {
    let (got, p) = reach(close_range);
    assert!(p, "no room past the bound");
    assert_eq!(got, (String::new(), "e\n".into(), "k\n".into()));
}

/// Where close_range(2) fails (ENOSYS before Linux 5.11; none outside Linux) the `fcntl` loop does the same up to the
/// bound: only stdio and the kept descriptor reach the child, but for one made past that bound after it was taken
/// (which tells this path from close_range(2)'s).
#[test]
fn cloexec_fallback() {
    fn old(_: libc::c_uint) -> libc::c_long {
        // SAFETY: errno is this thread's
        #[cfg(target_os = "linux")]
        unsafe {
            *libc::__errno_location() = libc::ENOSYS
        };
        -1
    }
    let (got, p) = reach(old);
    assert!(p || !cfg!(target_os = "linux"), "no room past the bound");
    let out = if p { "p\n" } else { "" };
    assert_eq!(got, (out.into(), "e\n".into(), "k\n".into()));
}

/// [`stdio_only`] keeps what [`inherit`] noted at the start: this test binary run again (`X5_MCP_INHERIT` naming the
/// descriptor) with a pipe's write end inheritable there, as a process inherits one (an AppImage's keepalive), notes
/// it and starts a shell through `stdio_only` that writes to it. Run again: [`inherit`] counts once per process.
#[test]
fn inherited_noted() {
    use std::{
        fs::File,
        io::Read,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::process::CommandExt,
        },
    };
    if let Ok(n) = std::env::var("X5_MCP_INHERIT") {
        inherit();
        let mut sh = Command::new("/bin/sh");
        sh.arg("-c").arg(format!("echo x >&{n}"));
        let st = spawn(stdio_only(&mut sh)).unwrap().wait().unwrap();
        assert!(st.success(), "{st:?}");
        return;
    }
    let mut p = [0; 2];
    // SAFETY: pipe(2) writes two descriptors into ours, each owned by a File below and marked close-on-exec at once
    // (only the copy made in the child is inherited)
    assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
    let (mut r, w) = unsafe { (File::from_raw_fd(p[0]), File::from_raw_fd(p[1])) };
    for f in [&r, &w] {
        // SAFETY: F_SETFD on our own descriptor
        assert_eq!(
            unsafe { libc::fcntl(f.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) },
            0
        );
    }
    let (wfd, at) = (w.as_raw_fd(), 47);
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args([
        "remote::tests::inherited_noted",
        "--exact",
        "--test-threads=1",
        "-q",
    ])
    .env("X5_MCP_INHERIT", at.to_string());
    // SAFETY: dup2(2) alone between the fork and the exec: the write end at `at`, without close-on-exec
    unsafe {
        c.pre_exec(move || match libc::dup2(wfd, at) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    // none of this process's other descriptors: the child's own startup finds `at` alone
    keeping(&mut c, vec![(at, child::ident(wfd).unwrap())])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let o = spawn(&mut c).unwrap().wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
    drop(w);
    let mut s = String::new();
    r.read_to_string(&mut s).unwrap();
    assert_eq!(s, "x\n");
}

/// A child that does not start says so (the cleanup marks descriptors, closing none, so std's pipe for the exec's
/// error still reports it): `spawn` fails, and a Remote's worker "did not start".
#[test]
fn exec_fails() {
    let e = spawn(stdio_only(&mut Command::new("/nonexistent/x5desk")));
    assert_eq!(
        e.map(|_| ()).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    let r = Remote::new(cat(), || Command::new("/nonexistent/x5desk"));
    match r.kid(true) {
        Err(Fail::Said(w)) => assert!(
            w.starts_with("x5desk's GPU worker for agents did not start: "),
            "{w}"
        ),
        Err(Fail::Ended { why, .. }) => panic!("ended: {why}"),
        Ok(k) => panic!("started: {:?}", k.map(|k| k.pid)),
    }
}

/// A `--sim` host on backend `r` (tiers read, local, camera), the dir's recording readable, its files in the dir's
/// state dir; a client on it.
async fn headless(d: &Dir, r: &Arc<Remote>) -> (Arc<Host>, Cli) {
    let h = Host::new(Opts {
        sim: Some(sim::Opts {
            dir: Some(d.state()),
            ..Default::default()
        }),
        tiers: Some(Source::Fixed(Tiers::parse("read,local,camera").unwrap())),
        allow: vec![d.0.clone()],
        backend: Backend {
            render: Some(r.clone()),
        },
        ..Default::default()
    })
    .await
    .unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    (h, c)
}

/// The window's host's options with backend `r`, the dir's recording readable.
fn wremote(d: &Dir, r: &Arc<Remote>) -> Opts {
    Opts {
        allow: vec![d.0.clone()],
        backend: Backend {
            render: Some(r.clone()),
        },
        ..wopts(d)
    }
}

/// A call's JSON (a done still's from its first text block), or its error's text.
async fn call(c: &Cli, n: &str, a: Value) -> Result<Value, String> {
    let p =
        CallToolRequestParams::new(n.to_string()).with_arguments(a.as_object().unwrap().clone());
    let r = c.call_tool(p).await.unwrap();
    let t = (r.content.first().and_then(|c| c.as_text())).map(|t| t.text.clone());
    match r.is_error {
        Some(true) => Err(t.unwrap_or_default()),
        _ => Ok((r.structured_content)
            .unwrap_or_else(|| serde_json::from_str(&t.unwrap_or_default()).unwrap_or_default())),
    }
}

/// The dir's recording as a tool's `path`.
fn rec(d: &Dir) -> String {
    d.0.join(REC).display().to_string()
}

/// Job `j`'s status once `f` holds (looked at every 20 ms, up to `secs`; the last one either way).
async fn status(c: &Cli, j: &Value, secs: f64, f: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    loop {
        let v = call(c, "job_status", json!({ "job": j })).await.unwrap();
        if f(&v) || Instant::now() >= end {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(20)).await
    }
}

/// `r`'s running child, stopped by the test (SIGSTOP): continued and killed when the test ends, passed or not, so none
/// is left behind (a stopped child never reads its stdin's end); signalled only while it is not reaped (its process's
/// lock held meanwhile), so never a pid that is another's by then.
struct Stopped(Arc<Kid>);

impl Stopped {
    fn new(r: &Remote) -> Stopped {
        let k = r.me.slot.lock().unwrap().kid.clone().expect("a child");
        let mut p = k.proc.lock().unwrap();
        assert!(matches!(p.try_wait(), Ok(None)), "it runs");
        // SAFETY: kill(2) on the test's own child, not reaped while its lock is held
        assert_eq!(unsafe { libc::kill(k.pid as i32, libc::SIGSTOP) }, 0);
        drop(p);
        Stopped(k)
    }

    /// The child is gone (reaped).
    fn gone(self) {
        assert!(gone(self.0.pid), "the child is gone");
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        let mut p = self.0.proc.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(None) = p.try_wait() {
            // SAFETY: kill(2) on the test's own child, not reaped while its lock is held
            unsafe { libc::kill(self.0.pid as i32, libc::SIGCONT) };
            let _ = p.kill();
        }
    }
}

/// Whether process `pid` is gone (reaped: a zombie still answers).
fn gone(pid: u32) -> bool {
    // SAFETY: kill(2) with signal 0 only checks that the process exists
    let r = unsafe { libc::kill(pid as i32, 0) };
    r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// A `.part` or a file of job DTO `v`'s there.
fn left(v: &Value) -> Vec<PathBuf> {
    let p = PathBuf::from(v["path"].as_str().unwrap());
    [media::part::of(&p), p]
        .into_iter()
        .filter(|f| f.symlink_metadata().is_ok())
        .collect()
}

/// A still and an export end to end through a host on Remote, by tool calls: the tools listed and the catalog shown
/// with no child started; the still done with its preview; the export's progress mirrored in job_status (its frames
/// counting up) and its file published by the child into the `.part` the host reserved; a cancel; the GPU's state as
/// the child reports it; a probe and the host's idle trim (`TRIM` with no render left) reach the child, its start's
/// log lines and its stderr the host's log.
#[tokio::test(flavor = "multi_thread")]
async fn tools() {
    let d = Dir::new("rtools");
    let (r, n) = remote("frames=40,ms=50");
    let (h, c) = headless(&d, &r).await;
    let v = call(&c, "catalog", json!({})).await.unwrap();
    assert_eq!(v["gpu"]["state"], "off", "{v}");
    assert!((v["presets"].as_array().unwrap().iter()).any(|p| p["id"] == "p360"));
    assert_eq!(
        (n.load(SeqCst), r.pid()),
        (0, None),
        "no child for the list"
    );
    let s = call(&c, "render_still", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    assert_eq!(s["state"], "done", "{s}");
    assert_eq!(s["preview"]["width"], 64, "{s}");
    assert!(PathBuf::from(s["path"].as_str().unwrap()).is_file());
    let pid = r.pid().expect("a child");
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(40)),
        "{v}"
    );
    assert!(v["bytes"].as_u64().unwrap() >= 40 * 512, "{v}");
    let p = PathBuf::from(v["path"].as_str().unwrap());
    assert!(p.is_file() && !media::part::of(&p).exists());
    // the frames counted up while it ran
    let y = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let a = status(&c, &y["job"], 10.0, |v| {
        v["frames_done"].as_u64().unwrap() >= 3
    })
    .await;
    let b = status(&c, &y["job"], 10.0, |v| {
        v["frames_done"].as_u64().unwrap() > a["frames_done"].as_u64().unwrap()
    })
    .await;
    assert_eq!(
        (&a["phase"], &b["phase"], &b["state"]),
        (&json!("frames"), &json!("frames"), &json!("running"))
    );
    let v = call(&c, "job_cancel", json!({ "job": y["job"] }))
        .await
        .unwrap();
    assert_eq!(v["state"], "cancelled", "{v}");
    assert!(left(&v).is_empty(), "{:?}", left(&v));
    // the GPU's state as the child reports it
    let v = call(&c, "catalog", json!({})).await.unwrap();
    assert_eq!(
        (&v["gpu"]["state"], &v["gpu"]["adapter"]),
        (&json!("ready"), &json!("Fake GPU")),
        "{v}"
    );
    let r2 = r.clone();
    let p = tokio::task::spawn_blocking(move || r2.probe())
        .await
        .unwrap();
    assert_eq!(p, Ok(()));
    // the host's trim, `TRIM` (1 s) after the cancel left no render
    assert!(
        until(5.0, || {
            let l = d.log();
            [
                "gpu: fake: up",
                "gpu: fake: probed",
                "no render for 1 s: the GPU's idle decoders and RAFT models freed",
                "gpu: fake: trimmed",
                "gpu: render-worker: fake: on stderr",
            ]
            .iter()
            .all(|x| l.contains(x))
        })
        .await,
        "{}",
        d.log()
    );
    assert_eq!(
        (r.pid(), n.load(SeqCst)),
        (Some(pid), 1),
        "one child throughout"
    );
    drop(c);
    h.shutdown().await;
    assert!(
        until(3.0, || gone(pid)).await,
        "the host's end ends the child"
    );
}

/// The worker killed mid-export (SIGKILL): the render fails with the worker's end, its `.part` settled; the host and
/// its other tools go on; no lost device (a probe finds nothing to probe and starts no worker) and no lane wedged by
/// it; the next GPU call starts a new worker, which renders.
#[tokio::test(flavor = "multi_thread")]
async fn killed() {
    let d = Dir::new("rkill");
    let (r, n) = remote("frames=100,ms=50");
    let (h, c) = headless(&d, &r).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let v = status(&c, &x["job"], 10.0, |v| {
        v["frames_done"].as_u64().unwrap() >= 2
    })
    .await;
    assert_eq!(v["state"], "running", "{v}");
    let pid = r.pid().unwrap();
    // SAFETY: kill(2) on the test's own child
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
    let v = status(&c, &x["job"], 5.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["error"]),
        (&json!("failed"), &json!(ended("signal 9, SIGKILL"))),
        "{v}"
    );
    assert!(left(&v).is_empty(), "{:?}", left(&v));
    assert!(until(2.0, || gone(pid)).await);
    let s = call(&c, "status", json!({})).await.unwrap();
    assert_eq!(s["host"]["kind"], "headless", "{s}");
    assert!(matches!(r.gpu(), GpuSt::Off), "{:?}", r.gpu());
    let r2 = r.clone();
    let p = tokio::task::spawn_blocking(move || r2.probe())
        .await
        .unwrap();
    assert_eq!((p, n.load(SeqCst)), (Ok(()), 1));
    let s = call(&c, "render_still", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    assert_eq!(s["state"], "done", "{s}");
    assert_eq!(n.load(SeqCst), 2);
    assert!(r.pid().is_some_and(|p| p != pid));
    assert!(
        matches!(r.gpu(), GpuSt::Ready(i) if i.wedged.is_empty()),
        "{:?}",
        r.gpu()
    );
    let l = d.log();
    assert!(
        l.contains(&format!(
            "{}: a render of it failed",
            ended("signal 9, SIGKILL")
        )),
        "{l}"
    );
    drop(c);
    h.shutdown().await;
}

/// A worker that ends at once is started again on M3's schedule, never in a loop: not before `RETRY[0]` (the GPU reads
/// failed meanwhile, its tools refused saying when), then not before `RETRY[1]`.
#[tokio::test(flavor = "multi_thread")]
async fn dies_at_once() {
    let d = Dir::new("rdies");
    let (r, n) = sh("exit 3");
    let (h, c) = headless(&d, &r).await;
    let check = || {
        let r = r.clone();
        let f = d.0.join(REC);
        tokio::task::spawn_blocking(move || {
            r.check(&Req {
                kind: Kind::Still,
                files: vec![f],
                want: Want::default(),
            })
            .map(|_| ())
        })
    };
    let e = ended("exit code 3");
    assert_eq!(check().await.unwrap(), Err(e.clone()));
    assert_eq!(n.load(SeqCst), 1);
    // said in the host's log though no GPU start ever came
    assert!(
        until(2.0, || {
            let l = d.log();
            l.contains("gpu: x5desk's GPU worker for agents started (pid ")
                && l.contains(&format!("gpu: {e}; the window's GPU is untouched"))
        })
        .await,
        "{}",
        d.log()
    );
    let w = check().await.unwrap().unwrap_err();
    assert!(w.starts_with(&format!("{e}; started again in ")), "{w}");
    assert_eq!(n.load(SeqCst), 1, "not started again");
    assert!(
        matches!(r.gpu(), GpuSt::Failed { retry_in: Some(t), .. } if t <= RETRY[0]),
        "{:?}",
        r.gpu()
    );
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap_err();
    assert!(x.contains(&format!("{e}; started again in")), "{x}");
    let v = call(&c, "catalog", json!({})).await.unwrap();
    assert_eq!(v["gpu"]["state"], "failed", "{v}");
    for _ in 0..5 {
        let _ = check().await;
    }
    assert_eq!(n.load(SeqCst), 1, "no loop");
    tokio::time::sleep(RETRY[0]).await;
    let t = Instant::now();
    assert_eq!(check().await.unwrap(), Err(e.clone()));
    assert_eq!(n.load(SeqCst), 2);
    let w = check().await.unwrap().unwrap_err();
    assert!(
        w.starts_with(&format!("{e}, 2 times in a row; started again in ")),
        "{w}"
    );
    // RETRY[1] from the second failure, which came after `t`: what is left of it, with what went since `t`, is at
    // least RETRY[1] (RETRY[0]'s schedule fell short of it however late the read came)
    let g = r.gpu();
    let since = t.elapsed();
    assert!(
        matches!(g, GpuSt::Failed { retry_in: Some(x), .. } if x <= RETRY[1] && x + since >= RETRY[1]),
        "{g:?} {since:?}"
    );
    assert_eq!(n.load(SeqCst), 2);
    drop(c);
    h.shutdown().await;
}

/// The worker's idle exit: no run and no request for its idle period ends it, saying so once; a run longer than that
/// period keeps it (the same worker throughout, and still there a while after the run ended: the period counts from
/// then); nothing fails (the export stays done, no failure logged, the GPU reads off, not failed) and the next GPU call
/// starts a new one.
#[tokio::test(flavor = "multi_thread")]
async fn idle() {
    let d = Dir::new("ridle");
    // the run 1.5 s, the period 1 s; the host reads a run's end up to `POLL` (200 ms) after the worker
    let (r, n) = remote("idle=1000,frames=30,ms=50");
    let (h, c) = headless(&d, &r).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let pid = r.pid().unwrap();
    let t0 = Instant::now();
    let v = loop {
        let v = call(&c, "job_status", json!({ "job": x["job"] }))
            .await
            .unwrap();
        assert_eq!(r.pid(), Some(pid), "the same worker throughout: {v}");
        if v["finished"] == true || t0.elapsed() > Duration::from_secs(10) {
            break v;
        }
        tokio::time::sleep(Duration::from_millis(20)).await
    };
    let done = Instant::now();
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(30)),
        "{v}"
    );
    assert!(
        t0.elapsed() > Duration::from_millis(1000),
        "longer than the period"
    );
    tokio::time::sleep_until((done + Duration::from_millis(500)).into()).await;
    assert!(
        r.pid() == Some(pid) && !gone(pid),
        "still there 500 ms after its run"
    );
    assert!(
        until(5.0, || r.pid().is_none() && gone(pid)).await,
        "it ended idle"
    );
    // the host reads the run's end up to `POLL` after the worker, and a loaded test run adds to that
    assert!(
        done.elapsed() >= Duration::from_millis(400),
        "{:?}",
        done.elapsed()
    );
    assert!(matches!(r.gpu(), GpuSt::Off), "{:?}", r.gpu());
    assert!(until(2.0, || d.log().contains("ended, idle")).await);
    let l = d.log();
    assert_eq!(l.matches("ended, idle").count(), 1, "{l}");
    assert!(!l.contains("ended (exit code 0)"), "{l}");
    assert!(!l.contains("no work for"), "one line for it: {l}");
    let v = call(&c, "job_status", json!({ "job": x["job"] }))
        .await
        .unwrap();
    assert_eq!(v["state"], "done", "{v}");
    let s = call(&c, "render_still", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    assert_eq!(s["state"], "done", "{s}");
    assert_eq!(n.load(SeqCst), 2);
    drop(c);
    h.shutdown().await;
}

/// Exports of a host attached to x5desk's window wait while the window encodes: job_status says so (`window_encoding`
/// and what it encodes), the watchdog leaves it past its quiet and grace periods, a still renders meanwhile, the quit
/// question lists it (held back), `job_cancel` ends a waiting export at once; once the window is done it goes to its
/// lane (not held back any more) and ends done.
#[tokio::test(flavor = "multi_thread")]
async fn encoder() {
    let d = Dir::new("renc");
    let w = Win::new(&d, false).await;
    let flag = Arc::new(Mutex::new(Some("a live output (RTMP)".to_string())));
    let f2 = flag.clone();
    let a = Attach {
        encoding: Arc::new(move || f2.lock().unwrap().clone()),
        ..w.attach()
    };
    let (r, _) = remote("frames=20,ms=50");
    let h = Host::attach(wremote(&d, &r), a).await.unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let held = |v: &Value| v["phase"] == "window_encoding";
    let v = status(&c, &x["job"], 10.0, held).await;
    let said = "x5desk's window is encoding: a live output (RTMP)";
    assert_eq!(
        (&v["state"], &v["waiting_for"]),
        (&json!("queued"), &json!(said)),
        "{v}"
    );
    let s = call(&c, "render_still", json!({ "path": rec(&d), "wait_s": 10 }))
        .await
        .unwrap();
    assert_eq!(s["state"], "done", "a still renders meanwhile: {s}");
    // past the watchdog's quiet and grace periods (its test period for it, 1 s, and 1 s)
    h.sh.watch_quick(&x["job"], true);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let v = call(&c, "job_status", json!({ "job": x["job"] }))
        .await
        .unwrap();
    assert!(
        held(&v) && v["state"] == "queued" && v["error"].is_null(),
        "{v}"
    );
    let u = h.unfinished();
    assert!(u.renders.iter().any(|r| r.0 == x["job"]), "{u:?}");
    assert_eq!(u.held, [bare(&x["job"])], "held back: {u:?}");
    let y = call(&c, "export", json!({ "path": rec(&d), "name": "y" }))
        .await
        .unwrap();
    status(&c, &y["job"], 10.0, held).await;
    let t = Instant::now();
    let v = call(&c, "job_cancel", json!({ "job": y["job"] }))
        .await
        .unwrap();
    assert_eq!(v["state"], "cancelled", "{v}");
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    assert!(left(&v).is_empty(), "{:?}", left(&v));
    // its run at the app's quiet period: a loaded machine holds a healthy one's steps up past a second
    h.sh.watch_quick(&x["job"], false);
    *flag.lock().unwrap() = None;
    status(&c, &x["job"], 10.0, |v| !held(v)).await;
    let u = h.unfinished();
    assert!(u.held.is_empty(), "let go: {u:?}");
    let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(20)),
        "{v}"
    );
    assert!(v.get("waiting_for").is_none(), "{v}");
    let l = d.log();
    assert!(
        l.contains(&format!("export {} waits: {said}", bare(&x["job"]))),
        "{l}"
    );
    assert!(l.contains("x5desk's window no longer encodes"), "{l}");
    drop(c);
    h.shutdown().await;
}

fn bare(v: &Value) -> String {
    v.as_str().unwrap().to_string()
}

/// The hand-back with a run in the child: the window's end (`Hosting::end_blocking`) within `window::END`, the child
/// gone, the render settled cancelled ("x5desk's window closed") with no file left; again with the child stopped
/// (SIGSTOP), which the end kills after `host::WORKER`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hand_back() {
    for stop in [false, true] {
        let d = Dir::new(if stop { "rback2" } else { "rback" });
        let w = Win::new(&d, false).await;
        let (r, _) = remote("frames=1000,ms=50");
        let hs = Hosting::start(wremote(&d, &r), w.attach(), d.sock()).unwrap();
        assert!(
            until(30.0, || matches!(hs.state(), HostSt::Hosting { .. })).await,
            "{:?}",
            hs.state()
        );
        let h = hs.host().unwrap();
        let c = client(&h).await;
        let x = call(&c, "export", json!({ "path": rec(&d) }))
            .await
            .unwrap();
        status(&c, &x["job"], 10.0, |v| {
            v["frames_done"].as_u64().unwrap() >= 1
        })
        .await;
        let pid = r.pid().unwrap();
        let g = stop.then(|| Stopped::new(&r));
        drop((c, h));
        let (done, took) = end(hs, END).await;
        println!("hand-back with a run in the child (stopped: {stop}): {took:?}");
        assert!(done && took < END, "{took:?}");
        // a child that reads its stdin's end goes by itself, else killed after the bound
        match stop {
            true => assert!(took >= crate::host::WORKER, "{took:?}"),
            false => assert!(took < crate::host::WORKER, "{took:?}"),
        }
        assert!(gone(pid), "the child is gone with the end");
        if let Some(g) = g {
            g.gone()
        }
        let (k, _) = Renders::load(d.state().join("mcp-renders")).unwrap();
        let e =
            k.v.iter()
                .find(|j| j.h == x["job"])
                .unwrap()
                .end
                .clone()
                .unwrap();
        assert_eq!(
            (e.state.as_str(), e.err.as_str()),
            ("cancelled", CLOSED),
            "{e:?}"
        );
        let names: Vec<String> = (std::fs::read_dir(d.state().join("agent")).unwrap())
            .map(|e| e.unwrap().file_name().to_string_lossy().into())
            .filter(|n: &String| n.ends_with(".mp4") || n.ends_with(".part"))
            .collect();
        assert!(names.is_empty(), "{names:?}");
    }
}

/// A worker that crashes in its GPU's start did not work, though it answered a check: the start fails with its end,
/// the job too, and the next is not before `RETRY[0]` (a GPU fault at the start is not tried again at every call).
#[tokio::test(flavor = "multi_thread")]
async fn start_dies() {
    let d = Dir::new("rstart");
    let (r, n) = remote("start-dies");
    let (h, c) = headless(&d, &r).await;
    let e = ended("exit code 5");
    let w = call(&c, "render_still", json!({ "path": rec(&d) }))
        .await
        .unwrap_err();
    assert!(w.contains(&e) && w.contains("tried again in"), "{w}");
    assert!(
        matches!(r.gpu(), GpuSt::Failed { retry_in: Some(t), .. } if t <= RETRY[0]),
        "{:?}",
        r.gpu()
    );
    let w = call(&c, "render_still", json!({ "path": rec(&d) }))
        .await
        .unwrap_err();
    assert!(w.contains(&format!("{e}; started again in ")), "{w}");
    assert_eq!(n.load(SeqCst), 1, "not started again at once");
    drop(c);
    h.shutdown().await;
}

/// The window's encoder outlasts the worker's idle period: the waiting export sends the worker nothing, so it ends
/// idle while the export waits, which goes on waiting (no error); what the window encodes followed in its record; once
/// the window is done the export goes to a new worker (the GPU started again) and ends done.
#[tokio::test(flavor = "multi_thread")]
async fn encoder_idle() {
    let d = Dir::new("renci");
    let w = Win::new(&d, false).await;
    let flag = Arc::new(Mutex::new(Some("a live output (RTMP)".to_string())));
    let f2 = flag.clone();
    let a = Attach {
        encoding: Arc::new(move || f2.lock().unwrap().clone()),
        ..w.attach()
    };
    let (r, n) = remote("idle=700,frames=20,ms=50");
    let h = Host::attach(wremote(&d, &r), a).await.unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let held = |v: &Value| v["phase"] == "window_encoding";
    let v = status(&c, &x["job"], 10.0, held).await;
    assert!(held(&v), "{v}");
    let pid = r.pid().expect("its worker");
    assert!(
        until(5.0, || r.pid().is_none() && gone(pid)).await,
        "the worker ended idle while the export waits"
    );
    assert!(until(2.0, || d.log().contains("ended, idle")).await);
    let v = call(&c, "job_status", json!({ "job": x["job"] }))
        .await
        .unwrap();
    assert!(
        held(&v) && v["state"] == "queued" && v["error"].is_null(),
        "{v}"
    );
    *flag.lock().unwrap() = Some("the user's export".into());
    let said = json!("x5desk's window is encoding: the user's export");
    let v = status(&c, &x["job"], 5.0, |v| v["waiting_for"] == said).await;
    assert_eq!(v["waiting_for"], said, "{v}");
    *flag.lock().unwrap() = None;
    let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(20)),
        "{v}"
    );
    assert_eq!(n.load(SeqCst), 2, "a new worker for it");
    drop(c);
    h.shutdown().await;
}

/// The hand-back with an export waiting while the window encodes: settled at once by the end's sweep (cancelled,
/// "x5desk's window closed", nothing left), not wound down for `host::RENDERS`; its worker gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hand_back_waiting() {
    let d = Dir::new("rbackw");
    let w = Win::new(&d, false).await;
    let a = Attach {
        encoding: Arc::new(|| Some("a live output (RTMP)".into())),
        ..w.attach()
    };
    let (r, _) = remote("frames=20,ms=50");
    let hs = Hosting::start(wremote(&d, &r), a, d.sock()).unwrap();
    assert!(
        until(30.0, || matches!(hs.state(), HostSt::Hosting { .. })).await,
        "{:?}",
        hs.state()
    );
    let h = hs.host().unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let v = status(&c, &x["job"], 10.0, |v| v["phase"] == "window_encoding").await;
    assert_eq!(v["phase"], "window_encoding", "{v}");
    let pid = r.pid().unwrap();
    drop((c, h));
    let (done, took) = end(hs, END).await;
    assert!(done && took < END, "{took:?}");
    // settled by the sweep, not by the wind-down at `host::RENDERS` (the end's other steps take their own time, which
    // load stretches past that)
    let l = d.log();
    assert!(!l.contains("at the host's end"), "{l}");
    assert!(gone(pid), "the worker is gone with the end");
    let (k, _) = Renders::load(d.state().join("mcp-renders")).unwrap();
    let e = (k.v.iter().find(|j| j.h == x["job"]))
        .unwrap()
        .end
        .clone()
        .unwrap();
    assert_eq!(
        (e.state.as_str(), e.err.as_str()),
        ("cancelled", CLOSED),
        "{e:?}"
    );
    let names: Vec<String> = (std::fs::read_dir(d.state().join("agent")).unwrap())
        .map(|e| e.unwrap().file_name().to_string_lossy().into())
        .filter(|n: &String| n.ends_with(".mp4") || n.ends_with(".part"))
        .collect();
    assert!(names.is_empty(), "{names:?}");
}

/// A start of `r`'s GPU (log lines dropped; `halt` set: halted before it began).
fn start(r: &Remote, halt: bool) -> Result<GpuInfo, String> {
    r.start(&Start {
        cubecl: None,
        child: None,
        log: Arc::new(|_| {}),
        halt: Arc::new(AtomicBool::new(halt)),
    })
}

/// An export of `d`'s recording submitted straight to `r` (its GPU started) into `<d>/<name>.mp4`, reserved here; its
/// run once it runs with `n` frames made, and the child's pid.
fn direct(r: &Remote, d: &Dir, name: &str, n: u64) -> (Arc<dyn Run>, u32) {
    start(r, false).unwrap();
    let req = || Req {
        kind: Kind::Export,
        files: vec![d.0.join(REC)],
        want: Want::default(),
    };
    let p = r.check(&req()).unwrap();
    let dst = d.0.join(format!("{name}.mp4"));
    let part = media::part::create(&dst).unwrap();
    let run = r.submit(req(), &p, &dst, part, Lane::Export).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !matches!(run.state(), RunSt::Running { done, .. } if done >= n) {
        assert!(Instant::now() < end, "{:?}", run.state());
        std::thread::sleep(Duration::from_millis(20))
    }
    (run, r.pid().unwrap())
}

/// `Remote::end` with an export running and no cancel sent: the worker ends by itself at its stdin's end (well within
/// the bound, so not killed), its run cancelled as the worker said.
#[test]
fn eof() {
    let d = Dir::new("reof");
    let (r, _) = remote("frames=1000,ms=50");
    let (run, pid) = direct(&r, &d, "x", 1);
    let t = Instant::now();
    r.end(Duration::from_secs(5));
    let took = t.elapsed();
    println!("the worker's own end at its stdin's end: {took:?}");
    assert!(took < crate::host::WORKER, "{took:?}");
    assert!(gone(pid));
    assert_eq!(run.state(), RunSt::Cancelled);
}

/// A start under way halted (the host's end while the GPU starts): the halt reaches the worker's start, which ends
/// there and is answered as halted, the GPU still off, well before the fake's own 10 s; the same worker then starts
/// its GPU and renders an export to its end.
#[test]
fn halted() {
    let d = Dir::new("rhalt");
    let (r, n) = remote("start-held,frames=3");
    let said = Arc::new(Mutex::new(Vec::<String>::new()));
    let s2 = said.clone();
    let halt = Arc::new(AtomicBool::new(false));
    let s = Start {
        cubecl: None,
        child: None,
        log: Arc::new(move |l| s2.lock().unwrap().push(l)),
        halt: halt.clone(),
    };
    let r2 = r.clone();
    let t = std::thread::spawn(move || r2.start(&s));
    let has = |x: &str| said.lock().unwrap().iter().any(|l| l == x);
    let end = Instant::now() + Duration::from_secs(10);
    while !has("fake: start held") {
        assert!(Instant::now() < end, "{:?}", said.lock().unwrap());
        std::thread::sleep(Duration::from_millis(10))
    }
    let pid = r.pid().unwrap();
    let at = Instant::now();
    halt.store(true, Relaxed);
    let got = t.join().unwrap();
    let took = at.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(got.map(|_| ()), Err("fake: the start halted".into()));
    assert!(has("fake: start halted"), "{:?}", said.lock().unwrap());
    assert!(!matches!(r.gpu(), GpuSt::Ready(_)), "{:?}", r.gpu());
    let (run, again) = direct(&r, &d, "x", 1);
    assert_eq!((again, n.load(SeqCst)), (pid, 1), "the same worker");
    let end = Instant::now() + Duration::from_secs(10);
    while !matches!(run.state(), RunSt::Done { frames: 3, .. }) {
        assert!(Instant::now() < end, "{:?}", run.state());
        std::thread::sleep(Duration::from_millis(20))
    }
}

/// On a host of x5desk's window, a job cancelled while the parked jobs are submitted one after another (its own submit
/// not begun) ends cancelled without the plan's check again that a GPU without RAFT would have made it go through
/// (RAFT left to its default); the job submitted before it checked again and rendered.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_unchecked() {
    let d = Dir::new("rcutck");
    let g = d.0.join("gate");
    std::fs::create_dir_all(&g).unwrap();
    let (r, _) = remote(&format!("no-raft,frames=3,gate={}", g.display()));
    let w = Win::new(&d, false).await;
    let h = Host::attach(wremote(&d, &r), w.attach()).await.unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    // both parked behind the GPU's start, which waits for the gate
    let mut x = vec![];
    for _ in 0..2 {
        x.push(
            call(&c, "export", json!({ "path": rec(&d) }))
                .await
                .unwrap(),
        );
    }
    std::fs::write(g.join("start"), b"").unwrap();
    let sub = "gpu: render-worker: fake: submitting ";
    assert!(until(10.0, || d.log().contains(sub)).await, "{}", d.log());
    // the one whose submit waits in the worker goes on; the other, taken out to be submitted after it, is cancelled
    let l = d.log();
    let first = l.lines().find_map(|l| Some(l.split_once(sub)?.1)).unwrap();
    let first = Path::new(first).file_name().unwrap();
    let name = |v: &Value| {
        PathBuf::from(v["path"].as_str().unwrap())
            .file_name()
            .unwrap()
            .to_owned()
    };
    let (a, b) = match name(&x[0]) == *first {
        true => (&x[0], &x[1]),
        false => (&x[1], &x[0]),
    };
    assert_eq!(name(a), *first, "{x:?}");
    let open = async {
        let v = status(&c, &b["job"], 5.0, |v| v["cancel_requested"] == true).await;
        assert_eq!(v["cancel_requested"], true, "{v}");
        std::fs::write(g.join("submit"), b"").unwrap();
    };
    let (v, ()) = tokio::join!(call(&c, "job_cancel", json!({ "job": b["job"] })), open);
    v.unwrap();
    let v = status(&c, &b["job"], 10.0, |v| v["finished"] == true).await;
    assert!(v["state"] == "cancelled" && v["error"].is_null(), "{v}");
    assert!(left(&v).is_empty(), "{:?}", left(&v));
    let v = status(&c, &a["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(v["state"], "done", "{v}");
    // each export's check at its call, the first's again without RAFT; none for the cancelled one
    let l = d.log();
    let n = |x: &str| {
        l.matches(&format!("gpu: render-worker: fake: check raft={x}\n"))
            .count()
    };
    assert_eq!((n("None"), n("Some(false)")), (2, 1), "{l}");
    drop(c);
    h.shutdown().await;
}

/// A device lost in the worker: a run failing as a lost one makes the host probe it there; the probe fails, the host
/// stops that worker's renders and the worker is retired: it ends by itself, the GPU no longer reads dead (GPU tools
/// are not refused), a probe finds no device, and the next GPU call starts a new worker. That one's loss is handled
/// too (the host's poller looks at each worker's device: `Render::epoch`), and a still renders in a third.
#[tokio::test(flavor = "multi_thread")]
async fn lost() {
    let d = Dir::new("rlost");
    let (r, n) = remote("lose,probe-fail");
    let (h, c) = headless(&d, &r).await;
    let w = "fake: the readback timed out";
    let said = format!("the GPU device was lost ({w}): this host's renders stop");
    for i in 1..=2 {
        let x = call(&c, "export", json!({ "path": rec(&d) }))
            .await
            .unwrap();
        let pid = r.pid().expect("its worker");
        let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
        assert_eq!(
            (&v["state"], &v["error"]),
            (&json!("failed"), &json!("fake: the GPU device was lost")),
            "{v}"
        );
        assert!(
            until(5.0, || d.log().matches(&said).count() == i).await,
            "the loss in worker {i} handled: {}",
            d.log()
        );
        assert!(until(5.0, || gone(pid)).await, "worker {i} ends by itself");
        assert_eq!(n.load(SeqCst), i);
    }
    let l = d.log();
    let retired = format!("x5desk's GPU worker for agents lost its device ({w}): it ends");
    assert_eq!(l.matches(&retired).count(), 2, "{l}");
    assert!(!matches!(r.gpu(), GpuSt::Dead(_)), "{:?}", r.gpu());
    let r2 = r.clone();
    let p = tokio::task::spawn_blocking(move || r2.probe())
        .await
        .unwrap();
    assert_eq!((p, n.load(SeqCst)), (Ok(()), 2), "no device to probe");
    let s = call(&c, "render_still", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    assert_eq!(s["state"], "done", "{s}");
    assert_eq!(n.load(SeqCst), 3);
    drop(c);
    h.shutdown().await;
}

/// A run stuck in the worker, through the host: the watchdog cancels it (the worker takes no cancel), probes the GPU
/// there, settles the run failed after its grace and wedges its lane in that worker, which says so and is retired: it
/// ends by itself (its stuck thread with it), and the next export renders in a new worker, whose lanes are whole.
#[tokio::test(flavor = "multi_thread")]
async fn stuck() {
    let d = Dir::new("rstuck");
    let (r, n) = remote_by(|n| if n == 0 { "stall" } else { "" }.into());
    let (h, c) = headless(&d, &r).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    h.sh.watch_quick(&x["job"], true);
    let pid = r.pid().expect("its worker");
    let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
    let e = v["error"].as_str().unwrap_or_default();
    assert!(
        v["state"] == "failed"
            && e.starts_with("stuck in frames: nothing for 1 s")
            && e.contains("the GPU's export lane is off"),
        "{v}"
    );
    // the probe's lines come once it answers: under load after the run was settled at its grace's end
    let probed = || {
        let l = d.log();
        l.contains("gpu: fake: probed") && l.contains("the GPU's probe passed")
    };
    assert!(until(5.0, probed).await, "{}", d.log());
    // its end said once it is reaped, a moment after it is gone
    let said = "ended (exit code 0): another took its place";
    assert!(
        until(5.0, || gone(pid) && d.log().contains(said)).await,
        "the worker with the stuck lane ends by itself"
    );
    let l = d.log();
    assert!(
        l.contains("gpu: x5desk's GPU worker for agents has a stuck lane (export): it ends")
            && l.contains(said),
        "{l}"
    );
    let y = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let v = status(&c, &y["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(10)),
        "{v}"
    );
    assert_eq!(n.load(SeqCst), 2);
    drop(c);
    h.shutdown().await;
}

/// A worker with a stuck lane ends only once its other renders did: a still stuck there (taking no cancel) wedges its
/// lane while an export runs on the other; the worker is retired at once (a still renders meanwhile in a new one), the
/// export ends done in it, then it ends. On a host of x5desk's window the stuck still's error says its worker ends.
#[tokio::test(flavor = "multi_thread")]
async fn wedged_waits() {
    let d = Dir::new("rwedge");
    let w = Win::new(&d, false).await;
    let (r, n) = remote_by(|n| {
        if n == 0 {
            "stall-still,frames=80,ms=50"
        } else {
            ""
        }
        .into()
    });
    let h = Host::attach(wremote(&d, &r), w.attach()).await.unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    status(&c, &x["job"], 10.0, |v| {
        v["frames_done"].as_u64().unwrap() >= 1
    })
    .await;
    let pid = r.pid().expect("its worker");
    let s = call(&c, "render_still", json!({ "path": rec(&d), "wait_s": 0 }))
        .await
        .unwrap();
    h.sh.watch_quick(&s["job"], true);
    let v = status(&c, &s["job"], 10.0, |v| v["finished"] == true).await;
    let e = v["error"].as_str().unwrap_or_default();
    assert!(
        v["state"] == "failed"
            && e.starts_with("stuck in frames: nothing for 1 s")
            && e.ends_with(
                "x5desk's GPU worker for agents that ran it ends, the next GPU call starts another"
            ),
        "{v}"
    );
    assert!(
        until(5.0, || d.log().contains("has a stuck lane (still)")).await,
        "{}",
        d.log()
    );
    // retired: no call goes to it, though its export goes on
    assert_ne!(r.pid(), Some(pid));
    let v = call(&c, "job_status", json!({ "job": x["job"] }))
        .await
        .unwrap();
    assert!(v["state"] == "running" && !gone(pid), "{v}");
    let t = call(&c, "render_still", json!({ "path": rec(&d), "wait_s": 10 }))
        .await
        .unwrap();
    assert_eq!(t["state"], "done", "{t}");
    assert_eq!(n.load(SeqCst), 2);
    let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(80)),
        "{v}"
    );
    assert!(until(5.0, || gone(pid)).await, "it ends after its export");
    drop(c);
    h.shutdown().await;
}

/// After `Remote::end` no call starts a worker (a straggler of the host that ended) until `Remote::reopen`; a start
/// halted before it began starts none either.
#[test]
fn sticky() {
    let (r, n) = remote("");
    let req = || Req {
        kind: Kind::Still,
        files: vec!["/v/x.insv".into()],
        want: Want::default(),
    };
    start(&r, false).unwrap();
    let pid = r.pid().unwrap();
    r.end(Duration::from_secs(1));
    assert!(gone(pid));
    assert_eq!(r.check(&req()).map(|_| ()), Err(ENDED.into()));
    assert_eq!(start(&r, false).map(|_| ()), Err(ENDED.into()));
    assert_eq!(n.load(SeqCst), 1);
    r.reopen();
    assert_eq!(
        start(&r, true).map(|_| ()),
        Err("the GPU's start halted: the host ends".into())
    );
    assert_eq!(n.load(SeqCst), 1);
    assert!(r.check(&req()).is_ok());
    assert_eq!(n.load(SeqCst), 2);
}

/// The hand-back while a submit is under way in the worker: the worker ends with the host, its call fails, and the
/// render reads cancelled "x5desk's window closed" (the sweep's cancel), not failed with the worker's end.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_submit() {
    let d = Dir::new("rclsub");
    let w = Win::new(&d, false).await;
    let (r, _) = remote("submit-ms=3000");
    let hs = Hosting::start(wremote(&d, &r), w.attach(), d.sock()).unwrap();
    assert!(
        until(30.0, || matches!(hs.state(), HostSt::Hosting { .. })).await,
        "{:?}",
        hs.state()
    );
    let h = hs.host().unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    assert!(
        until(10.0, || d
            .log()
            .contains("gpu: render-worker: fake: submitting"))
        .await,
        "{}",
        d.log()
    );
    drop((c, h));
    let (done, took) = end(hs, END).await;
    assert!(done && took < END, "{took:?}");
    let (k, _) = Renders::load(d.state().join("mcp-renders")).unwrap();
    let e = (k.v.iter().find(|j| j.h == x["job"]))
        .unwrap()
        .end
        .clone()
        .unwrap();
    assert_eq!(
        (e.state.as_str(), e.err.as_str()),
        ("cancelled", CLOSED),
        "{e:?}"
    );
}

/// A worker that stopped reading (SIGSTOP) with a pipe full of lines: no cancel waits on it, and `Remote::end` still
/// ends it within its bound (killed).
#[test]
fn stopped_pipe() {
    let d = Dir::new("rpipe");
    let (r, _) = remote("frames=100000,ms=50");
    let (run, _) = direct(&r, &d, "x", 1);
    let g = Stopped::new(&r);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        // far more than a pipe holds
        for _ in 0..5000 {
            run.cancel()
        }
        let _ = tx.send(());
    });
    assert!(
        rx.recv_timeout(Duration::from_secs(2)).is_ok(),
        "a cancel waited"
    );
    let (tx, rx) = mpsc::channel();
    let r2 = r.clone();
    std::thread::spawn(move || {
        let t = Instant::now();
        r2.end(Duration::from_millis(500));
        let _ = tx.send(t.elapsed());
    });
    let took = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the end within its bound");
    assert!(took < Duration::from_secs(3), "{took:?}");
    g.gone();
}

/// `Remote`'s drop with a running child leaves no process behind: killed and reaped.
#[test]
fn dropped() {
    let (r, _) = remote("");
    let s = Start {
        cubecl: None,
        child: None,
        log: Arc::new(|_| {}),
        halt: Arc::default(),
    };
    assert_eq!(r.start(&s).map(|i| i.adapter), Ok("Fake GPU".into()));
    let pid = r.pid().unwrap();
    assert!(!gone(pid));
    drop(r);
    assert!(gone(pid), "killed and reaped");
}

/// A child that speaks another version of the protocol: the call fails saying so, and the child is ended.
#[test]
fn version() {
    let (r, _) = sh(r#"echo '{"v":2,"gpu":"Off"}'; exec cat >/dev/null"#);
    let (tx, rx) = mpsc::channel();
    let r2 = r.clone();
    std::thread::spawn(move || {
        let x = r2.check(&Req {
            kind: Kind::Still,
            files: vec!["/v/x.insv".into()],
            want: Want::default(),
        });
        let _ = tx.send(x.map(|_| ()));
    });
    let e = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("an answer")
        .unwrap_err();
    assert_eq!(
        e,
        "x5desk's GPU worker for agents speaks version 2 of its protocol, this x5desk 1"
    );
    assert!(r.pid().is_none());
}

/// The same through a host: the tool's call fails saying so, and the host's log has it, though no GPU start ever gave
/// a sink (the host gives its log at its start, `Render::log`).
#[tokio::test(flavor = "multi_thread")]
async fn version_logged() {
    let d = Dir::new("rver");
    let (r, _) = sh(r#"echo '{"v":2,"gpu":"Off"}'; exec cat >/dev/null"#);
    let (h, c) = headless(&d, &r).await;
    let said = "x5desk's GPU worker for agents speaks version 2 of its protocol, this x5desk 1";
    let e = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap_err();
    assert!(e.contains(said), "{e}");
    assert!(
        until(2.0, || d.log().contains(&format!("gpu: {said}"))).await,
        "{}",
        d.log()
    );
    drop(c);
    h.shutdown().await;
}

/// Lines `r` says into a list (as a host's log takes them).
fn lines(r: &Remote) -> Arc<Mutex<Vec<String>>> {
    let v = Arc::new(Mutex::new(vec![]));
    let v2 = v.clone();
    r.log(Some(Arc::new(move |l| v2.lock().unwrap().push(l))));
    v
}

/// A submit the worker answers just before it ends at its stdin's end (`Remote::end`, the host's sweep's cancel of the
/// run not sent yet, as its submit had not returned): the run reads cancelled, as every run of a worker ended on
/// purpose, not failed with the worker's end.
#[test]
fn told_ok() {
    let d = Dir::new("rtold");
    let (r, _) = remote("ok-at-eof");
    start(&r, false).unwrap();
    // after the start, whose own sink it replaces
    let said = lines(&r);
    let req = || Req {
        kind: Kind::Export,
        files: vec![d.0.join(REC)],
        want: Want::default(),
    };
    let p = Auto::new("").check(&req()).unwrap();
    let dst = d.0.join("x.mp4");
    let part = media::part::create(&dst).unwrap();
    let (tx, rx) = mpsc::channel();
    let (r2, q) = (r.clone(), req());
    std::thread::spawn(move || {
        let _ = tx.send(r2.submit(q, &p, &dst, part, Lane::Export));
    });
    let end = Instant::now() + Duration::from_secs(5);
    let read = "render-worker: by hand: submit read";
    while !said.lock().unwrap().iter().any(|l| l == read) {
        assert!(Instant::now() < end, "{:?}", said.lock().unwrap());
        std::thread::sleep(Duration::from_millis(10))
    }
    r.end(Duration::from_secs(5));
    let run = (rx.recv_timeout(Duration::from_secs(5)).unwrap()).expect("answered ok");
    assert_eq!(run.state(), RunSt::Cancelled);
}

/// `Remote::end` on a worker whose stdout stays open past its end (a grandchild holds the protocol's pipe): its end
/// seen apart from that pipe, back within the bound and `REAP`, its run then reading cancelled, not running on into
/// the host's wind-down.
#[test]
fn lingers() {
    let d = Dir::new("rling");
    let (r, _) = remote("stall,linger=6");
    let (run, pid) = direct(&r, &d, "x", 0);
    let k = r.me.slot.lock().unwrap().kid.clone().unwrap();
    let t = Instant::now();
    r.end(Duration::from_millis(500));
    let took = t.elapsed();
    println!("the end with the worker's stdout held open: {took:?}");
    assert!(
        took < Duration::from_millis(500) + REAP + Duration::from_millis(500),
        "{took:?}"
    );
    assert_eq!(run.state(), RunSt::Cancelled);
    // the grandchild gone, the pipe closed: the worker reaped, nothing left
    assert!(k.wait(Duration::from_secs(10)));
    assert!(gone(pid));
}

/// A worker that dies while a grandchild holds its protocol's pipe open (`linger`): its reader reads what it left and
/// ends then, not once the grandchild lets go of the pipe (6 s later), nor at `DRAIN`; its run fails with its end.
#[test]
fn reader_ends() {
    let d = Dir::new("rreader");
    let (r, _) = remote("stall,linger=6");
    let (run, pid) = direct(&r, &d, "x", 0);
    let k = r.me.slot.lock().unwrap().kid.clone().unwrap();
    // SAFETY: kill(2) on the test's own child, not reaped yet (its watch reaps it)
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
    let end = Instant::now() + DRAIN;
    while !k.eof.load(Relaxed) {
        assert!(Instant::now() < end, "its reader still waits on the pipe");
        std::thread::sleep(Duration::from_millis(10))
    }
    assert!(k.wait(DRAIN), "its end told");
    assert_eq!(run.state(), RunSt::Failed(ended("signal 9, SIGKILL")));
}

/// A trim does not hold the worker's idle exit off: a slow one (800 ms) within the idle period (1.5 s), and the worker
/// still ends a period after its last answer, not a period after the trim.
#[test]
fn trim_idle() {
    let (r, _) = remote("idle=1500,trim-ms=800");
    start(&r, false).unwrap();
    let t0 = Instant::now();
    let pid = r.pid().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    r.trim();
    assert!(
        t0.elapsed() >= Duration::from_millis(1100),
        "the trim took its time"
    );
    let end = t0 + Duration::from_millis(2100);
    while !gone(pid) {
        assert!(
            Instant::now() < end,
            "still there {:?} after its last answer",
            t0.elapsed()
        );
        std::thread::sleep(Duration::from_millis(20))
    }
}

/// A submit to a worker whose GPU has not started (the one that started it ended idle since, as one does while an
/// export waits for the window's encoder): the newest start's options start the new worker's GPU first, and the run
/// renders there.
#[test]
fn restarted_submit() {
    let d = Dir::new("rresub");
    // the first workers end idle, the submit's does not: under load a worker can end idle before a request reached it,
    // which then goes to the next one (`leave_race`)
    let late = Arc::new(AtomicBool::new(false));
    let l2 = late.clone();
    let (r, n) = remote_by(move |_| if l2.load(SeqCst) { "" } else { "idle=300" }.into());
    let said = Arc::new(Mutex::new(vec![]));
    let s2 = said.clone();
    r.start(&Start {
        cubecl: None,
        child: None,
        log: Arc::new(move |l| s2.lock().unwrap().push(l)),
        halt: Arc::default(),
    })
    .unwrap();
    let req = || Req {
        kind: Kind::Export,
        files: vec![d.0.join(REC)],
        want: Want::default(),
    };
    let p = r.check(&req()).unwrap();
    let pid = r.pid().unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while !(gone(pid) && r.pid().is_none()) {
        assert!(Instant::now() < end, "it ends idle");
        std::thread::sleep(Duration::from_millis(20))
    }
    late.store(true, SeqCst);
    let first = n.load(SeqCst);
    let dst = d.0.join("x.mp4");
    let part = media::part::create(&dst).unwrap();
    let run = r.submit(req(), &p, &dst, part, Lane::Export).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !fin(&run.state()) {
        assert!(Instant::now() < end, "{:?}", run.state());
        std::thread::sleep(Duration::from_millis(20))
    }
    assert!(
        matches!(run.state(), RunSt::Done { frames: 10, .. }),
        "{:?}",
        run.state()
    );
    assert!(dst.is_file());
    assert_eq!(n.load(SeqCst), first + 1, "one worker for the submit");
    let up = said
        .lock()
        .unwrap()
        .iter()
        .filter(|l| *l == "fake: up")
        .count();
    assert_eq!(up, 2, "{:?}", said.lock().unwrap());
}

/// The idle exit's race: a request the worker read once its idle exit was decided goes unanswered, and the parent
/// asks the next worker, which answers; nothing fails, the GPU does not read failed, one line for the idle end.
#[test]
fn leave_race() {
    let (r, n) = remote_by(|n| if n == 0 { "leave-on-request" } else { "" }.into());
    let said = lines(&r);
    let req = Req {
        kind: Kind::Still,
        files: vec!["/v/x.insv".into()],
        want: Want::default(),
    };
    assert_eq!(r.check(&req).map(|p| p.frames), Ok(1));
    assert_eq!(n.load(SeqCst), 2);
    assert!(!matches!(r.gpu(), GpuSt::Failed { .. }), "{:?}", r.gpu());
    let l = said.lock().unwrap().join("\n");
    assert_eq!(l.matches("ended, idle").count(), 1, "{l}");
    assert!(!l.contains("ended (exit"), "{l}");
}

/// The idle exit's `bye` read late (the reader held up 1.5 s in the log line before it, as a loaded machine holds a
/// thread up, past the half second the exit alone was once given): the call it left unread still goes to the next
/// worker, nothing fails, one line for the idle end.
#[test]
fn bye_late() {
    let (r, n) = remote_by(|n| if n == 0 { "bye-at-request" } else { "" }.into());
    let said = Arc::new(Mutex::new(vec![]));
    let s2 = said.clone();
    r.log(Some(Arc::new(move |l: String| {
        if l == "by hand: leaving" {
            std::thread::sleep(Duration::from_millis(1500))
        }
        s2.lock().unwrap().push(l)
    })));
    let req = Req {
        kind: Kind::Still,
        files: vec!["/v/x.insv".into()],
        want: Want::default(),
    };
    assert_eq!(r.check(&req).map(|p| p.frames), Ok(1));
    assert_eq!(n.load(SeqCst), 2);
    let l = said.lock().unwrap().join("\n");
    assert_eq!(l.matches("ended, idle").count(), 1, "{l}");
    assert!(!l.contains("ended (exit"), "{l}");
}

/// A job_cancel while the export's submit waits in the worker, which then dies (SIGKILL): on a host of x5desk's window
/// the job ends cancelled (what was asked), nothing left; on a headless host failed with the worker's end, as a failed
/// submit always ended there.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_submit() {
    for attached in [true, false] {
        let d = Dir::new(if attached { "rcsub" } else { "rcsubh" });
        let (r, _) = remote("submit-ms=10000");
        let (h, c, _w) = match attached {
            true => {
                let w = Win::new(&d, false).await;
                let h = Host::attach(wremote(&d, &r), w.attach()).await.unwrap();
                std::fs::create_dir_all(h.agent()).unwrap();
                let c = client(&h).await;
                (h, c, Some(w))
            }
            false => {
                let (h, c) = headless(&d, &r).await;
                (h, c, None)
            }
        };
        let x = call(&c, "export", json!({ "path": rec(&d) }))
            .await
            .unwrap();
        assert!(
            until(10.0, || d
                .log()
                .contains("gpu: render-worker: fake: submitting"))
            .await,
            "{}",
            d.log()
        );
        let pid = r.pid().unwrap();
        let kill = async {
            let v = status(&c, &x["job"], 5.0, |v| v["cancel_requested"] == true).await;
            assert_eq!(v["cancel_requested"], true, "{v}");
            // SAFETY: kill(2) on the test's own child
            assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
        };
        let (v, ()) = tokio::join!(call(&c, "job_cancel", json!({ "job": x["job"] })), kill);
        v.unwrap();
        let v = status(&c, &x["job"], 5.0, |v| v["finished"] == true).await;
        match attached {
            true => assert!(v["state"] == "cancelled" && v["error"].is_null(), "{v}"),
            false => assert_eq!(
                (&v["state"], &v["error"]),
                (&json!("failed"), &json!(ended("signal 9, SIGKILL"))),
                "{v}"
            ),
        }
        assert!(left(&v).is_empty(), "{:?}", left(&v));
        drop(c);
        h.shutdown().await;
    }
}

/// A device lost in the worker while an export waits for the window's encoder: the waiting export never touched that
/// device, so once the worker is gone (retired: it ends by itself) and the window done, it renders in a new worker's
/// device and ends done, not failed as lost.
#[tokio::test(flavor = "multi_thread")]
async fn lost_waiting() {
    let d = Dir::new("rlostw");
    let w = Win::new(&d, false).await;
    let flag = Arc::new(Mutex::new(Some("a live output (RTMP)".to_string())));
    let f2 = flag.clone();
    let a = Attach {
        encoding: Arc::new(move || f2.lock().unwrap().clone()),
        ..w.attach()
    };
    let (r, n) = remote_by(|n| if n == 0 { "lose-still,probe-fail" } else { "" }.into());
    let h = Host::attach(wremote(&d, &r), a).await.unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let v = status(&c, &x["job"], 10.0, |v| v["phase"] == "window_encoding").await;
    assert_eq!(v["phase"], "window_encoding", "{v}");
    let pid = r.pid().expect("its worker");
    let s = call(&c, "render_still", json!({ "path": rec(&d), "wait_s": 10 })).await;
    assert!(
        format!("{s:?}").contains("fake: the GPU device was lost"),
        "{s:?}"
    );
    assert!(
        until(5.0, || d.log().contains(
            "the GPU device was lost (fake: the readback timed out)"
        ))
        .await,
        "{}",
        d.log()
    );
    // past the grace a lost device's mark gives
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(until(5.0, || gone(pid) && r.pid().is_none()).await);
    *flag.lock().unwrap() = None;
    let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(10)),
        "{v}"
    );
    assert_eq!(n.load(SeqCst), 2);
    drop(c);
    h.shutdown().await;
}

/// A cache dir that is not UTF-8 (a HOME that is not): the GPU starts, the worker given the very path.
#[test]
fn cubecl_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let (r, _) = remote("");
    let c = PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/x5\xff/cubecl-mcp"));
    let said = Arc::new(Mutex::new(vec![]));
    let s2 = said.clone();
    let i = r.start(&Start {
        cubecl: Some(c.clone()),
        child: None,
        log: Arc::new(move |l| s2.lock().unwrap().push(l)),
        halt: Arc::default(),
    });
    assert_eq!(i.map(|i| i.adapter), Ok("Fake GPU".into()));
    let want = format!("fake: cubecl {c:?}");
    assert!(
        said.lock().unwrap().contains(&want),
        "{:?}",
        said.lock().unwrap()
    );
}

/// The worker's end seen apart from its stdout: a grandchild holds the protocol's pipe open (as a fork elsewhere in the
/// window may inherit it) and the worker is killed mid-export: its run reads the worker's end at once, not when the
/// pipe closes, and the next call starts a new worker.
#[test]
fn held_crash() {
    let d = Dir::new("rheld");
    let (r, n) = remote("linger=6,frames=1000,ms=50");
    let (run, pid) = direct(&r, &d, "x", 1);
    // SAFETY: kill(2) on the test's own child, running
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
    let end = Instant::now() + Duration::from_secs(3);
    while !fin(&run.state()) {
        assert!(Instant::now() < end, "{:?}", run.state());
        std::thread::sleep(Duration::from_millis(20))
    }
    assert_eq!(run.state(), RunSt::Failed(ended("signal 9, SIGKILL")));
    assert!(gone(pid));
    // a thread: a call waiting on the dead worker fails the test rather than hangs it
    let (tx, rx) = mpsc::channel();
    let r2 = r.clone();
    std::thread::spawn(move || {
        let x = r2.check(&Req {
            kind: Kind::Still,
            files: vec!["/v/x.insv".into()],
            want: Want::default(),
        });
        let _ = tx.send(x.map(|p| p.frames));
    });
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).expect("answered"),
        Ok(1)
    );
    assert_eq!(n.load(SeqCst), 2);
}

/// An export being submitted as the device is lost, then held back as x5desk's window encodes: it never reached that
/// device, so the loss's mark goes with the hold, and once the window is done it renders and ends done (not failed as
/// lost a grace after its submit).
#[tokio::test(flavor = "multi_thread")]
async fn lost_submitting() {
    let d = Dir::new("rlosts");
    let w = Win::new(&d, false).await;
    let flag = Arc::new(Mutex::new(Some("a live output (RTMP)".to_string())));
    let host: Arc<OnceLock<Weak<Host>>> = Arc::default();
    let (f2, h2, once) = (flag.clone(), host.clone(), AtomicBool::new(false));
    let a = Attach {
        // the first look, the export's submit: the device lost meanwhile (the host's own handling of it)
        encoding: Arc::new(move || {
            if let Some(h) = h2.get().and_then(Weak::upgrade)
                && !once.swap(true, SeqCst)
            {
                h.sh.lost(
                    "a test's loss",
                    h.sh.render.as_ref().map_or(0, |r| r.epoch()),
                )
            }
            f2.lock().unwrap().clone()
        }),
        ..w.attach()
    };
    let (r, _) = remote("");
    let h = Host::attach(wremote(&d, &r), a).await.unwrap();
    host.set(Arc::downgrade(&h)).unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let v = status(&c, &x["job"], 10.0, |v| v["phase"] == "window_encoding").await;
    assert_eq!(v["phase"], "window_encoding", "{v}");
    assert!(d.log().contains("the GPU device was lost (a test's loss)"));
    // past the grace a lost device's mark gives
    tokio::time::sleep(Duration::from_millis(1200)).await;
    *flag.lock().unwrap() = None;
    let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(10)),
        "{v}"
    );
    drop(c);
    h.shutdown().await;
}

/// The window done just as its last waiting export was cancelled: nothing goes on, so nothing is said and no worker
/// starts for it (its first ended idle meanwhile).
#[tokio::test(flavor = "multi_thread")]
async fn release_none() {
    let d = Dir::new("rrelno");
    let w = Win::new(&d, false).await;
    // the window done: the export cancelled in that very look (between the poller's two looks at the waiting ones)
    let done = Arc::new(AtomicBool::new(false));
    let host: Arc<OnceLock<(Weak<Host>, String)>> = Arc::default();
    let (d2, h2) = (done.clone(), host.clone());
    let a = Attach {
        encoding: Arc::new(move || {
            if !d2.load(SeqCst) {
                return Some("a live output (RTMP)".into());
            }
            if let Some((h, j)) = h2.get()
                && let Some(h) = h.upgrade()
            {
                let _ = crate::server::render::cancel_render(&h.sh, j);
            }
            None
        }),
        ..w.attach()
    };
    let (r, n) = remote("idle=500");
    let h = Host::attach(wremote(&d, &r), a).await.unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    host.set((Arc::downgrade(&h), bare(&x["job"]))).unwrap();
    let v = status(&c, &x["job"], 10.0, |v| v["phase"] == "window_encoding").await;
    assert_eq!(v["phase"], "window_encoding", "{v}");
    let pid = r.pid().expect("its worker");
    assert!(
        until(5.0, || r.pid().is_none() && gone(pid)).await,
        "it ends idle"
    );
    // under load one can end idle before the export's first request reached it, which went to the next (`leave_race`)
    let first = n.load(SeqCst);
    done.store(true, SeqCst);
    let v = status(&c, &x["job"], 5.0, |v| v["finished"] == true).await;
    assert_eq!(v["state"], "cancelled", "{v}");
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let l = d.log();
    assert!(!l.contains("x5desk's window no longer encodes"), "{l}");
    assert_eq!(
        (n.load(SeqCst), r.pid()),
        (first, None),
        "no worker for nothing"
    );
    drop(c);
    h.shutdown().await;
}

/// A loss handled while an export is being submitted on a host of x5desk's window: the submit goes to a worker that
/// works (the lost one, retired, fails what it takes itself), so the export is not settled failed as lost a grace later
/// while it renders; it ends done.
#[tokio::test(flavor = "multi_thread")]
async fn lost_submit_window() {
    let d = Dir::new("rlostw2");
    let w = Win::new(&d, false).await;
    let host: Arc<OnceLock<Weak<Host>>> = Arc::default();
    let (h2, once) = (host.clone(), AtomicBool::new(false));
    let a = Attach {
        // the first look, the export's submit: the device lost meanwhile (the host's own handling of it)
        encoding: Arc::new(move || {
            if let Some(h) = h2.get().and_then(Weak::upgrade)
                && !once.swap(true, SeqCst)
            {
                h.sh.lost(
                    "a test's loss",
                    h.sh.render.as_ref().map_or(0, |r| r.epoch()),
                )
            }
            None
        }),
        ..w.attach()
    };
    // 2 s: longer than the grace a lost device's mark gives
    let (r, _) = remote("frames=40,ms=50");
    let h = Host::attach(wremote(&d, &r), a).await.unwrap();
    host.set(Arc::downgrade(&h)).unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(40)),
        "{v}"
    );
    assert!(d.log().contains("the GPU device was lost (a test's loss)"));
    drop(c);
    h.shutdown().await;
}

/// A wedge goes only to the worker whose run on that lane a cancel did not end: one with none there (the stuck run's
/// worker gone since) is left whole, not retired.
#[test]
fn wedge_stale() {
    let (r, n) = remote("");
    start(&r, false).unwrap();
    let pid = r.pid().unwrap();
    r.wedge(Lane::Export, "a stuck run of a worker that ended");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        matches!(r.gpu(), GpuSt::Ready(i) if i.wedged.is_empty()),
        "{:?}",
        r.gpu()
    );
    assert_eq!((r.pid(), n.load(SeqCst)), (Some(pid), 1));
}

/// A run's device is its worker's number, the count `Render::epoch` gives while that worker is the newest.
#[test]
fn epochs() {
    let d = Dir::new("repoch");
    let (r, n) = remote("frames=1000,ms=50");
    let (a, _) = direct(&r, &d, "a", 1);
    assert_eq!((a.epoch(), r.epoch()), (1, 1));
    r.end(Duration::from_secs(1));
    r.reopen();
    let (b, _) = direct(&r, &d, "b", 1);
    assert_eq!(
        (a.epoch(), b.epoch(), r.epoch(), n.load(SeqCst)),
        (1, 2, 2, 2)
    );
    r.end(Duration::from_secs(1));
}

/// A run's last state is never written over: the worker's next states of it, read while `bury` has set it failed with
/// a loss but not yet taken it out of the child's runs (held so here, set by hand as `bury` does), leave it failed,
/// so the host never reads it running again.
#[test]
fn last_kept() {
    let d = Dir::new("rlast");
    let (r, _) = remote("frames=1000,ms=50");
    let (run, _) = direct(&r, &d, "x", 1);
    let k = r.me.slot.lock().unwrap().kid.clone().expect("a child");
    let m = (k.runs.lock().unwrap().values().next().cloned()).expect("its mirror");
    let why = super::lost("a test's loss");
    *m.st.lock().unwrap() = RunSt::Failed(why.clone());
    // a frame every 50 ms, its state sent every 100 ms
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(run.state(), RunSt::Failed(why.clone()));
    r.end(Duration::from_secs(1));
    assert_eq!(run.state(), RunSt::Failed(why));
}

/// A loss in one worker stops only that worker's renders: worker 1, retired with a stuck still lane, still renders an
/// export when worker 2, the one calls go to, loses its device (a still fails as lost there, then its probe fails).
/// The host handles that loss: worker 2's export fails with it, the export in worker 1 runs on and ends done, and a
/// still renders in worker 3.
#[tokio::test(flavor = "multi_thread")]
async fn lost_beside() {
    let d = Dir::new("rlostb");
    let w = Win::new(&d, false).await;
    let (r, n) = remote_by(|n| {
        match n {
            0 => "stall-still,frames=200,ms=50",
            1 => "lose-still,probe-fail,frames=200,ms=50",
            _ => "",
        }
        .into()
    });
    let h = Host::attach(wremote(&d, &r), w.attach()).await.unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    let running = |v: &Value| v["frames_done"].as_u64().unwrap() >= 1;
    // worker 1: an export, and a still stuck beside it, settled stuck and its lane wedged: retired
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    status(&c, &x["job"], 10.0, running).await;
    let pid1 = r.pid().expect("worker 1");
    let s = call(&c, "render_still", json!({ "path": rec(&d), "wait_s": 0 }))
        .await
        .unwrap();
    h.sh.watch_quick(&s["job"], true);
    let v = status(&c, &s["job"], 10.0, |v| v["finished"] == true).await;
    let e = v["error"].as_str().unwrap_or_default();
    assert!(
        v["state"] == "failed" && e.starts_with("stuck in frames: nothing for 1 s"),
        "{v}"
    );
    assert!(
        until(5.0, || d.log().contains("has a stuck lane (still)")).await,
        "{}",
        d.log()
    );
    // worker 2: an export, then a still that fails as a lost device, and the probe that follows fails too
    let y = call(&c, "export", json!({ "path": rec(&d), "name": "y" }))
        .await
        .unwrap();
    status(&c, &y["job"], 10.0, running).await;
    let pid2 = r.pid().expect("worker 2");
    assert_ne!(pid1, pid2);
    let t = call(&c, "render_still", json!({ "path": rec(&d), "wait_s": 10 })).await;
    assert!(
        format!("{t:?}").contains("fake: the GPU device was lost"),
        "{t:?}"
    );
    let why = "the GPU device was lost (fake: the readback timed out)";
    let said = format!("{why}: the renders of x5desk's GPU worker for agents that had it stop");
    assert!(until(5.0, || d.log().contains(&said)).await, "{}", d.log());
    let v = status(&c, &y["job"], 10.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["error"]),
        (&json!("failed"), &json!(why)),
        "{v}"
    );
    // worker 1's device is another: its export was still running at the loss, and goes on
    let v = call(&c, "job_status", json!({ "job": x["job"] }))
        .await
        .unwrap();
    assert!(
        v["state"] == "running" && v["frames_done"].as_u64().unwrap() < 200,
        "{v}"
    );
    let t = call(&c, "render_still", json!({ "path": rec(&d), "wait_s": 10 }))
        .await
        .unwrap();
    assert_eq!(t["state"], "done", "{t}");
    assert_eq!(n.load(SeqCst), 3);
    let v = status(&c, &x["job"], 20.0, |v| v["finished"] == true).await;
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("done"), &json!(200)),
        "{v}"
    );
    assert!(until(5.0, || gone(pid1) && gone(pid2)).await);
    drop(c);
    h.shutdown().await;
}

/// A run settled stuck on a host whose renders run in the render worker keeps no timed recording off: its thread was
/// in the worker (retired, it ends), whose crash never ends the host and its timer. Renders and timed recordings
/// still exclude each other while both run.
#[tokio::test(flavor = "multi_thread")]
async fn stuck_timed() {
    let d = Dir::new("rstimed");
    let w = Win::new(&d, false).await;
    let (r, _) = remote_by(|n| if n == 0 { "stall" } else { "" }.into());
    let h = Host::attach(wremote(&d, &r), w.attach()).await.unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    let c = client(&h).await;
    let x = call(&c, "export", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    h.sh.watch_quick(&x["job"], true);
    let v = status(&c, &x["job"], 10.0, |v| v["finished"] == true).await;
    let e = v["error"].as_str().unwrap_or_default();
    assert!(
        v["state"] == "failed"
            && e.starts_with("stuck in frames: nothing for 1 s")
            && e.ends_with("the next GPU call starts another"),
        "{v}"
    );
    assert_eq!(h.sh.rendering.load(SeqCst), 0, "no render runs");
    call(&c, "camera_connect", json!({})).await.unwrap();
    call(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" }))
        .await
        .unwrap();
    let v = call(
        &c,
        "capture_record",
        json!({ "action": "start", "seconds": 120 }),
    )
    .await
    .unwrap();
    // its seconds count from when the camera began, a moment ago
    let left = v["stops_in_s"].as_f64().unwrap_or(0.0);
    assert!(
        v["capturing"] == true && (119.0..=120.0).contains(&left),
        "{v}"
    );
    let e = call(&c, "render_still", json!({ "path": rec(&d) }))
        .await
        .unwrap_err();
    assert!(
        e.contains("(capture_record, seconds): render after it ends"),
        "{e}"
    );
    call(&c, "capture_record", json!({ "action": "stop" }))
        .await
        .unwrap();
    drop(c);
    h.shutdown().await;
}

/// A host of x5desk's window that ended before it served (its camera another process's: a split endpoint) ended its
/// backend too; the window's next host gets the backend again (`Render::reopen`), and its GPU calls start a worker.
#[tokio::test(flavor = "multi_thread")]
async fn split_reopen() {
    let d = Dir::new("rsplit");
    let w = Win::new(&d, true).await;
    w.sim.held.store(true, SeqCst);
    let (r, n) = remote("frames=5,ms=10");
    let hs = Hosting::start(wremote(&d, &r), w.attach(), d.sock()).unwrap();
    let split = || matches!(hs.state(), HostSt::Client { .. });
    assert!(until(10.0, split).await, "{:?}", hs.state());
    w.sim.held.store(false, SeqCst);
    // the user's Connect: the window hosts once its camera is connected
    let c = cam::camera::Cmd::Connect { clock: true };
    w.attach().cam.send(c).unwrap();
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    let h = hs.host().unwrap();
    let c = client(&h).await;
    let s = call(&c, "render_still", json!({ "path": rec(&d) }))
        .await
        .unwrap();
    assert_eq!(s["state"], "done", "{s}");
    assert_eq!(n.load(SeqCst), 1, "one worker");
    drop((c, h));
    let (done, _) = end(hs, END).await;
    assert!(done);
}

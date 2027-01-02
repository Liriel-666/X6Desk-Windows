//! `x5desk mcp render-worker`'s side of its protocol ([`serve`]): the render backend of a host of x5desk's window runs
//! in this child, never on the window's GPU (`remote::Remote` is the parent's side). JSON lines over stdio, `"v": 1`
//! ([`V`]) in every one:
//! - parent → worker, one request a line with its `id` and `call`: `check` (`req`), `start` (`cubecl`: text, or its
//!   bytes when it is not UTF-8, [`Wpath`]; `child`: whether the self-test runs in a `gpu-check` child of this
//!   worker's), `halt` (a start under way ends `Off`), `probe`, `submit` (`req`, `plan`, `dst`, `part`: the identity
//!   of the `<dst>.part` the host reserved, `lane`; its run is known by the request's id), `wedge` (`lane`, `why`),
//!   `trim`, `cancel` (`run`);
//! - worker → parent: each answer, `{"id", "ok": …}` or `{"id", "err": …}`; a run's state when it changes,
//!   `{"run", "st"}` (its last when it ended, then the run is let go of); the GPU's state when it changes, `{"gpu"}`;
//!   the start's log lines, `{"log"}`; `{"bye": "idle"}` before an idle exit.
//!
//! A request of another version is answered with an error that names both. Each call but `cancel` and `halt` runs on
//! a thread of its own, so a start that takes seconds never holds a cancel up. The submitted `.part` is opened again by
//! its path (no link followed, never made or truncated) and taken only while it is the file the host reserved (its
//! identity: renders never go to FAT or exFAT, whose file numbers change). Driver prints go to stderr (the stdout
//! guard), which the parent passes on to the host's log. It ends at stdin's EOF (the parent gone, or done with it): its
//! runs cancelled, given up to [`EOF`] to stop (the states they reached then sent), the `.part`s of those still going
//! left as a crash leaves them (the next host settles them by identity); and after `idle` with no run and no request
//! (the host's idle trim period, counted from the last run's end or the last answer; a trim does not count, though one
//! under way holds the exit back), the parent starting another at its next GPU call.

use crate::render::{GpuSt, Lane, NO_GPU, Plan, Render, Req, Run, RunSt, Start, panicked};
use media::part::{Id, Part};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// The protocol's version, in every line both ways.
pub const V: u64 = 1;

/// How long the worker gives its runs, cancelled at stdin's EOF, to stop before it ends.
pub const EOF: Duration = Duration::from_millis(500);

/// How often the runs' and the GPU's states are read.
const LOOK: Duration = Duration::from_millis(100);

/// What the parent asks.
#[derive(Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
enum Call {
    Check {
        req: Box<Req>,
    },
    Start {
        cubecl: Option<Wpath>,
        child: bool,
    },
    Halt,
    Probe,
    Submit {
        req: Box<Req>,
        plan: Box<Plan>,
        dst: PathBuf,
        part: Wid,
        lane: Lane,
    },
    Wedge {
        lane: Lane,
        why: String,
    },
    Trim,
    Cancel {
        run: u64,
    },
}

/// A `.part`'s identity on the wire: its birth (ns) as text, since a JSON value carries no i128.
#[derive(Serialize, Deserialize)]
pub struct Wid {
    dev: u64,
    ino: u64,
    birth: Option<String>,
}

impl From<Id> for Wid {
    fn from(i: Id) -> Wid {
        Wid {
            dev: i.dev,
            ino: i.ino,
            birth: i.birth.map(|b| b.to_string()),
        }
    }
}

impl TryFrom<Wid> for Id {
    type Error = String;

    fn try_from(w: Wid) -> Result<Id, String> {
        let birth = (w
            .birth
            .map(|b| b.parse().map_err(|e| format!("the part's birth: {e}"))))
        .transpose()?;
        Ok(Id {
            dev: w.dev,
            ino: w.ino,
            birth,
        })
    }
}

/// A path on the wire: its text, or its bytes when it is not UTF-8 (a unix cache dir under a HOME that is not), so it
/// crosses as the parent has it.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum Wpath {
    Text(String),
    Bytes(Vec<u8>),
}

impl From<&Path> for Wpath {
    fn from(p: &Path) -> Wpath {
        match p.to_str() {
            Some(s) => Wpath::Text(s.into()),
            #[cfg(unix)]
            None => Wpath::Bytes(std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str()).to_vec()),
            #[cfg(not(unix))]
            None => Wpath::Text(p.to_string_lossy().into()),
        }
    }
}

impl From<Wpath> for PathBuf {
    fn from(w: Wpath) -> PathBuf {
        match w {
            Wpath::Text(s) => s.into(),
            #[cfg(unix)]
            Wpath::Bytes(b) => {
                <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(b).into()
            }
            #[cfg(not(unix))]
            Wpath::Bytes(b) => String::from_utf8_lossy(&b).into_owned().into(),
        }
    }
}

/// The parent's request line: `call` with `args` (an object) under `id`.
pub fn ask(id: u64, call: &str, args: Value) -> String {
    let mut v = json!({ "v": V, "id": id, "call": call });
    if let (Some(o), Value::Object(a)) = (v.as_object_mut(), args) {
        o.extend(a)
    }
    v.to_string()
}

/// Requests being answered (trims apart), when the last one came or was answered (a trim counts for neither: it is
/// the host's own idle signal, though one under way holds the exit back), and the idle exit decided: under one lock
/// with the reader's taking of a request, so none is taken once the exit is.
struct Act {
    busy: usize,
    trims: usize,
    last: Instant,
    leaving: bool,
}

/// A test's hook: the next request but a trim finds the idle exit decided, as one read just after it does.
#[cfg(test)]
pub(crate) static LEAVE: AtomicBool = AtomicBool::new(false);

/// The runs by their submit's id, with the state sent last.
type Runs = HashMap<u64, (Arc<dyn Run>, Option<RunSt>)>;

/// The worker's state, its threads share.
struct W {
    r: Option<Arc<dyn Render>>,
    out: Mutex<Box<dyn Write + Send>>,
    runs: Mutex<Runs>,
    act: Mutex<Act>,
    /// the newest start's halt
    halt: Mutex<Arc<AtomicBool>>,
    /// this worker's executable, for the self-test child (`x5desk mcp gpu-check`)
    child: Option<PathBuf>,
}

impl W {
    /// One line out, whole and flushed (a parent gone: dropped).
    fn say(&self, mut v: Value) {
        v["v"] = V.into();
        let mut s = v.to_string();
        s.push('\n');
        let mut o = self.out.lock().unwrap_or_else(|e| e.into_inner());
        let _ = o.write_all(s.as_bytes()).and_then(|_| o.flush());
    }

    fn answer(&self, id: u64, r: Result<Value, String>) {
        self.say(match r {
            Ok(v) => json!({ "id": id, "ok": v }),
            Err(e) => json!({ "id": id, "err": e }),
        })
    }

    /// Call `c` (request `id`) on the backend.
    fn call(self: &Arc<W>, id: u64, c: Call) -> Result<Value, String> {
        let r = self.r.as_ref().ok_or(NO_GPU)?;
        let v = |x: Result<Value, serde_json::Error>| x.map_err(|e| e.to_string());
        match c {
            Call::Check { req } => v(serde_json::to_value(r.check(&req)?)),
            Call::Start { cubecl, child } => {
                let halt = Arc::new(AtomicBool::new(false));
                *self.halt.lock().unwrap() = halt.clone();
                let w = Arc::downgrade(self);
                let s = Start {
                    cubecl: cubecl.map(PathBuf::from),
                    child: self.child.clone().filter(|_| child),
                    log: Arc::new(move |l: String| {
                        if let Some(w) = Weak::upgrade(&w) {
                            w.say(json!({ "log": l }))
                        }
                    }),
                    halt,
                };
                v(serde_json::to_value(r.start(&s)?))
            }
            Call::Probe => r.probe().map(|_| Value::Null),
            Call::Submit {
                req,
                plan,
                dst,
                part,
                lane,
            } => {
                let p = reopen(&dst, &Id::try_from(part)?)?;
                let run = r.submit(*req, &plan, &dst, p, lane)?;
                self.runs.lock().unwrap().insert(id, (run, None));
                Ok(Value::Null)
            }
            Call::Wedge { lane, why } => {
                r.wedge(lane, &why);
                Ok(Value::Null)
            }
            Call::Trim => {
                r.trim();
                Ok(Value::Null)
            }
            Call::Halt | Call::Cancel { .. } => Ok(Value::Null),
        }
    }

    /// The runs' changed states out (an ended one let go of); whether there was a run.
    fn states(&self) -> bool {
        let seen: Vec<(u64, Arc<dyn Run>, Option<RunSt>)> = (self.runs.lock().unwrap().iter())
            .map(|(k, (r, s))| (*k, r.clone(), s.clone()))
            .collect();
        let had = !seen.is_empty();
        for (k, r, was) in seen {
            let st = catch_unwind(AssertUnwindSafe(|| r.state())).unwrap_or_else(|p| {
                RunSt::Failed(format!("the GPU backend panicked: {}", panicked(&*p)))
            });
            if was.as_ref() == Some(&st) {
                continue;
            }
            self.say(json!({ "run": k, "st": st }));
            let mut runs = self.runs.lock().unwrap();
            match st {
                RunSt::Queued | RunSt::Running { .. } => {
                    if let Some(x) = runs.get_mut(&k) {
                        x.1 = Some(st)
                    }
                }
                _ => drop(runs.remove(&k)),
            }
        }
        had
    }

    /// The runs' changed states out ([`W::states`]), the GPU's when it changed (`last`: its state sent last, a
    /// failure's countdown left out), and the idle exit once `idle` passed with no run and no request: counted from
    /// the last run's end or the last answer.
    fn look(&self, last: &mut Option<Value>, idle: Duration) {
        let had = self.states();
        if let Some(r) = &self.r {
            let st = catch_unwind(AssertUnwindSafe(|| r.gpu())).unwrap_or_else(|p| GpuSt::Failed {
                why: format!("the GPU backend panicked: {}", panicked(&*p)),
                step: None,
                retry_in: None,
            });
            let mut key = serde_json::to_value(&st).unwrap_or_default();
            if let Some(f) = key.get_mut("Failed").and_then(Value::as_object_mut) {
                f.remove("retry_in");
            }
            if last.as_ref() != Some(&key) {
                self.say(json!({ "gpu": st }));
                *last = Some(key)
            }
        }
        let gone = {
            let mut a = self.act.lock().unwrap();
            // a run (one that ended in this look too) or a call holds the idle clock back; a trim only the exit
            if had || a.busy > 0 || !self.runs.lock().unwrap().is_empty() {
                a.last = Instant::now()
            } else if !a.leaving && a.trims == 0 && a.last.elapsed() >= idle {
                a.leaving = true
            }
            a.leaving
        };
        // the parent logs the idle end: `bye` says why
        if gone {
            self.say(json!({ "bye": "idle" }));
            crate::cli::quit(0)
        }
    }
}

/// The reserved `<dst>.part` opened again by its path (read + write, no link followed, never made or truncated), while
/// it is the file of identity `id`.
fn reopen(dst: &Path, id: &Id) -> Result<Part, String> {
    let p = media::part::of(dst);
    let mut o = File::options();
    o.read(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW);
    let f = o.open(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    match media::part::id_of(&f) {
        Ok(x) if x == *id => Ok(Part { f, id: *id }),
        Ok(_) => Err(format!("{}: not the file its host reserved", p.display())),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// The worker on `input` (the parent's requests) and `out` (the protocol's writer) over backend `r` (none: every call
/// answers that there are no GPU tools), its self-test child `child` (none: in process), ending after `idle` without
/// work (the process ends then, `cli::quit`). Returns at `input`'s end, its runs cancelled and given up to
/// [`EOF`]: the exit code.
pub fn serve(
    r: Option<Arc<dyn Render>>,
    input: impl Read,
    out: impl Write + Send + 'static,
    idle: Duration,
    child: Option<PathBuf>,
) -> i32 {
    let w = Arc::new(W {
        r,
        out: Mutex::new(Box::new(out)),
        runs: Mutex::default(),
        act: Mutex::new(Act {
            busy: 0,
            trims: 0,
            last: Instant::now(),
            leaving: false,
        }),
        halt: Mutex::default(),
        child,
    });
    let w2 = Arc::downgrade(&w);
    let _ = std::thread::Builder::new()
        .name("x5-worker-look".into())
        .spawn(move || {
            let mut last = None;
            loop {
                std::thread::sleep(LOOK);
                let Some(w) = w2.upgrade() else { return };
                w.look(&mut last, idle)
            }
        });
    let mut input = BufReader::new(input);
    let mut b = vec![];
    loop {
        b.clear();
        match input.read_until(b'\n', &mut b) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        let l = String::from_utf8_lossy(&b);
        let l = l.trim();
        if !l.is_empty() {
            take(&w, l)
        }
    }
    // the parent gone or done: the runs stop (a lane's own cleanup if it is quick), the rest is a crash's
    let runs: Vec<Arc<dyn Run>> = (w.runs.lock().unwrap().values())
        .map(|x| x.0.clone())
        .collect();
    for r in &runs {
        let _ = catch_unwind(AssertUnwindSafe(|| r.cancel()));
    }
    let end = Instant::now() + EOF;
    let open = |r: &Arc<dyn Run>| {
        catch_unwind(AssertUnwindSafe(|| r.state()))
            .is_ok_and(|s| matches!(s, RunSt::Queued | RunSt::Running { .. }))
    };
    while runs.iter().any(open) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20))
    }
    // their last states for a parent still reading (`Remote::end`): cancelled, not a crash's
    w.states();
    0
}

/// Request line `l`: its version checked, a cancel or a halt done at once, every other call on a thread of its own.
fn take(w: &Arc<W>, l: &str) {
    let v: Value = match serde_json::from_str(l) {
        Ok(v @ Value::Object(_)) => v,
        _ => {
            eprintln!("x5desk mcp render-worker: not a request: {l:.200}");
            return;
        }
    };
    let Some(id) = v["id"].as_u64() else {
        eprintln!("x5desk mcp render-worker: a request without an id: {l:.200}");
        return;
    };
    if v["v"] != V {
        return w.answer(
            id,
            Err(format!(
                "protocol version {}: this x5desk's render worker speaks {V}",
                v["v"]
            )),
        );
    }
    let c: Call = match serde_json::from_value(v) {
        Ok(c) => c,
        Err(e) => return w.answer(id, Err(format!("the request: {e}"))),
    };
    let trim = matches!(c, Call::Trim);
    {
        let mut a = w.act.lock().unwrap();
        #[cfg(test)]
        if !trim && LEAVE.swap(false, Relaxed) {
            a.leaving = true
        }
        // the idle exit was decided: the parent asks the next worker
        if a.leaving {
            return;
        }
        if !trim {
            a.last = Instant::now()
        }
        match c {
            Call::Cancel { run } => {
                drop(a);
                let r = w.runs.lock().unwrap().get(&run).map(|x| x.0.clone());
                if let Some(r) = r {
                    let _ = catch_unwind(AssertUnwindSafe(|| r.cancel()));
                }
                return w.answer(id, Ok(Value::Null));
            }
            Call::Halt => {
                drop(a);
                w.halt.lock().unwrap().store(true, Relaxed);
                return w.answer(id, Ok(Value::Null));
            }
            _ if trim => a.trims += 1,
            _ => a.busy += 1,
        }
    }
    let w2 = w.clone();
    let done = move |w: &Arc<W>| {
        let mut a = w.act.lock().unwrap();
        match trim {
            true => a.trims -= 1,
            false => (a.busy, a.last) = (a.busy - 1, Instant::now()),
        }
    };
    let run = move || {
        let r = catch_unwind(AssertUnwindSafe(|| w2.call(id, c)))
            .unwrap_or_else(|p| Err(format!("the GPU backend panicked: {}", panicked(&*p))));
        w2.answer(id, r);
        done(&w2)
    };
    if let Err(e) = std::thread::Builder::new()
        .name("x5-worker-call".into())
        .spawn(run)
    {
        done(w);
        w.answer(id, Err(format!("no thread for it: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::Fake;

    /// A writer the test reads back.
    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);

    impl Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Buf {
        fn lines(&self) -> Vec<Value> {
            String::from_utf8_lossy(&self.0.lock().unwrap())
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }
    }

    /// Every line out has the version; a request of another version is answered with an error naming both, one that
    /// does not parse with why, a call without a backend with `NO_GPU`; the loop returns at the input's end.
    #[test]
    fn versions() {
        let o = Buf::default();
        let input = [
            r#"{"v":2,"id":7,"call":"probe"}"#.to_string(),
            r#"{"v":1,"id":8,"call":"fly"}"#.into(),
            "not json".into(),
            ask(9, "probe", json!({})),
            ask(10, "cancel", json!({ "run": 3 })),
        ]
        .join("\n");
        let code = serve(
            None,
            input.as_bytes(),
            o.clone(),
            Duration::from_secs(60),
            None,
        );
        assert_eq!(code, 0);
        // request 9's answer comes from a thread of its own, maybe after the loop returned
        let end = Instant::now() + Duration::from_secs(5);
        while !o.lines().iter().any(|l| l["id"] == 9) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10))
        }
        let v = o.lines();
        assert!(v.iter().all(|l| l["v"] == V), "{v:?}");
        let by = |id: u64| v.iter().find(|l| l["id"] == id).cloned().unwrap();
        assert_eq!(
            by(7)["err"],
            "protocol version 2: this x5desk's render worker speaks 1"
        );
        assert!(by(8)["err"].as_str().unwrap().starts_with("the request: "));
        assert_eq!(by(9)["err"], NO_GPU);
        assert_eq!(by(10)["ok"], Value::Null);
    }

    /// The submitted `.part` opened again only while it is the file the host reserved: its bytes kept (not truncated);
    /// another file at its name, a link there or none refused, nothing made.
    #[test]
    fn reopens() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-reopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let dst = d.join("a.mp4");
        let mut p = media::part::create(&dst).unwrap();
        p.f.write_all(b"written").unwrap();
        let mut q = reopen(&dst, &p.id).unwrap();
        q.f.write_all(b"!").unwrap();
        assert_eq!(std::fs::read(media::part::of(&dst)).unwrap(), b"!ritten");
        let id = p.id;
        drop((p, q));
        // another file at the name
        std::fs::remove_file(media::part::of(&dst)).unwrap();
        let other = media::part::create(&dst).unwrap();
        let e = reopen(&dst, &id).unwrap_err();
        assert!(e.ends_with("not the file its host reserved"), "{e}");
        drop(other);
        // a link to the file
        std::fs::remove_file(media::part::of(&dst)).unwrap();
        let b = d.join("b.mp4");
        let p = media::part::create(&b).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(media::part::of(&b), media::part::of(&dst)).unwrap();
            assert!(reopen(&dst, &p.id).is_err(), "a link is not followed");
            std::fs::remove_file(media::part::of(&dst)).unwrap();
        }
        assert!(reopen(&dst, &p.id).is_err());
        assert!(!media::part::of(&dst).exists(), "nothing made");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The backend's state goes out once, and again only when it changes.
    #[test]
    fn gpu_once() {
        let o = Buf::default();
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let o2 = o.clone();
        let t = std::thread::spawn(move || {
            let r: Arc<dyn Render> = Arc::new(Fake::Ok);
            serve(Some(r), Pipe(rx, vec![]), o2, Duration::from_secs(60), None)
        });
        // ten looks at least
        std::thread::sleep(LOOK * 10);
        drop(tx);
        assert_eq!(t.join().unwrap(), 0);
        let v = o.lines();
        let gpu: Vec<_> = v.iter().filter(|l| l.get("gpu").is_some()).collect();
        assert_eq!(gpu.len(), 1, "{v:?}");
        assert_eq!(gpu[0]["gpu"], "Off");
    }

    /// A reader the test feeds line by line; its end once the sender is dropped.
    struct Pipe(std::sync::mpsc::Receiver<Vec<u8>>, Vec<u8>);

    impl Read for Pipe {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            if self.1.is_empty() {
                match self.0.recv() {
                    Ok(x) => self.1 = x,
                    Err(_) => return Ok(0),
                }
            }
            let n = b.len().min(self.1.len());
            b[..n].copy_from_slice(&self.1[..n]);
            self.1.drain(..n);
            Ok(n)
        }
    }

    /// Waits up to 5 s for request `id`'s answer in `o`.
    fn answer(o: &Buf, id: u64) -> Value {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(l) = o.lines().into_iter().find(|l| l["id"] == id) {
                return l;
            }
            assert!(Instant::now() < end, "no answer to {id}: {:?}", o.lines());
            std::thread::sleep(Duration::from_millis(10))
        }
    }

    /// A backend call that panics is answered with the panic, as in process: the parent's call never waits for an
    /// answer that does not come.
    #[test]
    fn panics() {
        let o = Buf::default();
        let input = ask(1, "start", json!({ "cubecl": null, "child": false }));
        let r: Arc<dyn Render> = Arc::new(Fake::Ok);
        let code = serve(
            Some(r),
            input.as_bytes(),
            o.clone(),
            Duration::from_secs(60),
            None,
        );
        assert_eq!(code, 0);
        assert_eq!(
            answer(&o, 1)["err"],
            "the GPU backend panicked: the GPU started"
        );
    }

    /// A backend whose runs end done when cancelled (a still, or a faststart rewrite, that finishes as the host ends).
    struct Pub;

    struct PRun(Mutex<RunSt>);

    impl Run for PRun {
        fn state(&self) -> RunSt {
            self.0.lock().unwrap().clone()
        }
        fn cancel(&self) {
            *self.0.lock().unwrap() = RunSt::Done {
                frames: 1,
                secs: 0.1,
                bytes: 7,
                concealed: 0,
                found: None,
            }
        }
    }

    impl Render for Pub {
        fn catalog(&self) -> crate::render::Catalog {
            crate::render::Catalog::default()
        }
        fn check(&self, _: &Req) -> Result<Plan, String> {
            Err("no check".into())
        }
        fn start(&self, _: &Start) -> Result<crate::render::GpuInfo, String> {
            Err("no start".into())
        }
        fn gpu(&self) -> GpuSt {
            GpuSt::Off
        }
        fn selftest(
            &self,
            _: &[crate::render::Adapter],
            _: &dyn Fn(&crate::render::Adapter),
        ) -> Result<crate::render::GpuInfo, (u8, String)> {
            Err((1, "no self-test".into()))
        }
        fn probe(&self) -> Result<(), String> {
            Ok(())
        }
        fn submit(
            &self,
            _: Req,
            _: &Plan,
            _: &Path,
            _: Part,
            _: Lane,
        ) -> Result<Arc<dyn Run>, String> {
            Ok(Arc::new(PRun(Mutex::new(RunSt::Running {
                phase: crate::render::Phase::Finishing,
                done: 1,
                total: 1,
                fps: 1.0,
                eta: 0.0,
                concealed: 0,
                searched: 0,
            }))))
        }
        fn wedge(&self, _: Lane, _: &str) {}
        fn trim(&self) {}
    }

    /// At stdin's end the runs' last states go out after the wait: one that ends done as it is cancelled reads done in
    /// the parent, not as a crash's (the look thread need not come by in between).
    #[test]
    fn last_states() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-last-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let dst = d.join("a.jpg");
        let part = media::part::create(&dst).unwrap();
        let req = Req {
            kind: crate::render::Kind::Still,
            files: vec![d.join("x.insv")],
            want: crate::render::Want::default(),
        };
        let plan = Plan {
            frames: 1,
            secs: 0.1,
            size: [64, 32],
            codec: None,
            ten_bit: false,
            raft: false,
            blur: vec![],
            search: 0,
            mbps: None,
            qp: None,
            tracks: vec![],
            stem: "x_still".into(),
            ext: "jpg",
            bytes: 1000,
            settings: json!({}),
        };
        let args = json!({
            "req": req, "plan": plan, "dst": dst, "part": Wid::from(part.id), "lane": Lane::Still
        });
        let o = Buf::default();
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let o2 = o.clone();
        let t = std::thread::spawn(move || {
            let r: Arc<dyn Render> = Arc::new(Pub);
            serve(Some(r), Pipe(rx, vec![]), o2, Duration::from_secs(60), None)
        });
        tx.send(format!("{}\n", ask(1, "submit", args)).into_bytes())
            .unwrap();
        assert_eq!(answer(&o, 1)["ok"], Value::Null);
        drop(tx);
        assert_eq!(t.join().unwrap(), 0);
        let v = o.lines();
        let last = v.iter().rfind(|l| l["run"] == 1).expect("its states");
        let st: RunSt = serde_json::from_value(last["st"].clone()).unwrap();
        assert!(matches!(st, RunSt::Done { frames: 1, .. }), "{v:?}");
        drop(part);
        std::fs::remove_dir_all(&d).unwrap();
    }
}

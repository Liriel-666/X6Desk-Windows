//! The takeover in process: temp sockets under the temp dir (flock conflicts between separate opens hold in one
//! process too), simulated cameras, mcp's fake render backend for busy renders. Headless hosts as `x5desk mcp` runs
//! them: a front over `Elect`, or a host with its accept loop whose end after a yield comes as its front's would; the
//! window a test-owned camera worker and capture worker on a simulated X5 of its own.

use super::*;
use crate::{
    Tiers,
    config::Source,
    endpoint::Role,
    front::{Elect, Front},
    host::{ACT, CLOSING, LEASE, LEASED, LENT, RETRY, SHUTTING, TOOK, YIELDING},
    render::{Backend, GpuSt, Render},
    server::render::tests::{F, REC, fake, info},
    sim,
};
use cam::{
    album::Cache,
    camera::{Taps, Worker},
    capture, dl,
};
use link::{code, pb};
use prost::Message;
use rmcp::{
    RoleClient, ServerHandler, ServiceExt, model::CallToolRequestParams, service::RunningService,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub(crate) type Cli = RunningService<RoleClient, ()>;

/// A test's dir under the temp dir (named short: its socket fits `sun_path`), with a recording to export; gone when
/// it drops.
pub(crate) struct Dir(pub(crate) PathBuf);

impl Dir {
    pub(crate) fn new(name: &str) -> Dir {
        // tests run at once in one process: two on one dir remove each other's sockets and files
        static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let mut n = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(!n.iter().any(|x| x == name), "another test's dir: {name}");
        n.push(name.into());
        drop(n);
        let d = std::env::temp_dir().join(format!("x5t-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(REC), b"x").unwrap();
        assert!(
            d.join("s").as_os_str().len() < endpoint::SUN,
            "{}",
            d.display()
        );
        Dir(d)
    }

    pub(crate) fn sock(&self) -> PathBuf {
        self.0.join("s")
    }

    /// The hosts' dir: agent folder, log and kept files, a headless host's simulated camera's too.
    pub(crate) fn state(&self) -> PathBuf {
        self.0.join("h")
    }

    pub(crate) fn log(&self) -> String {
        std::fs::read_to_string(self.state().join("mcp.log")).unwrap_or_default()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tiers() -> Option<Source> {
    Some(Source::Fixed(Tiers::parse("read,local,camera").unwrap()))
}

/// A headless host's options: its simulated camera and files in the state dir, the dir's recording readable, fake `f`
/// as its GPU.
fn opts(d: &Dir, f: Option<&Arc<F>>) -> Opts {
    Opts {
        sim: Some(sim::Opts {
            dir: Some(d.state()),
            ..Default::default()
        }),
        tiers: tiers(),
        allow: vec![d.0.clone()],
        backend: Backend {
            render: f.map(|f| f.clone() as Arc<dyn Render>),
        },
        ..Default::default()
    }
}

/// The window's host's options: its files in the state dir (the headless host's: one `mcp-downloads.lock`).
pub(crate) fn wopts(d: &Dir) -> Opts {
    Opts {
        dir: Some(d.state()),
        tiers: tiers(),
        ..Default::default()
    }
}

/// A headless host on the endpoint (as `Elect` hosts) with its accept loop; once it closes (a yield), shut down as its
/// front does.
async fn headless(d: &Dir, f: Option<&Arc<F>>) -> Arc<Host> {
    host_at(d, opts(d, f), true).await
}

/// A headless host with options `o` on the endpoint with its accept loop; `shut`: shut down once it closes.
async fn host_at(d: &Dir, o: Opts, shut: bool) -> Arc<Host> {
    let Role::Host(l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    let h = Host::new(o).await.unwrap();
    std::fs::create_dir_all(h.agent()).unwrap();
    tokio::spawn(front::accept(h.clone(), l, CancellationToken::new()));
    if shut {
        let h2 = h.clone();
        tokio::spawn(async move {
            h2.closed().await;
            h2.shutdown().await
        });
    }
    h
}

pub(crate) async fn client(h: &Arc<Host>) -> Cli {
    let (a, b) = tokio::io::duplex(1 << 20);
    let (r, w) = tokio::io::split(b);
    let hh = h.clone();
    tokio::spawn(async move { hh.serve(r, w, "test", None).await });
    ().serve(a).await.unwrap()
}

/// A call's JSON, or its error's text.
pub(crate) async fn call(c: &Cli, n: &str, a: Value) -> Result<Value, String> {
    let p =
        CallToolRequestParams::new(n.to_string()).with_arguments(a.as_object().unwrap().clone());
    let r = c.call_tool(p).await.unwrap();
    let t = (r.content.first().and_then(|c| c.as_text())).map(|t| t.text.clone());
    match r.is_error {
        Some(true) => Err(t.unwrap_or_default()),
        _ => Ok(r.structured_content.unwrap_or_default()),
    }
}

pub(crate) async fn until(secs: f64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await
    }
    f()
}

fn ask(token: &str, force: bool, want: bool) -> Ask {
    Ask {
        force,
        want_camera: want,
        token: token.into(),
        stop: Arc::default(),
        bound: None,
    }
}

/// [`endpoint::take`] on a blocking thread.
async fn take(p: &Path, a: Ask) -> Take {
    let p = p.to_path_buf();
    tokio::task::spawn_blocking(move || endpoint::take(&p, &a))
        .await
        .unwrap()
}

/// A yield (not forced) written on a connection of its own to the host at `p`: the answer's `result`.
async fn raw_yield(p: &Path) -> Value {
    let p = p.to_path_buf();
    tokio::task::spawn_blocking(move || {
        use std::io::{BufRead, Write};
        let s = net::UnixStream::connect(&p).unwrap();
        let meta = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": { "name": "t", "version": "1" },
        });
        let y = json!({ "force": false, "want_camera": false, "token": "raw", "_meta": meta });
        let m = json!({ "jsonrpc": "2.0", "id": 1, "method": "x5desk/yield", "params": y });
        writeln!(&s, "{m}").unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = std::io::BufReader::new(&s);
        loop {
            let mut l = String::new();
            r.read_line(&mut l).unwrap();
            let v: Value = serde_json::from_str(&l).unwrap();
            if v["id"] == 1 {
                return v["result"].clone();
            }
        }
    })
    .await
    .unwrap()
}

/// An export of the dir's recording: its handle (the fake's run stays unfinished until it is cancelled).
async fn export(c: &Cli, d: &Dir, f: &F) -> String {
    let n = f.runs.lock().unwrap().len();
    let p = d.0.join(REC).display().to_string();
    let v = call(c, "export", json!({ "path": p })).await.unwrap();
    assert!(until(5.0, || f.runs.lock().unwrap().len() > n).await);
    v["job"].as_str().unwrap().into()
}

/// How render job `j` of host `h` ended: state and why.
fn ended(h: &Host, j: &str) -> Option<(String, String)> {
    let jobs = h.sh.jobs.lock().unwrap();
    let r = jobs.r.v.iter().find(|r| r.h == j)?;
    r.end.as_ref().map(|e| (e.state.clone(), e.err.clone()))
}

fn conn(h: &Host) -> Link {
    h.with(|s| s.info.conn)
}

/// Whether simulated camera `s` had its clock set.
fn clocked(s: &sim::Sim) -> bool {
    use pb::Setting::*;
    (s.fake.lock().unwrap().log.iter()).any(|(_, c, b)| {
        *c == code::WRITE_SETTINGS
            && pb::WriteSettings::decode(&b[..]).is_ok_and(|q| {
                [Clock, UtcOffset, Zone]
                    .iter()
                    .any(|t| q.keys.contains(&(*t as i32)))
            })
    })
}

/// The window's camera as its takeover read it last from the worker's reports: what it decided to serve on. The test's
/// own copy ([`Win::conn`]) comes through a thread of the test's, which load holds back.
fn seen(hs: &Hosting) -> Link {
    hs.me.info.lock().unwrap().conn
}

/// Window `w`'s camera on, as the test reads it, and its clock set (the connect sends the clock after it says On).
fn on(w: &Win) -> bool {
    w.conn() == Link::On && clocked(&w.sim)
}

/// x5desk's window as the test plays it: its camera worker and capture worker on a simulated X5 of its own, plugged in
/// for the app and not connected (its auto-connect turned on only after the plug, as when another process held the
/// camera), its queue, its own reports read for its camera's state.
pub(crate) struct Win {
    pub(crate) sim: sim::Sim,
    w: Worker,
    cw: capture::Worker,
    tap: Taps,
    q: dl::Shared,
    auto: Arc<AtomicBool>,
    info: Arc<Mutex<Info>>,
    /// its camera worker's notes (the Camera pane's)
    notes: Arc<Mutex<Vec<String>>>,
}

impl Win {
    pub(crate) async fn new(d: &Dir, auto: bool) -> Win {
        Win::plugged(d, auto, Plug::App).await
    }

    /// A window whose camera is plugged in as `plug` (for the app, a disk, …).
    async fn plugged(d: &Dir, auto: bool, plug: Plug) -> Win {
        Win::with(d, auto, plug, false).await
    }

    /// A window as x5desk's starts one that hosts: its camera plugged in for the app with its auto-connect on, which
    /// its takeover defers (`Tap::defer`).
    async fn deferring(d: &Dir) -> Win {
        Win::with(d, true, Plug::App, true).await
    }

    /// `defer`: its camera worker's plug-in connect deferred, its auto-connect on before the plug.
    async fn with(d: &Dir, auto: bool, plug: Plug, defer: bool) -> Win {
        let sim = sim::Sim::new(&sim::Opts {
            dir: Some(d.0.join("w")),
            ..Default::default()
        })
        .unwrap();
        let tap = Taps::default();
        tap.lock().unwrap().defer = defer;
        let mut cw = capture::Worker::spawn(|| {});
        let crx = std::mem::replace(&mut cw.rx, mpsc::channel().1);
        std::thread::spawn(move || for _ in crx {});
        let (q, a) = (dl::Shared::default(), Arc::new(AtomicBool::new(defer)));
        let mut w = Worker::spawn(
            sim.connect(),
            q.clone(),
            Cache::at(None),
            a.clone(),
            false,
            tap.clone(),
            || {},
        );
        let (info, notes) = (Arc::new(Mutex::new(Info::default())), Arc::default());
        let rx = std::mem::replace(&mut w.rx, mpsc::channel().1);
        let (i2, n2): (_, Arc<Mutex<Vec<String>>>) = (info.clone(), Arc::clone(&notes));
        std::thread::spawn(move || {
            for u in rx {
                match u {
                    Up::Info(i) => *i2.lock().unwrap() = i,
                    Up::Note(n, _) => n2.lock().unwrap().push(n),
                    _ => {}
                }
            }
        });
        let _ = w.tx.send(Cmd::Plug(plug));
        let x = Win {
            sim,
            w,
            cw,
            tap,
            q,
            auto: a,
            info,
            notes,
        };
        assert!(until(5.0, || x.info.lock().unwrap().plug == Some(plug)).await);
        x.auto.store(auto, Relaxed);
        x
    }

    pub(crate) fn attach(&self) -> Attach {
        Attach {
            cam: self.w.tx.clone(),
            cap: self.cw.tx.clone(),
            tap: self.tap.clone(),
            queue: dl::Ro::new(&self.q),
            auto: self.auto.clone(),
            sim: true,
            uses: Arc::new(|| false),
            encoding: Arc::new(|| None),
            shown: Arc::default(),
            player: None,
        }
    }

    pub(crate) fn conn(&self) -> Link {
        self.info.lock().unwrap().conn
    }

    fn deferred(&self) -> bool {
        self.tap.lock().unwrap().defer
    }

    /// Its Camera pane's notes of a connect refused because another process holds the camera.
    fn refusals(&self) -> usize {
        (self.notes.lock().unwrap().iter())
            .filter(|n| n.contains("could not open interface"))
            .count()
    }

    /// Sessions its simulated camera opened (`camera.log`).
    fn sessions(&self) -> usize {
        let l = std::fs::read_to_string(self.sim.dir.join(sim::CAMLOG)).unwrap_or_default();
        l.lines().filter(|l| l.ends_with(" connected")).count()
    }
}

/// Hosting for the window `w` at the dir's endpoint.
fn start(d: &Dir, w: &Win) -> Hosting {
    Hosting::start(wopts(d), w.attach(), d.sock()).unwrap()
}

/// Ends `hs` with `bound` off the runtime's threads: whether it came within it, and how long it took (within 10 s past
/// the bound, or the test fails instead of hanging).
pub(crate) async fn end(hs: Hosting, bound: Duration) -> (bool, Duration) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let t = Instant::now();
        let r = hs.end_blocking(bound);
        let _ = tx.send((r, t.elapsed()));
    });
    tokio::task::spawn_blocking(move || rx.recv_timeout(bound + Duration::from_secs(10)))
        .await
        .unwrap()
        .expect("end_blocking returned within 10 s past its bound")
}

/// A bound for an end that a test only needs to finish (not [`END`]'s: `end_blocking` keeps that, done or not): under
/// load an end with nothing to wait for (`yield_stuck`'s) once missed END, in a run whose fake renders went 3 to 8
/// times slow.
const ENDS: Duration = Duration::from_secs(30);

/// A front's client on 2025-11-25 (it initializes once), by its lines.
struct Stdio {
    tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    n: u64,
}

impl Stdio {
    fn send(&self, v: Value) {
        let mut b = serde_json::to_vec(&v).unwrap();
        b.push(b'\n');
        self.tx.send(b).unwrap()
    }

    /// The next line within `secs`.
    async fn next(&self, secs: f64) -> Option<Value> {
        let r = tokio::task::block_in_place(|| self.rx.recv_timeout(Duration::from_secs_f64(secs)));
        r.ok().map(|b| serde_json::from_slice(&b).unwrap())
    }

    /// Request `method` sent: its answer within `secs`, the lines before it kept in `notes`.
    async fn ask(&mut self, method: &str, params: Value, notes: &mut Vec<Value>) -> Value {
        self.n += 1;
        let id = self.n;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let v = self.next(30.0).await.expect("an answer");
            if v["id"] == id {
                return v;
            }
            notes.push(v)
        }
    }

    /// `status` through the front, called again while it answers "host ended" (a switch).
    async fn status(&mut self, notes: &mut Vec<Value>) -> Value {
        for _ in 0..50 {
            let v = self
                .ask(
                    "tools/call",
                    json!({ "name": "status", "arguments": {} }),
                    notes,
                )
                .await;
            if v["error"]["code"] != -32603 {
                return v["result"]["structuredContent"].clone();
            }
            tokio::time::sleep(Duration::from_millis(200)).await
        }
        panic!("no status")
    }
}

/// A front over `Elect` (`x5desk mcp` with options `o` at the dir's endpoint) and its 2025-11-25 client, initialized.
async fn front(d: &Dir, o: Opts) -> (Stdio, CancellationToken, JoinHandle<Result<(), String>>) {
    let (tx, mut irx) = tokio::sync::mpsc::unbounded_channel();
    let (otx, rx) = std::sync::mpsc::channel();
    let stop = CancellationToken::new();
    let (s2, p) = (stop.clone(), d.sock());
    let t = tokio::spawn(async move {
        let mut f = Front::new(Elect::new(o, Some(p)), None);
        let r = f.run(&mut irx, &otx, &s2).await;
        f.end().await;
        r
    });
    let mut c = Stdio { tx, rx, n: 0 };
    let init = json!({
        "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" },
    });
    let r = c.ask("initialize", init, &mut vec![]).await;
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25", "{r}");
    c.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    (c, stop, t)
}

/// The window takes over from a front's headless host: the host yields, its front shuts it down (the GPU's idle memory
/// freed once), elects again and proxies to the window, replaying its client's handshake; the client hears
/// `tools/list_changed` after the replay and keeps working, now against the window's host. The window's end hands back:
/// its socket gone, the front hosts headless again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn takes_over() {
    let d = Dir::new("over");
    let f = fake();
    let (mut c, stop, ft) = front(&d, opts(&d, Some(&f))).await;
    let mut notes = vec![];
    let st = c.status(&mut notes).await;
    assert_eq!(st["host"]["kind"], "headless", "{st}");
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let t = Instant::now();
    assert!(
        until(30.0, || matches!(hs.state(), HostSt::Hosting { .. })).await,
        "{:?}",
        hs.state()
    );
    // the client's next lines: the list's change after the replay
    let heard = |n: &[Value]| {
        n.iter()
            .any(|v| v["method"] == "notifications/tools/list_changed")
    };
    while !heard(&notes) && t.elapsed() < Duration::from_secs(30) {
        if let Some(v) = c.next(1.0).await {
            notes.push(v)
        }
    }
    assert!(heard(&notes), "{notes:?}");
    let st = c.status(&mut notes).await;
    assert_eq!(st["host"]["kind"], "window", "{st}");
    assert!(until(5.0, || f.trims.load(SeqCst) == 1).await, "trimmed");
    assert_eq!(w.conn(), Link::Off, "its auto-connect off: no connect");
    // the window's own connection: a 2026-07-28 job_list answered, whatever the tiers
    let s = hs.local().expect("a connection of the window's own");
    let a = tokio::task::spawn_blocking(move || {
        use std::io::{BufRead, Write};
        let meta = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": { "name": "x5desk window", "version": "1" },
        });
        let p = json!({ "name": "job_list", "arguments": {}, "_meta": meta });
        let m = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": p });
        writeln!(&s, "{m}").unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut l = String::new();
        std::io::BufReader::new(&s).read_line(&mut l).unwrap();
        (serde_json::from_str::<Value>(&l).unwrap(), s)
    });
    let (a, _s) = a.await.unwrap();
    assert!(a["result"]["structuredContent"]["jobs"].is_array(), "{a}");
    assert!(
        until(5.0, || matches!(hs.state(), HostSt::Hosting { clients: 1 })).await,
        "the front, not the window's own: {:?}",
        hs.state()
    );
    let log = d.log();
    assert!(log.contains("yields to x5desk's window"), "{log}");
    let (done, took) = end(hs, END).await;
    assert!(done, "{took:?}");
    // the front's host gone, it hosts headless again
    let st = c.status(&mut notes).await;
    assert_eq!(st["host"]["kind"], "headless", "{st}");
    stop.cancel();
    assert_eq!(ft.await.unwrap(), Ok(()));
    assert!(!d.sock().exists(), "the front's host removed its socket");
    assert_eq!(
        f.trims.load(SeqCst),
        1,
        "once: none at an end without a yield"
    );
}

/// A front over `Elect` that may start its process again (`x5desk mcp`'s, `Elect::restarts`): the window takes over
/// from its headless host. With a GPU device held in process (the backend's `held`) the front ends for its process to
/// start again (`Front::again`, its client's handshake kept), electing nothing and trimming nothing (the device goes
/// with the process); without one it proxies to the window and trims as before. A start again that fails (`cli`
/// goes on in process with `Elect::trims`): the front resumed with the handshake proxies to the window and trims once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restarts() {
    for held in [true, false] {
        let d = Dir::new(if held { "again" } else { "again0" });
        let f = fake();
        f.held.store(held, SeqCst);
        let (tx, mut irx) = tokio::sync::mpsc::unbounded_channel();
        let (otx, rx) = std::sync::mpsc::channel();
        let stop = CancellationToken::new();
        let (s2, p, o) = (stop.clone(), d.sock(), opts(&d, Some(&f)));
        let ft = tokio::spawn(async move {
            let mut f = Front::new(Elect::new(o, Some(p)).restarts(true), None);
            let r = f.run(&mut irx, &otx, &s2).await;
            f.end().await;
            (r, f.again, f.handshake(), irx)
        });
        let mut c = Stdio { tx, rx, n: 0 };
        let init = json!({
            "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" },
        });
        let r = c.ask("initialize", init.clone(), &mut vec![]).await;
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25", "{r}");
        c.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        let mut notes = vec![];
        assert_eq!(c.status(&mut notes).await["host"]["kind"], "headless");
        let w = Win::new(&d, false).await;
        let hs = start(&d, &w);
        assert!(
            until(30.0, || matches!(hs.state(), HostSt::Hosting { .. })).await,
            "{:?}",
            hs.state()
        );
        match held {
            true => {
                let (r, again, (i, n), mut irx) = tokio::time::timeout(Duration::from_secs(10), ft)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(r, Ok(()));
                assert!(again, "ended to start its process again");
                assert_eq!(
                    i.as_ref().map(|i| i["params"].clone()),
                    Some(init),
                    "its client's handshake kept"
                );
                assert_eq!(
                    f.trims.load(SeqCst),
                    0,
                    "no trim: the device goes with the process"
                );
                assert!(
                    matches!(hs.state(), HostSt::Hosting { clients: 0 }),
                    "no proxy: {:?}",
                    hs.state()
                );
                // its exec failed: the process goes on, resumed with the handshake, and trims after its election
                let (otx, rx) = std::sync::mpsc::channel();
                let (s2, p, o) = (stop.clone(), d.sock(), opts(&d, Some(&f)));
                let ft = tokio::spawn(async move {
                    let at = Elect::new(o, Some(p)).trims(true);
                    let mut g = Front::resumed(at, None, i, n);
                    let r = g.run(&mut irx, &otx, &s2).await;
                    g.end().await;
                    r
                });
                let mut c = Stdio { rx, ..c };
                notes.clear();
                assert_eq!(c.status(&mut notes).await["host"]["kind"], "window");
                assert!(
                    notes
                        .iter()
                        .any(|v| v["method"] == "notifications/tools/list_changed"),
                    "{notes:?}"
                );
                assert!(
                    until(5.0, || f.trims.load(SeqCst) == 1).await,
                    "trimmed after its election"
                );
                stop.cancel();
                assert_eq!(ft.await.unwrap(), Ok(()));
            }
            false => {
                assert_eq!(c.status(&mut notes).await["host"]["kind"], "window");
                assert!(until(5.0, || f.trims.load(SeqCst) == 1).await, "trimmed");
                stop.cancel();
                let (r, again, _, _) = ft.await.unwrap();
                assert_eq!((r, again), (Ok(()), false));
            }
        }
        let (done, took) = end(hs, END).await;
        assert!(done, "{took:?}");
    }
}

/// A yield an agent sends through a front's stdio is answered there (-32601) and never reaches the host, which keeps
/// hosting (that the front drops such a notification too, `front::tests::own_methods` shows).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_yield() {
    let d = Dir::new("stdio");
    let (mut c, stop, ft) = front(&d, opts(&d, None)).await;
    let mut notes = vec![];
    let y = json!({ "force": true, "want_camera": true, "token": "agent" });
    c.send(json!({ "jsonrpc": "2.0", "method": "x5desk/yield", "params": y }));
    let r = c.ask("x5desk/yield", y, &mut notes).await;
    assert_eq!(r["error"]["code"], -32601, "{r}");
    assert!(notes.is_empty(), "{notes:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let st = c.status(&mut notes).await;
    assert_eq!(st["host"]["kind"], "headless", "{st}");
    let log = d.log();
    assert!(!log.contains("yields to"), "{log}");
    stop.cancel();
    assert_eq!(ft.await.unwrap(), Ok(()));
}

/// A host busy with a render: the window's wait (the camera kept: it does not want it) refuses new renders and
/// recordings; another window's ask is refused; `force` cancels the render ("x5desk's window took over") and the host
/// yields.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn busy() {
    let d = Dir::new("busy");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    let j = export(&c, &d, &f).await;
    let Take::Busy(b) = take(&d.sock(), ask("a", false, false)).await else {
        panic!("busy")
    };
    assert_eq!(
        (b.renders.len(), b.renders[0].0.as_str(), b.lent, b.retry),
        (1, j.as_str(), false, RETRY),
        "{b:?}"
    );
    assert_eq!(conn(&h), Link::On, "kept");
    let p = d.0.join(REC).display().to_string();
    for (n, a) in [
        ("export", json!({ "path": p })),
        ("render_still", json!({ "path": p })),
        ("capture_record", json!({ "action": "start" })),
    ] {
        let e = call(&c, n, a).await.unwrap_err();
        assert!(e.contains(LEASED), "{n}: {e}");
    }
    let v = call(&c, "camera_connect", json!({})).await.unwrap();
    assert_eq!(v["note"], "connected already", "{v}");
    let t = take(&d.sock(), ask("b", false, true)).await;
    assert!(
        matches!(&t, Take::Refused { why } if why == "another window is taking over"),
        "{t:?}"
    );
    assert!(ended(&h, &j).is_none() && !h.yielded(), "no ask cancels");
    let t = take(&d.sock(), ask("a", true, false)).await;
    assert!(matches!(t, Take::Bound(..)), "{t:?}");
    assert!(h.yielded() && f.run(0).stop.load(SeqCst));
    assert!(until(5.0, || ended(&h, &j).is_some()).await);
    assert_eq!(
        ended(&h, &j),
        Some(("cancelled".to_string(), TOOK.to_string()))
    );
    drop(t);
    h.shutdown().await;
}

/// A busy host lends a window that wants it the camera: its session closed, camera calls refused, new renders too;
/// the wait lapses without an ask: the camera this host's again, connected again without the clock.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lends() {
    let d = Dir::new("lend");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    export(&c, &d, &f).await;
    let Take::Busy(b) = take(&d.sock(), ask("a", false, true)).await else {
        panic!("busy")
    };
    // the wait counts from the answer
    let t = Instant::now();
    assert!(b.lent, "{b:?}");
    assert_eq!(conn(&h), Link::Off, "its session closed before the answer");
    for (n, a) in [
        ("camera_connect", json!({})),
        ("capture_mode", json!({ "mode": "Video" })),
        ("camera_release", json!({})),
    ] {
        let e = call(&c, n, a).await.unwrap_err();
        assert!(e.contains(LENT), "{n}: {e}");
    }
    let e = call(&c, "export", json!({ "path": d.0.join(REC) }))
        .await
        .unwrap_err();
    assert!(e.contains(LEASED), "{e}");
    assert!(
        until(10.0, || conn(&h) == Link::On).await,
        "connected again"
    );
    let early = LEASE - Duration::from_millis(100);
    assert!(
        t.elapsed() >= early,
        "not before the wait lapsed: {:?}",
        t.elapsed()
    );
    assert!(h.sh.lease.lock().unwrap().is_none(), "ended");
    assert!(!clocked(h.sim().unwrap()), "no clock");
    let log = d.log();
    assert!(log.contains("lent the camera to x5desk's window"), "{log}");
    assert!(
        log.contains("no longer waits to take over: the camera is this host's again"),
        "{log}"
    );
    let v = call(&c, "camera_connect", json!({})).await.unwrap();
    assert_eq!(v["note"], "connected already", "{v}");
    h.shutdown().await;
}

/// A host recording: busy, the camera kept though the window wants it; once the recording stopped, it yields.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recording() {
    let d = Dir::new("rec");
    let h = headless(&d, None).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    call(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" }))
        .await
        .unwrap();
    call(&c, "capture_record", json!({ "action": "start" }))
        .await
        .unwrap();
    let Take::Busy(b) = take(&d.sock(), ask("a", false, true)).await else {
        panic!("busy")
    };
    assert!(b.recording.is_some() && !b.lent, "{b:?}");
    assert_eq!(conn(&h), Link::On);
    call(&c, "capture_record", json!({ "action": "stop" }))
        .await
        .unwrap();
    let t = take(&d.sock(), ask("a", false, true)).await;
    assert!(matches!(t, Take::Bound(..)), "{t:?}");
    h.shutdown().await;
}

/// A timed recording the camera has not begun yet (it begins once the test lets it, past the start's 5 s wait): busy,
/// its busy answer's `until_s` all its seconds (they count from the camera's begin; from `host::LATE` past the start
/// fewer); stopped meanwhile, it stops once the camera begins, and the host yields.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn timed_unbegun() {
    let d = Dir::new("tub");
    let h = headless(&d, None).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    call(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" }))
        .await
        .unwrap();
    let cam = &h.sim().unwrap().fake;
    {
        let mut g = cam.lock().unwrap();
        let k = g.capture.as_mut().unwrap();
        // held, not timed: under load the busy answer came 8 s after the start, the camera begun by then
        (k.lag, k.held) = (Some(Duration::ZERO), true);
    }
    let r = call(
        &c,
        "capture_record",
        json!({ "action": "start", "seconds": 120 }),
    )
    .await
    .unwrap();
    assert_eq!(r["capturing"], false, "{r}");
    let Take::Busy(b) = take(&d.sock(), ask("a", false, false)).await else {
        panic!("busy")
    };
    let (since, left) = b.recording.expect("recording");
    let left = left.expect("timed");
    // `since` counts from the start's ask, the bound from its answer (later): within LATE of the ask all its seconds
    let late = crate::host::LATE.as_secs_f64();
    if since < late - 0.5 {
        assert_eq!(left, 120.0, "{b:?}");
    } else {
        assert!(left <= 120.0 && left >= 120.0 + late - since - 0.5, "{b:?}");
    }
    call(&c, "capture_record", json!({ "action": "stop" }))
        .await
        .unwrap();
    {
        let mut g = cam.lock().unwrap();
        let k = g.capture.as_mut().unwrap();
        (k.lag, k.held) = (None, false);
    }
    assert!(until(20.0, || h.with(|s| s.rec.is_none())).await);
    let t = take(&d.sock(), ask("a", false, false)).await;
    assert!(matches!(t, Take::Bound(..)), "{t:?}");
    h.shutdown().await;
}

/// A host attached to x5desk's window refuses a yield: "x5desk's window already hosts".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn window_refuses() {
    let d = Dir::new("win");
    let w = Win::new(&d, false).await;
    let h = Host::attach(wopts(&d), w.attach()).await.unwrap();
    let Role::Host(l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    tokio::spawn(front::accept(h.clone(), l, CancellationToken::new()));
    let t = take(&d.sock(), ask("b", true, true)).await;
    assert!(
        matches!(&t, Take::Refused { why } if why == "x5desk's window already hosts"),
        "{t:?}"
    );
    assert!(!h.yielded() && !h.is_closed());
    // its end begun (the window closes): every call refused
    let c = client(&h).await;
    h.sh.yielding.store(true, SeqCst);
    let e = call(&c, "status", json!({})).await.unwrap_err();
    assert!(e.contains(CLOSING), "{e}");
    h.shutdown().await;
}

/// A host attached to x5desk's window whose camera is on knows it so from its attach's return, before its pump reads
/// the window's reports: its first call is no "not connected" (an agent's capture right after a host attached was
/// refused so under load).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attach_sees_camera() {
    let d = Dir::new("attseen");
    let w = Win::new(&d, false).await;
    let h = Host::attach(wopts(&d), w.attach()).await.unwrap();
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    drop(c);
    h.shutdown().await;
    assert!(until(10.0, || w.conn() == Link::On).await, "{:?}", w.conn());
    for _ in 0..5 {
        let h = Host::attach(wopts(&d), w.attach()).await.unwrap();
        let conn = h.sh.st.lock().unwrap().info.conn;
        assert_eq!(conn, Link::On);
        h.shutdown().await;
    }
}

/// An rmcp server without the yield (an older x5desk mcp) answers METHOD_NOT_FOUND: [`Take::Old`].
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn older() {
    struct Old;
    impl ServerHandler for Old {}
    let d = Dir::new("old");
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    tokio::spawn(async move {
        while let Ok((r, w)) = l.accept().await {
            tokio::spawn(async move {
                if let Ok(s) = Old.serve((r, w)).await {
                    let _ = s.waiting().await;
                }
            });
        }
    });
    let t = take(&d.sock(), ask("a", false, false)).await;
    assert!(matches!(t, Take::Old), "{t:?}");
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let old = || hs.state() == HostSt::Client { why: OLD.into() };
    assert!(until(10.0, old).await, "{:?}", hs.state());
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// A host whose listener and connection go before an answer (its start failed after it bound) is stale: the window
/// elects again under the lock and binds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale() {
    let d = Dir::new("stale");
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    tokio::spawn(async move {
        let (r, w) = l.accept().await.unwrap();
        let mut s = String::new();
        BufReader::new(r).read_line(&mut s).await.unwrap();
        drop(l);
        drop(w)
    });
    let t = take(&d.sock(), ask("a", false, false)).await;
    assert!(matches!(t, Take::Bound(..)), "{t:?}");
    assert!(d.sock().exists());
    // its drop with no child between its fork and its exec holding the lock's copy (`remote::FORKS`)
    drop(t);
    assert!(!d.sock().exists(), "removed with its listener");
}

/// The takeover says it binds before it does ([`Ask::bound`]), not the takeover's task at its next turn: whenever the
/// window's socket is there, so is the flag (its other threads write nothing to a socket nobody reads yet).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bound_first() {
    let d = Dir::new("bfirst");
    let b = Arc::new(AtomicBool::new(false));
    let fin = Arc::new(AtomicBool::new(false));
    let (p, b2, f2) = (d.sock(), b.clone(), fin.clone());
    // the flag as read once the socket is there; none if the takeover returned without one
    let seen = std::thread::spawn(move || {
        loop {
            let f = f2.load(SeqCst);
            if p.exists() {
                return Some(b2.load(SeqCst));
            }
            if f {
                return None;
            }
            std::hint::spin_loop()
        }
    });
    let a = Ask {
        bound: Some(b.clone()),
        ..ask("a", false, false)
    };
    let t = take(&d.sock(), a).await;
    fin.store(true, SeqCst);
    assert!(matches!(t, Take::Bound(..)), "{t:?}");
    assert_eq!(seen.join().unwrap(), Some(true));
}

/// A slow answer: the window lets go of the election's lock after `HOLD`, so another elector is not stalled longer;
/// it takes the lock again once the host yields, and binds once the host's socket refuses connections. The yield is a
/// 2026-07-28 request with the window's arguments.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn slow_answer() {
    let d = Dir::new("slow");
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let host = tokio::spawn(async move {
        let (r, mut w) = l.accept().await.unwrap();
        let mut s = String::new();
        BufReader::new(r).read_line(&mut s).await.unwrap();
        tokio::time::sleep(endpoint::HOLD * 2).await;
        let a = r#"{"jsonrpc":"2.0","id":1,"result":{"state":"yielding","stops":{"downloads":0,"camera":false}}}"#;
        w.write_all(format!("{a}\n").as_bytes()).await.unwrap();
        let _ = tx.send(());
        tokio::time::sleep(Duration::from_millis(500)).await;
        // its listener first, then its connections, as a host's end
        drop(l);
        drop(w);
        s
    });
    let p = d.sock();
    let t0 = Instant::now();
    let w = tokio::spawn(async move { take(&p, ask("a", false, true)).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = Instant::now();
    let Role::Proxy(..) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("a proxy of the host")
    };
    let e = t.elapsed();
    assert!(
        e >= Duration::from_millis(300)
            && t0.elapsed() < endpoint::HOLD * 2 - Duration::from_millis(200),
        "waited for the lock while the window held it, not longer than {:?}: {e:?}",
        endpoint::HOLD
    );
    // an elector just after the answer waits for the lock the window took again, and finds the window
    rx.await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let p = d.sock();
    // its connection kept open (its output held) until accepted: a peer gone first fails the accept
    let late = tokio::spawn(async move { endpoint::elect(&p).await });
    let r = w.await.unwrap();
    let Take::Bound(mut l, _) = r else {
        panic!("{r:?}")
    };
    let got = tokio::time::timeout(Duration::from_secs(3), l.accept()).await;
    assert!(
        matches!(got, Ok(Ok(_))),
        "the late elector connected to the window: {:?}",
        got.map(|r| r.map(|_| ()))
    );
    assert!(
        matches!(late.await.unwrap(), Ok(Role::Proxy(..))),
        "a proxy"
    );
    let v: Value = serde_json::from_str(&host.await.unwrap()).unwrap();
    assert_eq!(
        (&v["method"], &v["id"], &v["params"]["force"]),
        (&json!("x5desk/yield"), &json!(1), &json!(false))
    );
    assert_eq!(
        (&v["params"]["want_camera"], &v["params"]["token"]),
        (&json!(true), &json!("a"))
    );
    let m = &v["params"]["_meta"];
    assert_eq!(m["io.modelcontextprotocol/protocolVersion"], "2026-07-28");
    assert_eq!(
        m["io.modelcontextprotocol/clientInfo"]["name"],
        "x5desk window"
    );
}

/// The window's end while its takeover waits for the election's lock (another holds it) returns within its bound,
/// and the takeover is given up: no socket bound once the lock is free.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn end_while_locked() {
    let d = Dir::new("lockd");
    let l = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(d.0.join("s.lock"))
        .unwrap();
    l.lock().unwrap();
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(hs.state(), HostSt::Starting);
    let (done, took) = end(hs, Duration::from_secs(1)).await;
    assert!(done && took < Duration::from_millis(1500), "{took:?}");
    drop(l);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!d.sock().exists(), "the takeover gave up");
}

/// A host that never answers: the window stays a client (the reason said) and asks again later. Its end begun
/// (`end_async`) and then waited for comes within the bound.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn silent() {
    let d = Dir::new("silent");
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    tokio::spawn(async move {
        let mut kept = vec![];
        while let Ok(c) = l.accept().await {
            n2.fetch_add(1, SeqCst);
            kept.push(c)
        }
    });
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let st = || hs.state();
    assert!(
        until(ANSWER.as_secs_f64() + 3.0, || matches!(
            st(),
            HostSt::Client { why } if why.contains("did not answer")
        ))
        .await,
        "{:?}",
        st()
    );
    assert!(
        until(AGAIN.as_secs_f64() + 2.0, || n.load(SeqCst) >= 2).await,
        "asked again"
    );
    // begun without a wait, then waited for
    hs.end_async();
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// A busy host lends the window the camera at its first ask: its session closed, the window's own connect then (with
/// the clock); asked again with the same token, its wait lasts; "Take over now" cancels the render ("x5desk's window
/// took over") and the window hosts (its Disconnect meanwhile standing), its agents' tools on its camera.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lent_then_now() {
    let d = Dir::new("now");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    let j = export(&c, &d, &f).await;
    let w = Win::new(&d, true).await;
    assert_eq!(w.conn(), Link::Off);
    let hs = start(&d, &w);
    let lent = || matches!(hs.state(), HostSt::Waiting { busy } if busy.lent);
    assert!(until(10.0, lent).await, "{:?}", hs.state());
    assert_eq!(conn(&h), Link::Off, "lent");
    assert!(
        until(10.0, || w.conn() == Link::On).await,
        "the window connected"
    );
    assert!(until(5.0, || clocked(&w.sim)).await, "with the clock");
    let e = call(&c, "camera_connect", json!({})).await.unwrap_err();
    assert!(e.contains(LENT), "{e}");
    // lent at the first ask (the window's camera read before it)
    let log = d.log();
    let at = log.find("lent the camera").expect("lent");
    assert!(
        log.find("endpoint 2 connected").is_none_or(|i| i > at),
        "{log}"
    );
    // asked again with the same token, its wait lasts: still lent once the window's asks carried it a whole wait's
    // length past the end it had here
    let first = h.sh.leased().expect("a wait");
    let (tok, past) = (first.token, first.until + LEASE);
    let till = || h.sh.lease.lock().unwrap().as_ref().map(|l| l.until);
    assert!(
        until(30.0, || till().is_none_or(|u| u >= past)).await,
        "{:?}",
        hs.state()
    );
    assert!(lent(), "{:?}", hs.state());
    assert_eq!(conn(&h), Link::Off, "still lent");
    let e = call(&c, "camera_connect", json!({})).await.unwrap_err();
    assert!(e.contains(LENT), "{e}");
    assert_eq!(h.sh.leased().map(|l| l.token), Some(tok));
    let log = d.log();
    assert_eq!(
        log.matches("window waits to take over once").count(),
        1,
        "{log}"
    );
    assert!(!log.contains("no longer waits"), "{log}");
    // the window's Disconnect meanwhile stands once it hosts
    w.w.tx.send(Cmd::Disconnect).unwrap();
    assert!(until(5.0, || w.conn() == Link::Off).await);
    hs.take_now();
    assert!(
        until(30.0, || matches!(hs.state(), HostSt::Hosting { .. })).await,
        "{:?}",
        hs.state()
    );
    assert_eq!(
        ended(&h, &j),
        Some(("cancelled".to_string(), TOOK.to_string()))
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(w.conn(), Link::Off, "no connect after a lend's");
    w.w.tx.send(Cmd::Connect { clock: true }).unwrap();
    assert!(until(10.0, || w.conn() == Link::On).await);
    let s = tokio::net::UnixStream::connect(d.sock()).await.unwrap();
    let a = ().serve(s).await.unwrap();
    // its host has the camera from the worker's reports on a thread of its own: On a moment after the test's copy
    let mut st = Value::Null;
    for _ in 0..50 {
        st = call(&a, "status", json!({})).await.unwrap();
        if st["camera"]["connection"] == "on" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await
    }
    assert_eq!(
        (&st["host"]["kind"], &st["camera"]["connection"]),
        (&json!("window"), &json!("on")),
        "{st}"
    );
    drop(a);
    let (done, took) = end(hs, END).await;
    assert!(done, "{took:?}");
    assert!(!d.sock().exists(), "the socket handed back");
}

/// A host that yields to a window (a raw yield, no `force`) answers first, while a camera write is still in flight,
/// with what stops (its download, its session); every call refused from then on before Pause and the tier gate; its
/// serving ends once the write is done.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn yielding_refuses() {
    let d = Dir::new("ylds");
    let so = sim::Opts {
        dir: Some(d.state()),
        rate: 50_000,
        ..Default::default()
    };
    let o = Opts {
        sim: Some(so),
        ..opts(&d, None)
    };
    let h = host_at(&d, o, true).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    let l = call(&c, "album_list", json!({ "limit": 500 }))
        .await
        .unwrap();
    let v = "VID_20260116_152935_00_603.insv";
    let k = (l["items"].as_array().unwrap().iter())
        .find(|i| i["files"].as_array().unwrap().iter().any(|x| x == v))
        .unwrap_or_else(|| panic!("no {v}: {l}"))["key"]
        .clone();
    call(&c, "album_download", json!({ "keys": [k] }))
        .await
        .unwrap();
    let g = h.sh.act.lock().await;
    let t = Instant::now();
    let a = raw_yield(&d.sock()).await;
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    assert_eq!(a["state"], "yielding", "{a}");
    assert!(
        a["stops"]["downloads"].as_u64() >= Some(1) && a["stops"]["camera"] == true,
        "{a}"
    );
    // `camera_delete`: its tier is not enabled
    for (n, x) in [
        ("status", json!({})),
        ("camera_delete", json!({ "keys": [] })),
    ] {
        let e = call(&c, n, x).await.unwrap_err();
        assert!(e.contains(YIELDING), "{n}: {e}");
    }
    h.pause(true);
    let e = call(&c, "album_list", json!({})).await.unwrap_err();
    assert!(e.contains(YIELDING), "{e}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!h.is_closed(), "its serving ends after the camera write");
    drop(g);
    assert!(until(5.0, || h.is_closed()).await);
}

/// Once the window hosts without a lend before, its own connect goes (the clock set) when its auto-connect is on and
/// the camera plugged in for the app: the headless host had the camera's session, and set no clock. The window's end
/// refuses calls at once (CLOSING), before its host's serving ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bound_connects() {
    let d = Dir::new("bconn");
    let h = headless(&d, None).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    let w = Win::new(&d, true).await;
    assert_eq!(w.conn(), Link::Off);
    let hs = start(&d, &w);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(30.0, hosting).await, "{:?}", hs.state());
    assert!(
        until(10.0, || w.conn() == Link::On).await,
        "the window connected"
    );
    assert!(until(5.0, || clocked(&w.sim)).await, "with the clock");
    assert!(!clocked(h.sim().unwrap()), "the headless host set none");
    let wh = hs.host().expect("the window's host");
    let s = tokio::net::UnixStream::connect(d.sock()).await.unwrap();
    let a = ().serve(s).await.unwrap();
    call(&a, "status", json!({})).await.unwrap();
    hs.end_async();
    assert!(wh.yielded(), "calls refused from the end's start");
    assert_eq!(hs.state(), HostSt::Ending, "not hosting once the end began");
    // refused, or its serving ended already
    let p = CallToolRequestParams::new("status").with_arguments(Default::default());
    if let Ok(r) = a.call_tool(p).await {
        let t = (r.content.first().and_then(|c| c.as_text())).map(|t| t.text.clone());
        assert!(
            r.is_error == Some(true) && t.as_deref().is_some_and(|t| t.contains(CLOSING)),
            "{t:?}"
        );
    }
    drop(a);
    let (done, took) = end(hs, END).await;
    assert!(done, "{took:?}");
}

/// A busy host keeps the camera from a window that does not want it (its auto-connect off), however often it asks.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn kept() {
    let d = Dir::new("kept");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    export(&c, &d, &f).await;
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let waits = || matches!(hs.state(), HostSt::Waiting { .. });
    assert!(until(10.0, waits).await, "{:?}", hs.state());
    tokio::time::sleep(RETRY * 3).await;
    assert!(
        matches!(hs.state(), HostSt::Waiting { busy } if !busy.lent),
        "{:?}",
        hs.state()
    );
    assert_eq!((conn(&h), w.conn()), (Link::On, Link::Off));
    hs.end_async();
    assert_eq!(hs.state(), HostSt::Ending);
    let (done, _) = end(hs, END).await;
    assert!(done);
    h.shutdown().await;
}

/// `force` stops the host's own recording before its serving ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forced_recording() {
    let d = Dir::new("frec");
    // not shut down when it closes: whatever stopped the recording was the yield
    let h = host_at(&d, opts(&d, None), false).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    call(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" }))
        .await
        .unwrap();
    call(&c, "capture_record", json!({ "action": "start" }))
        .await
        .unwrap();
    assert!(until(5.0, || h.with(crate::host::capturing)).await);
    let t = take(&d.sock(), ask("a", true, true)).await;
    assert!(matches!(t, Take::Bound(..)), "{t:?}");
    assert!(h.recording().is_none(), "stopped before its serving ended");
    let stops = (h.sim().unwrap().fake.lock().unwrap().log.iter())
        .filter(|(_, c, _)| *c == code::STOP_RECORDING)
        .count();
    assert_eq!(stops, 1);
    drop(t);
    h.shutdown().await;
}

/// A host without a session lends the camera all the same; when the wait lapses it stays without one (none to
/// connect again).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lend_offline() {
    let d = Dir::new("loff");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    export(&c, &d, &f).await;
    let Take::Busy(b) = take(&d.sock(), ask("a", false, true)).await else {
        panic!("busy")
    };
    assert!(b.lent, "{b:?}");
    let l = h.sh.leased().expect("a wait");
    assert!(l.lent && !l.had, "{l:?}");
    assert!(until(10.0, || h.sh.leased().is_none()).await, "lapsed");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(conn(&h), Link::Off);
    let n = h.sim().unwrap().fake.lock().unwrap().log.len();
    assert_eq!(n, 0, "nothing sent to its camera");
    let log = d.log();
    assert!(log.contains("the camera is this host's again"), "{log}");
    h.shutdown().await;
}

/// A timed recording's start under way, or a delete running: busy, and the camera kept though the window wants it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_lend() {
    let d = Dir::new("nolend");
    let h = headless(&d, None).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    h.sh.timed.store(true, SeqCst);
    let Take::Busy(b) = take(&d.sock(), ask("a", false, true)).await else {
        panic!("busy")
    };
    assert!(b.timed && !b.lent, "{b:?}");
    assert_eq!(conn(&h), Link::On);
    h.sh.timed.store(false, SeqCst);
    h.sh.st.lock().unwrap().deleting = Some(0);
    let Take::Busy(b) = take(&d.sock(), ask("a", false, true)).await else {
        panic!("busy")
    };
    assert!(b.deleting && !b.lent, "{b:?}");
    assert_eq!(conn(&h), Link::On);
    h.sh.st.lock().unwrap().deleting = None;
    let t = take(&d.sock(), ask("a", false, true)).await;
    assert!(matches!(t, Take::Bound(..)), "{t:?}");
    drop(t);
    h.shutdown().await;
}

/// The window's host cannot start after the takeover (an `--allow-dir` gone): the window says why and asks no host
/// to yield again on its own; the front's host that yielded hosts headless again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attach_fails() {
    let d = Dir::new("afail");
    let (mut c, stop, ft) = front(&d, opts(&d, None)).await;
    let mut notes = vec![];
    let st = c.status(&mut notes).await;
    assert_eq!(st["host"]["kind"], "headless", "{st}");
    let w = Win::new(&d, false).await;
    let o = Opts {
        allow: vec![d.0.join("gone")],
        ..wopts(&d)
    };
    let hs = Hosting::start(o, w.attach(), d.sock()).unwrap();
    let failed = || matches!(hs.state(), HostSt::Failed(e) if e.contains("--allow-dir"));
    assert!(until(30.0, failed).await, "{:?}", hs.state());
    let st = c.status(&mut notes).await;
    assert_eq!(st["host"]["kind"], "headless", "{st}");
    tokio::time::sleep(AGAIN * 3).await;
    assert!(failed(), "{:?}", hs.state());
    let log = d.log();
    assert_eq!(log.matches("yields to x5desk's window").count(), 1, "{log}");
    let (done, _) = end(hs, END).await;
    assert!(done);
    stop.cancel();
    assert_eq!(ft.await.unwrap(), Ok(()));
}

/// The window cannot bind (its dir not writable): it says why, binds nothing and asks again only when told to (also
/// once it could bind).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bind_error() {
    use std::os::unix::fs::PermissionsExt;
    /// The dir's mode given back when it drops (before the dir is removed).
    struct Mode(PathBuf);
    impl Drop for Mode {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        }
    }
    // SAFETY: geteuid has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("bind_error skipped: root binds in a dir of mode 0500");
        return;
    }
    let d = Dir::new("bind");
    let w = Win::new(&d, false).await;
    std::fs::write(d.0.join("s.lock"), b"").unwrap();
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o500)).unwrap();
    let m = Mode(d.0.clone());
    let hs = start(&d, &w);
    let failed = || matches!(hs.state(), HostSt::Failed(e) if e.contains("os error 13"));
    assert!(until(10.0, failed).await, "{:?}", hs.state());
    assert!(!d.sock().exists());
    // said bound just before the bind that failed: no longer
    assert_eq!(hs.handle().way(), Way::Endpoint);
    drop(m);
    tokio::time::sleep(AGAIN * 2).await;
    assert!(failed(), "not asked again on its own: {:?}", hs.state());
    hs.retry();
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// A deferring window that cannot bind (its dir not writable) says why in its agents' log too, and lets its takeover's
/// deferral go: its camera connects (the clock set) as without hosting; asked again only when told to.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bind_error_deferred() {
    use std::os::unix::fs::PermissionsExt;
    /// The dir's mode given back when it drops (before the dir is removed).
    struct Mode(PathBuf);
    impl Drop for Mode {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        }
    }
    // SAFETY: geteuid has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("bind_error_deferred skipped: root binds in a dir of mode 0500");
        return;
    }
    let d = Dir::new("bindd");
    let w = Win::deferring(&d).await;
    std::fs::write(d.0.join("s.lock"), b"").unwrap();
    // its agents' log where it can write
    std::fs::create_dir_all(d.state()).unwrap();
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o500)).unwrap();
    let m = Mode(d.0.clone());
    let hs = start(&d, &w);
    let failed = || matches!(hs.state(), HostSt::Failed(e) if e.contains("os error 13"));
    assert!(until(10.0, failed).await, "{:?}", hs.state());
    assert!(!d.sock().exists());
    // the state is published before its log line is written
    let said = || {
        let log = d.log();
        log.contains("x5desk's window does not host: ") && log.contains("os error 13")
    };
    assert!(until(5.0, said).await, "{}", d.log());
    assert!(!w.deferred(), "the deferral let go of");
    assert!(
        until(5.0, || w.conn() == Link::On).await,
        "its plug's connect"
    );
    assert!(until(5.0, || clocked(&w.sim)).await, "with the clock");
    drop(m);
    tokio::time::sleep(AGAIN * 2).await;
    assert!(failed(), "not asked again on its own: {:?}", hs.state());
    hs.retry();
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// A render whose call passed its first look before the window's wait began is refused when it reserves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lease_reserve() {
    let d = Dir::new("resv");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = Arc::new(client(&h).await);
    export(&c, &d, &f).await;
    // the second export held in the backend's check
    let (tx, rx) = mpsc::channel();
    *f.gate.lock().unwrap() = Some(rx);
    let n = f.checks.load(SeqCst);
    let (c2, p) = (c.clone(), d.0.join(REC).display().to_string());
    let second = tokio::spawn(async move { call(&c2, "export", json!({ "path": p })).await });
    assert!(until(5.0, || f.checks.load(SeqCst) > n).await);
    let Take::Busy(b) = take(&d.sock(), ask("a", false, false)).await else {
        panic!("busy")
    };
    assert_eq!(b.renders.len(), 1, "{b:?}");
    tx.send(()).unwrap();
    let e = second.await.unwrap().unwrap_err();
    assert!(e.contains(LEASED), "{e}");
    assert_eq!(f.runs.lock().unwrap().len(), 1, "no second render");
    h.shutdown().await;
}

/// The window's wait counts from the host's answer: a lend that waited for a camera write in flight leaves the window
/// a whole wait from the answer, not from the ask, and its next ask finds the camera still lent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lease_from_answer() {
    let d = Dir::new("lfa");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    export(&c, &d, &f).await;
    let g = h.sh.act.lock().await;
    let p = d.sock();
    let t = tokio::spawn(async move { take(&p, ask("a", false, true)).await });
    // the wait began, its lend waiting for the write: held a while (well within the lend's ACT)
    assert!(until(10.0, || h.sh.leased().is_some()).await, "{}", d.log());
    tokio::time::sleep(RETRY / 2).await;
    let held = Instant::now();
    drop(g);
    let Take::Busy(b) = t.await.unwrap() else {
        panic!("busy")
    };
    assert!(b.lent, "{b:?}");
    let l = h.sh.leased().expect("the wait lasts");
    assert!(
        l.until >= held + LEASE,
        "a whole wait from the answer: {:?} short",
        (held + LEASE) - l.until
    );
    // an ask within that wait (the window's next, due a `retry` after the answer) finds the camera still lent
    let Take::Busy(b) = take(&d.sock(), ask("a", false, true)).await else {
        panic!("busy")
    };
    assert!(b.lent && conn(&h) == Link::Off, "{b:?}");
    let log = d.log();
    assert!(!log.contains("no longer waits"), "{log}");
    h.shutdown().await;
}

/// The window's end while its takeover waits for an answer gives the takeover up at once: its connection closes
/// before the host would answer, the end comes within its bound, and nothing is bound.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn end_in_answer() {
    let d = Dir::new("endans");
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let host = tokio::spawn(async move {
        let (r, mut w) = l.accept().await.unwrap();
        let mut r = BufReader::new(r);
        let mut s = String::new();
        r.read_line(&mut s).await.unwrap();
        let _ = tx.send(());
        let mut b = String::new();
        let eof = tokio::time::timeout(Duration::from_secs(2), r.read_line(&mut b)).await;
        let gave_up = matches!(eof, Ok(Ok(0)));
        if !gave_up {
            let a = r#"{"jsonrpc":"2.0","id":1,"result":{"state":"yielding","stops":{"downloads":0,"camera":false}}}"#;
            let _ = w.write_all(format!("{a}\n").as_bytes()).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // no child between its fork and its exec holding a copy of the listener (its drop waits for those)
        drop(l);
        drop(w);
        gave_up
    });
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    rx.await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (done, took) = end(hs, Duration::from_secs(1)).await;
    assert!(done && took < Duration::from_millis(1500), "{took:?}");
    assert!(
        host.await.unwrap(),
        "its connection closed before an answer"
    );
    // its file may stay: the host's listener can close while the window's given-up takeover still holds the election's
    // lock (a listener's drop does not wait for it); nobody listens there
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(net::UnixStream::connect(d.sock()).is_err(), "nothing bound");
}

/// A host at the dir's endpoint that reads each connection's line and closes it without an answer, its listener kept:
/// how many yields it read.
async fn dropping(d: &Dir) -> Arc<AtomicUsize> {
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    tokio::spawn(async move {
        // a look's probe may be gone before it is accepted (an error): the next one
        loop {
            let Ok((r, w)) = l.accept().await else {
                continue;
            };
            let n = n2.clone();
            tokio::spawn(async move {
                let mut s = String::new();
                let _ = BufReader::new(r).read_line(&mut s).await;
                if s.contains("x5desk/yield") {
                    n.fetch_add(1, SeqCst);
                }
                drop(w)
            });
        }
    });
    n
}

/// A host that closes the connection on the yield without an answer while its socket still takes connections: no
/// failure but [`Take::Dropped`] after three tries, and the window stays a client that asks again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dropped() {
    let d = Dir::new("drop");
    let n = dropping(&d).await;
    let t = take(&d.sock(), ask("a", false, false)).await;
    assert!(matches!(t, Take::Dropped), "{t:?}");
    assert_eq!(n.load(SeqCst), 3);
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let client = || {
        hs.state()
            == HostSt::Client {
                why: DROPPED.into(),
            }
    };
    assert!(until(10.0, client).await, "{:?}", hs.state());
    assert!(
        until(AGAIN.as_secs_f64() + 5.0, || n.load(SeqCst) >= 7).await,
        "asked again: {}",
        n.load(SeqCst)
    );
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// The window lets go of the election's lock once it held it for `HOLD`, also across hosts that drop the yield: an
/// elector waiting meanwhile gets in while the takeover goes on (a takeover that kept the lock would let it in only at
/// its end, after its three tries). Not timed: a loaded test run stretches each step.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hold_tries() {
    let d = Dir::new("holdt");
    let n = dropping(&d).await;
    let p = d.sock();
    let w = tokio::task::spawn_blocking(move || {
        let t = endpoint::take(&p, &ask("a", false, false));
        (t, Instant::now())
    });
    // the takeover holds the lock: it asked
    assert!(until(10.0, || n.load(SeqCst) >= 1).await);
    let Role::Proxy(..) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("a proxy of the host")
    };
    let got = Instant::now();
    let (t, ended) = w.await.unwrap();
    assert!(matches!(t, Take::Dropped), "{t:?}");
    assert!(got < ended, "the elector got in only at the takeover's end");
}

/// A socket that still takes connections a moment after the yielding host's connection ended is another host's: the
/// window looks at the socket again under the lock and asks that one in turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn asked_in_turn() {
    let d = Dir::new("turn");
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    tokio::spawn(async move {
        loop {
            let Ok((r, mut w)) = l.accept().await else {
                continue;
            };
            let n = n2.clone();
            tokio::spawn(async move {
                let mut s = String::new();
                let _ = BufReader::new(r).read_line(&mut s).await;
                if !s.contains("x5desk/yield") {
                    return;
                }
                let a = match n.fetch_add(1, SeqCst) {
                    0 => {
                        json!({ "state": "yielding", "stops": { "downloads": 0, "camera": false } })
                    }
                    _ => json!({ "state": "refused", "why": "x" }),
                };
                let m = json!({ "jsonrpc": "2.0", "id": 1, "result": a });
                let _ = w.write_all(format!("{m}\n").as_bytes()).await;
            });
        }
    });
    let t = take(&d.sock(), ask("a", false, false)).await;
    assert!(matches!(&t, Take::Refused { why } if why == "x"), "{t:?}");
    assert_eq!(n.load(SeqCst), 2);
}

/// Ended on a runtime's thread (an async caller, a drop inside a task): no panic (tokio ends no runtime there), and
/// the end comes within its bound all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn end_in_runtime() {
    let d = Dir::new("endrt");
    let w = Win::new(&d, false).await;
    let hosting = |hs: &Hosting| matches!(hs.state(), HostSt::Hosting { .. });
    let hs = start(&d, &w);
    assert!(until(10.0, || hosting(&hs)).await, "{:?}", hs.state());
    let t = Instant::now();
    assert!(hs.end_blocking(END), "{:?}", t.elapsed());
    assert!(!d.sock().exists());
    let hs = start(&d, &w);
    assert!(until(10.0, || hosting(&hs)).await, "{:?}", hs.state());
    drop(hs);
    assert!(!d.sock().exists());
}

/// Camera calls already in line for the camera's turn behind a lend send nothing once it comes: refused (the camera
/// lent), the host stays off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lent_queued() {
    let d = Dir::new("lentq");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = Arc::new(client(&h).await);
    call(&c, "camera_connect", json!({})).await.unwrap();
    export(&c, &d, &f).await;
    let g = h.sh.act.lock().await;
    let p = d.sock();
    let t = tokio::spawn(async move { take(&p, ask("a", false, true)).await });
    assert!(until(5.0, || d.log().contains("window waits to take over")).await);
    tokio::time::sleep(Duration::from_millis(100)).await;
    // past their calls' own look (nothing lent yet), then in line behind the lend
    let mut q = vec![];
    for (n, a) in [
        ("camera_connect", json!({})),
        ("capture_mode", json!({ "mode": "VIDEO_NORMAL" })),
    ] {
        let c = c.clone();
        q.push((n, tokio::spawn(async move { call(&c, n, a).await })));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    drop(g);
    let Take::Busy(b) = t.await.unwrap() else {
        panic!("busy")
    };
    assert!(b.lent, "{b:?}");
    for (n, x) in q {
        let e = x.await.unwrap().unwrap_err();
        assert!(e.contains(LENT), "{n}: {e}");
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(conn(&h), Link::Off, "not connected again");
    h.shutdown().await;
}

/// A camera write in line for the camera's turn when the host yields sends nothing once its turn comes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn yield_queued() {
    let d = Dir::new("yldq");
    let h = headless(&d, None).await;
    let c = Arc::new(client(&h).await);
    call(&c, "camera_connect", json!({})).await.unwrap();
    let g = h.sh.act.lock().await;
    let c2 = c.clone();
    let q =
        tokio::spawn(
            async move { call(&c2, "capture_mode", json!({ "mode": "VIDEO_NORMAL" })).await },
        );
    tokio::time::sleep(Duration::from_millis(200)).await;
    let a = raw_yield(&d.sock()).await;
    assert_eq!(a["state"], "yielding", "{a}");
    let n = h.sim().unwrap().fake.lock().unwrap().log.len();
    drop(g);
    let e = q.await.unwrap().unwrap_err();
    assert!(e.contains(SHUTTING), "{e}");
    let m = h.sim().unwrap().fake.lock().unwrap().log.len();
    assert_eq!(m, n, "nothing sent to the camera");
    h.shutdown().await;
}

/// Agents paused before the window hosts stay paused once it does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paused_before() {
    let d = Dir::new("pbef");
    let l = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(d.0.join("s.lock"))
        .unwrap();
    l.lock().unwrap();
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(hs.state(), HostSt::Starting);
    hs.pause(true);
    drop(l);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    let s = tokio::net::UnixStream::connect(d.sock()).await.unwrap();
    let a = ().serve(s).await.unwrap();
    let e = call(&a, "album_list", json!({})).await.unwrap_err();
    assert!(e.contains("paused agents"), "{e}");
    call(&a, "status", json!({})).await.unwrap();
    assert!(hs.paused());
    drop(a);
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// The window's own connect after a lend fails (the camera still in use: nothing retries it), so once the window
/// hosts its own connect goes again, with the clock.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lent_refused() {
    let d = Dir::new("lref");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    export(&c, &d, &f).await;
    let w = Win::new(&d, true).await;
    w.sim.held.store(true, SeqCst);
    let hs = start(&d, &w);
    let lent = || matches!(hs.state(), HostSt::Waiting { busy } if busy.lent);
    assert!(until(10.0, lent).await, "{:?}", hs.state());
    tokio::time::sleep(RETRY * 3).await;
    assert_eq!(w.conn(), Link::Off, "its connect refused");
    w.sim.held.store(false, SeqCst);
    hs.take_now();
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(30.0, hosting).await, "{:?}", hs.state());
    assert!(
        until(10.0, || w.conn() == Link::On).await,
        "the window connected once it hosts"
    );
    assert!(until(5.0, || clocked(&w.sim)).await, "with the clock");
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// A lend whose own connect the window can't make (the camera still held) tries it for the host's whole `retry`: the
/// next ask is still due `retry` after the host's answer. Counted from the claim's end it came two `retry`s after the
/// answer: two thirds of the app's wait, half of the test build's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lent_asks_on_time() {
    let d = Dir::new("lontime");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    export(&c, &d, &f).await;
    let w = Win::new(&d, true).await;
    w.sim.held.store(true, SeqCst);
    let hs = start(&d, &w);
    let lent = || matches!(hs.state(), HostSt::Waiting { busy } if busy.lent);
    assert!(until(10.0, lent).await, "{:?}", hs.state());
    // each answer sets the wait's end a wait after it (the ask's decision too, a moment before): the ends' step is
    // at most the answers'
    let till = || h.sh.lease.lock().unwrap().as_ref().map(|l| l.until);
    let first = till().expect("a wait");
    assert!(until(10.0, || till() != Some(first)).await, "asked again");
    let Some(next) = till() else {
        panic!("the wait lapsed: {}", d.log())
    };
    assert!(
        next - first < RETRY * 2,
        "the next ask {:?} after the lend's answer",
        next - first
    );
    assert_eq!(w.conn(), Link::Off, "its connect refused");
    w.sim.held.store(false, SeqCst);
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// A lend that gave up waiting for a camera write (the camera kept) answers [`ACT`] after the wait began: the wait
/// counts from the answer, so it ends a whole wait after that, and the window's next ask finds it its own still.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lease_at_answer() {
    let d = Dir::new("lans");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    export(&c, &d, &f).await;
    let g = h.sh.act.lock().await;
    let p = d.sock();
    let t = tokio::spawn(async move { take(&p, ask("a", false, true)).await });
    // the end the wait got when it began, before the lend waited
    let till = || h.sh.lease.lock().unwrap().as_ref().map(|l| l.until);
    assert!(until(10.0, || till().is_some()).await, "{}", d.log());
    let began = till().unwrap();
    let Take::Busy(b) = t.await.unwrap() else {
        panic!("busy")
    };
    assert!(!b.lent, "the lend gave up: {b:?}");
    let answered = till().expect("the wait lasts");
    assert!(
        answered >= began + ACT,
        "renewed at the answer: {:?} after it began",
        answered - began
    );
    drop(g);
    let Take::Busy(b) = take(&d.sock(), ask("a", false, true)).await else {
        panic!("busy")
    };
    assert!(b.lent, "{b:?}");
    let log = d.log();
    assert!(!log.contains("no longer waits"), "{log}");
    assert_eq!(
        log.matches("window waits to take over once").count(),
        1,
        "{log}"
    );
    h.shutdown().await;
}

/// A host whose start failed after it bound drops the yield's connection a moment before its listener: the window
/// waits for its socket to refuse connections and binds, asking it no more.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale_late() {
    let d = Dir::new("stlate");
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    tokio::spawn(async move {
        let end = tokio::time::sleep(Duration::from_millis(300));
        tokio::pin!(end);
        loop {
            let (r, w) = tokio::select! {
                _ = &mut end => break,
                r = l.accept() => match r {
                    Ok(c) => c,
                    Err(_) => continue,
                },
            };
            let n = n2.clone();
            tokio::spawn(async move {
                let mut s = String::new();
                let _ = BufReader::new(r).read_line(&mut s).await;
                if s.contains("x5desk/yield") {
                    n.fetch_add(1, SeqCst);
                }
                drop(w)
            });
        }
        drop(l)
    });
    let t = take(&d.sock(), ask("a", false, false)).await;
    assert!(matches!(t, Take::Bound(..)), "{t:?}");
    assert_eq!(n.load(SeqCst), 1, "asked once");
}

/// A trim that never returns (a burn call stuck in a GPU driver holds what it waits for) does not hold the front whose
/// host yielded: it elects again, proxies to the window and its client is answered there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trim_stuck() {
    let d = Dir::new("trims");
    let f = fake();
    // never opened: its sender's drop at the test's end lets the trim's thread go
    let (_gate, rx) = mpsc::channel::<()>();
    *f.trim_gate.lock().unwrap() = Some(rx);
    let (mut c, stop, ft) = front(&d, opts(&d, Some(&f))).await;
    let mut notes = vec![];
    let st = c.status(&mut notes).await;
    assert_eq!(st["host"]["kind"], "headless", "{st}");
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(30.0, hosting).await, "{:?}", hs.state());
    assert!(
        until(5.0, || f.trims.load(SeqCst) == 1).await,
        "the trim began"
    );
    let heard = |n: &[Value]| {
        n.iter()
            .any(|v| v["method"] == "notifications/tools/list_changed")
    };
    let t = Instant::now();
    while !heard(&notes) && t.elapsed() < Duration::from_secs(5) {
        if let Some(v) = c.next(0.5).await {
            notes.push(v)
        }
    }
    assert!(heard(&notes), "the front proxies to the window: {notes:?}");
    let st = c.status(&mut notes).await;
    assert_eq!(st["host"]["kind"], "window", "{st}");
    let (done, took) = end(hs, END).await;
    assert!(done, "{took:?}");
    stop.cancel();
    assert_eq!(ft.await.unwrap(), Ok(()));
}

/// The window's end while its host waits for the kept files (a host that ends holds their lock): the attach is
/// dropped at once, the socket going with it, and nothing takes the kept files once the other host lets go.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn end_in_attach() {
    let d = Dir::new("endatt");
    std::fs::create_dir_all(d.state()).unwrap();
    let kf = d.state().join("mcp-downloads.lock");
    let k = crate::config::lock_file(&kf).unwrap();
    k.lock().unwrap();
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    assert!(until(5.0, || d.sock().exists()).await, "bound");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(hs.state(), HostSt::Starting, "waits for the kept files");
    hs.end_async();
    // the kept files' lock is held until after this: an attach that waited for them would keep the socket for good
    assert!(
        until(10.0, || !d.sock().exists()).await,
        "the socket went with the attach"
    );
    drop(k);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let k = crate::config::lock_file(&kf).unwrap();
    assert!(k.try_lock().is_ok(), "no attach left took the kept files");
    drop(k);
    let (done, took) = end(hs, END).await;
    assert!(done, "{took:?}");
    assert!(!d.sock().exists());
}

/// A window whose camera is not plugged in for the app (as a disk) does not want it, its auto-connect on all the same:
/// a busy host keeps it, and once the window hosts no connect of the window's own goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unplugged() {
    let d = Dir::new("unplug");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    export(&c, &d, &f).await;
    let w = Win::plugged(&d, true, Plug::Disk).await;
    let hs = start(&d, &w);
    let waits = || matches!(hs.state(), HostSt::Waiting { .. });
    assert!(until(10.0, waits).await, "{:?}", hs.state());
    // RETRY * 3 of asks again, watched throughout: none lends the camera, the host keeps it, the window connects none
    // of its own. A re-ask past ANSWER under load leaves the window Client ("did not answer") until its next ask after
    // AGAIN finds the host busy again: not a lend, so passed over.
    let t = Instant::now();
    while t.elapsed() < RETRY * 3 {
        let st = hs.state();
        assert!(
            matches!(st, HostSt::Waiting { ref busy } if !busy.lent)
                || matches!(st, HostSt::Client { ref why } if why.contains("did not answer")),
            "{st:?}"
        );
        assert!(!h.sh.leased().is_some_and(|l| l.lent), "never lent");
        assert_eq!((conn(&h), w.conn()), (Link::On, Link::Off));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // "Take over now" counts only while Waiting (a silent re-ask drops it): pressed again until it hosts
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    let pressed = || {
        if waits() {
            hs.take_now()
        }
        hosting()
    };
    assert!(until(30.0, pressed).await, "{:?}", hs.state());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(w.conn(), Link::Off, "no connect of the window's own");
    assert!(!clocked(&w.sim));
    let (done, took) = end(hs, ENDS).await;
    assert!(done, "{took:?}");
}

/// A recording whose call passed its first look before the window's wait began, then waited for the camera's turn, is
/// refused once its turn comes: none starts while the window waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lease_capture() {
    let d = Dir::new("lcap");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = Arc::new(client(&h).await);
    call(&c, "camera_connect", json!({})).await.unwrap();
    call(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" }))
        .await
        .unwrap();
    export(&c, &d, &f).await;
    let g = h.sh.act.lock().await;
    let c2 = c.clone();
    let rec =
        tokio::spawn(
            async move { call(&c2, "capture_record", json!({ "action": "start" })).await },
        );
    tokio::time::sleep(Duration::from_millis(200)).await;
    let Take::Busy(b) = take(&d.sock(), ask("a", false, false)).await else {
        panic!("busy")
    };
    assert!(!b.lent && b.recording.is_none(), "{b:?}");
    drop(g);
    let e = rec.await.unwrap().unwrap_err();
    assert!(e.contains(LEASED), "{e}");
    let starts = (h.sim().unwrap().fake.lock().unwrap().log.iter())
        .filter(|(_, c, _)| *c == code::START_RECORDING)
        .count();
    assert_eq!(starts, 0, "no recording started");
    h.shutdown().await;
}

/// A render whose call passed its first look before the host said it yields is refused where it reserves: none begins
/// once the host yields.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn yield_reserve() {
    let d = Dir::new("yresv");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = Arc::new(client(&h).await);
    // the export held in the backend's check: the host idle meanwhile
    let (tx, rx) = mpsc::channel();
    *f.gate.lock().unwrap() = Some(rx);
    let (c2, p) = (c.clone(), d.0.join(REC).display().to_string());
    let r = tokio::spawn(async move { call(&c2, "export", json!({ "path": p })).await });
    assert!(until(5.0, || f.checks.load(SeqCst) > 0).await);
    // its serving kept on (a camera write in flight) while the export goes on
    let g = h.sh.act.lock().await;
    let a = raw_yield(&d.sock()).await;
    assert_eq!(a["state"], "yielding", "{a}");
    tx.send(()).unwrap();
    let e = r.await.unwrap().unwrap_err();
    assert!(e.contains(YIELDING), "{e}");
    assert!(f.runs.lock().unwrap().is_empty(), "no render");
    drop(g);
    assert!(until(5.0, || h.is_closed()).await);
}

/// The window's Stop agents' jobs (Pause, then `stop_jobs`) against an export whose call passed its first look before
/// the pause: refused where it reserves, so nothing of it runs after the Stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_reserve() {
    let d = Dir::new("presv");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = Arc::new(client(&h).await);
    // the export held in the backend's check
    let (tx, rx) = mpsc::channel();
    *f.gate.lock().unwrap() = Some(rx);
    let (c2, p) = (c.clone(), d.0.join(REC).display().to_string());
    let r = tokio::spawn(async move { call(&c2, "export", json!({ "path": p })).await });
    assert!(until(5.0, || f.checks.load(SeqCst) > 0).await);
    h.pause(true);
    assert_eq!(h.stop_jobs(), 0, "none reserved yet");
    tx.send(()).unwrap();
    let e = r.await.unwrap().unwrap_err();
    assert!(e.contains("paused agents"), "{e}");
    assert!(f.runs.lock().unwrap().is_empty(), "no render");
    assert!(h.unfinished().renders.is_empty());
    h.shutdown().await;
}

/// The same for an agent's download whose call passed its first look before the pause: refused where it registers
/// (under `jobs`, which the Stop reads after its pause), so no download runs on after the Stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_download() {
    let d = Dir::new("pdl");
    let h = headless(&d, None).await;
    let c = Arc::new(client(&h).await);
    call(&c, "camera_connect", json!({})).await.unwrap();
    let l = call(&c, "album_list", json!({ "limit": 500 }))
        .await
        .unwrap();
    let k = l["items"][0]["key"].clone();
    // the jobs held on a thread: the download's call waits where it registers
    let (sh, (held, is_held), (go, wait)) = (h.sh.clone(), mpsc::channel(), mpsc::channel::<()>());
    let t = std::thread::spawn(move || {
        let _g = sh.jobs.lock().unwrap();
        held.send(()).unwrap();
        let _ = wait.recv();
    });
    is_held.recv().unwrap();
    let c2 = c.clone();
    let r = tokio::spawn(async move { call(&c2, "album_download", json!({ "keys": [k] })).await });
    assert!(until(5.0, || h.sh.calls.load(SeqCst) > 0).await);
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.pause(true);
    go.send(()).unwrap();
    t.join().unwrap();
    let e = r.await.unwrap().unwrap_err();
    assert!(e.contains("paused agents"), "{e}");
    assert_eq!(h.unfinished().downloads, 0, "no download of it");
    assert_eq!(h.stop_jobs(), 0);
    h.shutdown().await;
}

/// The window's Disconnect question (Pause, then `stop_own`) against a recording whose call passed its first look
/// before the pause and waits for the camera's turn: refused once its turn comes (under `st`, where the stop reads
/// it), so none runs on after the Disconnect.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_record() {
    let d = Dir::new("prec");
    let h = headless(&d, None).await;
    let c = Arc::new(client(&h).await);
    call(&c, "camera_connect", json!({})).await.unwrap();
    call(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" }))
        .await
        .unwrap();
    let g = h.sh.act.lock().await;
    let c2 = c.clone();
    let rec =
        tokio::spawn(
            async move { call(&c2, "capture_record", json!({ "action": "start" })).await },
        );
    assert!(until(5.0, || h.sh.calls.load(SeqCst) > 0).await);
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.pause(true);
    let r = tokio::task::block_in_place(|| h.stop_own());
    assert_eq!(r, None, "none started yet");
    drop(g);
    let e = rec.await.unwrap().unwrap_err();
    assert!(e.contains("paused agents"), "{e}");
    assert!(h.recording().is_none());
    let starts = (h.sim().unwrap().fake.lock().unwrap().log.iter())
        .filter(|(_, c, _)| *c == code::START_RECORDING)
        .count();
    assert_eq!(starts, 0, "no recording started");
    h.shutdown().await;
}

/// Hosting's wrappers of its host's methods: their defaults before it hosts; then an agent's export and recording
/// through the window's host as Activity reads them, the recording's stop and the window's Stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wraps() {
    let d = Dir::new("wraps");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let l = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(d.0.join("s.lock"))
        .unwrap();
    l.lock().unwrap();
    let w = Win::new(&d, false).await;
    let o = Opts {
        allow: vec![d.0.clone()],
        backend: Backend {
            render: Some(f.clone() as Arc<dyn Render>),
        },
        ..wopts(&d)
    };
    std::fs::create_dir_all(d.state().join("agent")).unwrap();
    let hs = Hosting::start(o, w.attach(), d.sock()).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(hs.state(), HostSt::Starting);
    // Take over now only while it waits: nothing kept for a later ask
    hs.take_now();
    assert!(!hs.me.force.load(SeqCst), "not while it starts");
    assert!(hs.unfinished().is_empty() && hs.calls().is_empty());
    assert_eq!((hs.memory(), hs.recording()), (None, None));
    assert_eq!((hs.stop_jobs(), hs.stop_own()), (0, None));
    drop(l);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    hs.take_now();
    assert!(!hs.me.force.load(SeqCst), "not while it hosts");
    hs.me.force.store(true, SeqCst);
    hs.retry();
    assert!(!hs.me.force.load(SeqCst), "Retry drops it");
    let s = tokio::net::UnixStream::connect(d.sock()).await.unwrap();
    let a = ().serve(s).await.unwrap();
    let j = export(&a, &d, &f).await;
    call(&a, "camera_connect", json!({})).await.unwrap();
    call(&a, "capture_mode", json!({ "mode": "VIDEO_NORMAL" }))
        .await
        .unwrap();
    call(&a, "capture_record", json!({ "action": "start" }))
        .await
        .unwrap();
    let h = hs.host().unwrap();
    assert!(until(5.0, || h.with(crate::host::capturing)).await);
    let u = hs.unfinished();
    let rs: Vec<&str> = u.renders.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(rs, [j.as_str()]);
    assert!(u.recording.is_some() && hs.recording().is_some());
    let calls = hs.calls();
    assert!(
        calls.iter().any(|(_, l)| l.contains(" export ")),
        "{calls:?}"
    );
    assert_eq!(hs.memory(), None, "the kept files the window's host's");
    let r = tokio::task::block_in_place(|| hs.stop_own());
    assert!(
        r.as_deref()
            .is_some_and(|l| l.starts_with("stopped the recording this host started")),
        "{r:?}"
    );
    assert!(hs.recording().is_none());
    assert_eq!(hs.stop_jobs(), 1);
    assert!(f.run(0).stop.load(SeqCst), "the render told to stop");
    drop(a);
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// Take over now is kept only while the window waits: set while `Waiting`, dropped as the state leaves it, both
/// under `st` (a press as the takeover's task moves on, here a `set` right after it, leaves nothing for a later ask:
/// a split's, or a re-ask's that finds a busy host again); kept across the next ask's `Waiting`. The window is told of
/// each change of state ([`Hosting::on_change`]), not of the same state again.
#[test]
fn force_kept() {
    let me = me();
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    *me.told.lock().unwrap() = Some(Arc::new(move || {
        n2.fetch_add(1, SeqCst);
    }));
    take_now(&me);
    assert!(!me.force.load(SeqCst), "not while it starts");
    let w = HostSt::Waiting {
        busy: Busy::default(),
    };
    me.set(w.clone());
    assert_eq!(n.load(SeqCst), 1, "told");
    take_now(&me);
    assert!(me.force.load(SeqCst));
    me.set(w.clone());
    assert!(me.force.load(SeqCst), "kept while it waits");
    assert_eq!(n.load(SeqCst), 1, "the same state: not told");
    for st in [
        HostSt::Starting,
        HostSt::Client { why: "x".into() },
        HostSt::Failed("y".into()),
    ] {
        me.set(w.clone());
        take_now(&me);
        me.set(st.clone());
        assert!(!me.force.load(SeqCst), "{st:?}");
    }
    assert_eq!(n.load(SeqCst), 6, "told of each change");
    take_now(&me);
    assert!(
        !me.force.load(SeqCst),
        "not after a failure: Retry asks again"
    );
    me.ending.store(true, SeqCst);
    me.set(w);
    assert_eq!(n.load(SeqCst), 6, "not once the end began");
}

/// Retry offered only where it can act ([`Hosting::can_retry`]): after the window's host could not start (the
/// takeover's task waits to be told to ask again), not once the window's host serves (that task ended), nor after that
/// host ended with the window's camera worker (`Failed`, which no Retry ends).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn can_retry() {
    let d = Dir::new("canretry");
    let w = Win::new(&d, false).await;
    let o = Opts {
        allow: vec![d.0.join("gone")],
        ..wopts(&d)
    };
    let hs = Hosting::start(o, w.attach(), d.sock()).unwrap();
    let failed = || matches!(hs.state(), HostSt::Failed(e) if e.contains("--allow-dir"));
    assert!(until(30.0, failed).await, "{:?}", hs.state());
    assert!(hs.can_retry(), "its host could not start");
    let (done, _) = end(hs, END).await;
    assert!(done);

    let d = Dir::new("canretry2");
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    assert!(!hs.can_retry(), "it serves");
    drop(w.w);
    let gone = HostSt::Failed("the window's host ended with its camera worker".into());
    assert!(until(10.0, || hs.state() == gone).await, "{:?}", hs.state());
    assert!(!hs.can_retry(), "its host ended");
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// Its takeover's task ends a moment after it began serving (and `state` says it hosts): from that start on there is
/// nothing to retry, also while the task has not ended yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn served_no_retry() {
    let me = me();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    *me.driver.lock().unwrap() = Some(tokio::spawn(async move {
        let _ = rx.await;
    }));
    let hs = Hosting {
        rt: None,
        me: me.clone(),
    };
    assert!(hs.can_retry(), "its task runs");
    me.serving.store(true, Relaxed);
    assert!(!hs.can_retry(), "it serves");
    drop(tx);
}

/// The window's other threads' way to its hosting ([`Local`], the window's Activity's): from another thread, while it
/// takes over (the election's lock held) its state, the endpoint's way and no connection; bound with its host not there
/// yet (the kept files' lock held), the way to wait (nobody would read the socket's connections) and no connection;
/// hosting, its own way and a connection served as client `window`: with every tier off its job_list answered (not
/// logged one by one) and its job_cancel run (an unknown job's error, not the tier's), the window's own not counted as
/// an agent's; once the end began, while its host is still there (the end held before it takes it), `Ending`, the
/// endpoint's way and no connection; after the end the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn handle() {
    let d = Dir::new("handle");
    let l = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(d.0.join("s.lock"))
        .unwrap();
    l.lock().unwrap();
    std::fs::create_dir_all(d.state()).unwrap();
    let k = crate::config::lock_file(&d.state().join("mcp-downloads.lock")).unwrap();
    k.lock().unwrap();
    let w = Win::new(&d, false).await;
    let o = Opts {
        tiers: Some(Source::Fixed(Tiers::NONE)),
        ..wopts(&d)
    };
    let hs = Hosting::start(o, w.attach(), d.sock()).unwrap();
    let x = hs.handle();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let x2 = x.clone();
    let r = tokio::task::spawn_blocking(move || (x2.state(), x2.way(), x2.conn().is_none()));
    assert_eq!(r.await.unwrap(), (HostSt::Starting, Way::Endpoint, true));
    drop(l);
    assert!(until(5.0, || d.sock().exists()).await, "bound");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let x2 = x.clone();
    let r = tokio::task::spawn_blocking(move || (x2.state(), x2.way(), x2.conn().is_none()));
    assert_eq!(
        r.await.unwrap(),
        (HostSt::Starting, Way::Wait, true),
        "waits for the kept files"
    );
    drop(k);
    let hosting = || matches!(x.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", x.state());
    assert_eq!(x.way(), Way::Own);
    let x2 = x.clone();
    let a = tokio::task::spawn_blocking(move || {
        use std::io::{BufRead, Write};
        let s = x2.conn().expect("a connection of the window's own");
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut r = std::io::BufReader::new(s.try_clone().unwrap());
        let meta = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": { "name": "x5desk window", "version": "1" },
        });
        let mut v = vec![];
        for (i, (name, args)) in [
            ("job_list", json!({})),
            ("job_cancel", json!({ "job": "x-1" })),
        ]
        .into_iter()
        .enumerate()
        {
            let p = json!({ "name": name, "arguments": args, "_meta": meta });
            let m = json!({ "jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": p });
            writeln!(&s, "{m}").unwrap();
            let mut l = String::new();
            r.read_line(&mut l).unwrap();
            v.push(serde_json::from_str::<Value>(&l).unwrap())
        }
        (v, s)
    });
    let (v, _s) = a.await.unwrap();
    assert!(
        v[0]["result"]["structuredContent"]["jobs"].is_array(),
        "{}",
        v[0]
    );
    let e = v[1]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        v[1]["result"]["isError"] == true && !e.contains("not enabled"),
        "{}",
        v[1]
    );
    assert_eq!(x.state(), HostSt::Hosting { clients: 0 });
    let log = d.log();
    assert!(log.contains("window connected"), "{log}");
    assert!(log.contains("window job_cancel "), "{log}");
    assert!(!log.contains("window job_list "), "{log}");
    // the end's task waits at the split host's end it looks for, before it takes the window's host
    let r = {
        let g = hs.me.shut.lock().unwrap();
        hs.end_async();
        let r = (x.state(), x.way(), x.conn().is_none());
        let there = hs.me.host.lock().unwrap().is_some();
        drop(g);
        (r, there)
    };
    assert_eq!(r, ((HostSt::Ending, Way::Endpoint, true), true));
    let (done, _) = end(hs, END).await;
    assert!(done);
    let x2 = x.clone();
    let r = tokio::task::spawn_blocking(move || (x2.state(), x2.way(), x2.conn().is_none()));
    assert_eq!(r.await.unwrap(), (HostSt::Ending, Way::Endpoint, true));
}

/// `job_list` over a connection of the window's own ([`Local::conn`]; blocking): its answer.
fn listed(x: &Local) -> Value {
    use std::io::{BufRead, Write};
    let s = x.conn().expect("a connection of the window's own");
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut r = std::io::BufReader::new(s.try_clone().unwrap());
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "x5desk window", "version": "1" },
    });
    let p = json!({ "name": "job_list", "arguments": {}, "_meta": meta });
    let m = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": p });
    writeln!(&s, "{m}").unwrap();
    let mut l = String::new();
    r.read_line(&mut l).unwrap();
    serde_json::from_str(&l).unwrap()
}

/// The window's camera worker ending ends its host (said in its state): its other threads use the endpoint again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn worker_gone() {
    let d = Dir::new("wgone");
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    assert_eq!(hs.handle().way(), Way::Own);
    // its camera worker quits and ends (its drop)
    drop(w.w);
    let gone = HostSt::Failed("the window's host ended with its camera worker".into());
    assert!(until(10.0, || hs.state() == gone).await, "{:?}", hs.state());
    assert_eq!(hs.handle().way(), Way::Endpoint);
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// [`Local::way`] reads `bound` before it takes the host's lock: the window stores its host before it clears `bound`
/// (it serves, then its takeover's task ends), so a look that sees the clear sees the host; read the other way round,
/// a look that found no host just before the window stored it and the clear just after said the endpoint while the
/// window serves. Here the host's lock is held while a look runs and `bound` is cleared before it is let go of: the
/// look read `bound` before it waited for the lock.
#[test]
fn way_bound_first() {
    let me = me();
    me.bound.store(true, Release);
    let x = Local {
        me: Arc::downgrade(&me),
        rt: None,
    };
    let g = me.host.lock().unwrap();
    let (tx, rx) = mpsc::channel();
    let t = std::thread::spawn(move || {
        tx.send(()).unwrap();
        x.way()
    });
    rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(!t.is_finished(), "the look waits for the host's lock");
    me.bound.store(false, Release);
    drop(g);
    assert_eq!(t.join().unwrap(), Way::Wait);
}

/// A [`Local`] kept past an end that ran past its bound keeps no host alive: the end's task held (it waits for an
/// accept loop that never ends) until the bound, the runtime's end drops it and the window's host goes with the
/// [`Hosting`]; the `Local` says `Ending`, the endpoint's way and gives no connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_past_end() {
    let d = Dir::new("lpast");
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    let x = hs.handle();
    let h = Arc::downgrade(&hs.host().unwrap());
    // the end's task waits for this in place of the accept loop (which ends with the end all the same)
    let never = hs.rt.as_ref().unwrap().spawn(std::future::pending::<()>());
    drop(hs.me.accept.lock().unwrap().replace(never));
    let (done, _) = end(hs, Duration::from_millis(300)).await;
    assert!(!done, "the end ran past its bound");
    assert!(
        until(5.0, || h.strong_count() == 0).await,
        "the window's host kept"
    );
    let r = tokio::task::spawn_blocking(move || (x.state(), x.way(), x.conn().is_none()));
    assert_eq!(r.await.unwrap(), (HostSt::Ending, Way::Endpoint, true));
}

/// A camera write that never ends does not keep a host that yields serving: it ends after [`ACT`] all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn yield_act() {
    let d = Dir::new("yact");
    let h = headless(&d, None).await;
    let g = h.sh.act.lock().await;
    let t = Instant::now();
    let a = raw_yield(&d.sock()).await;
    assert_eq!(a["state"], "yielding", "{a}");
    assert!(
        until(ACT.as_secs_f64() + 1.0, || h.is_closed()).await,
        "its serving ended, the write still in flight"
    );
    assert!(t.elapsed() >= ACT, "it waited: {:?}", t.elapsed());
    drop(g);
}

/// A host that says it yields but does not end: the window binds nothing, stays a client and says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn yield_stuck() {
    let d = Dir::new("ystuck");
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    tokio::spawn(async move {
        loop {
            let Ok((r, mut w)) = l.accept().await else {
                continue;
            };
            tokio::spawn(async move {
                let mut r = BufReader::new(r);
                let mut s = String::new();
                let _ = r.read_line(&mut s).await;
                if s.contains("x5desk/yield") {
                    let a = json!({ "state": "yielding", "stops": { "downloads": 0, "camera": false } });
                    let m = json!({ "jsonrpc": "2.0", "id": 1, "result": a });
                    let _ = w.write_all(format!("{m}\n").as_bytes()).await;
                }
                // the connection kept open
                tokio::time::sleep(Duration::from_secs(60)).await;
                drop((r, w))
            });
        }
    });
    let t = take(&d.sock(), ask("a", false, false)).await;
    assert!(matches!(t, Take::Silent { yielded: true }), "{t:?}");
    let w = Win::new(&d, false).await;
    let hs = start(&d, &w);
    let stuck = || matches!(hs.state(), HostSt::Client { why } if why.contains("did not end"));
    assert!(
        until(endpoint::POLL.as_secs_f64() + 3.0, stuck).await,
        "{:?}",
        hs.state()
    );
    let (done, took) = end(hs, ENDS).await;
    assert!(done, "{took:?}");
}

/// Bound with nobody of its endpoint holding the camera, the window's own connect is refused as another process's claim
/// (a host on another endpoint): it does not serve (its socket gone, its host ended, said in its state and log; its
/// other threads use the endpoint again) and tries the camera itself no more, binding and attaching nothing, also once
/// the other process let go; once its camera is connected (the user's Connect, the clock set) it binds and hosts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn split() {
    let d = Dir::new("split");
    let w = Win::deferring(&d).await;
    w.sim.held.store(true, SeqCst);
    let hs = start(&d, &w);
    let split = || matches!(hs.state(), HostSt::Client { why } if why.starts_with(SPLIT));
    assert!(until(10.0, split).await, "{:?}", hs.state());
    assert!(!d.sock().exists(), "its socket gone");
    assert!(hs.host().is_none() && !w.deferred());
    assert_eq!(hs.handle().way(), Way::Endpoint);
    // the state is published before its log line is written
    let said = || {
        d.log()
            .contains("x5desk's window does not host: the camera is in use by another process")
    };
    assert!(until(5.0, said).await, "{}", d.log());
    tokio::time::sleep(AGAIN * 3).await;
    assert!(split() && !d.sock().exists(), "{:?}", hs.state());
    let log = d.log();
    assert_eq!(
        log.matches("started in x5desk's window").count(),
        1,
        "attached once: {log}"
    );
    assert_eq!(w.conn(), Link::Off);
    assert!(!clocked(&w.sim));
    // the other process let go: still nothing of its own on the camera
    let tries = w.info.lock().unwrap().tries;
    w.sim.held.store(false, SeqCst);
    tokio::time::sleep(AGAIN * 3).await;
    assert!(split() && !d.sock().exists(), "{:?}", hs.state());
    assert_eq!(w.info.lock().unwrap().tries, tries, "no connect of its own");
    assert_eq!((w.conn(), w.sessions()), (Link::Off, 0));
    // the user's Connect: hosted without waiting for the next look
    w.w.tx.send(Cmd::Connect { clock: true }).unwrap();
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(
        until(30.0, hosting).await,
        "{:?} {:?} {:?}",
        hs.state(),
        w.conn(),
        w.notes.lock().unwrap()
    );
    assert_eq!(seen(&hs), Link::On, "connected before it serves");
    assert!(until(5.0, || on(&w)).await, "with the clock");
    assert_eq!(w.sessions(), 1);
    let s = tokio::net::UnixStream::connect(d.sock()).await.unwrap();
    let a = ().serve(s).await.unwrap();
    let st = call(&a, "status", json!({})).await.unwrap();
    assert_eq!(st["host"]["kind"], "window", "{st}");
    drop(a);
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// The window's camera worker connects no camera plugged in on its own until the takeover's outcome: while a busy host
/// records (the camera not lent) it stays unconnected and deferred; once the host yields and the window bound, the
/// deferral is let go of and its camera connects, the clock set, before it serves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deferred() {
    let d = Dir::new("defer");
    let h = headless(&d, None).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    call(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" }))
        .await
        .unwrap();
    call(&c, "capture_record", json!({ "action": "start" }))
        .await
        .unwrap();
    let w = Win::deferring(&d).await;
    let hs = start(&d, &w);
    let waiting = || matches!(hs.state(), HostSt::Waiting { busy } if !busy.lent);
    assert!(until(10.0, waiting).await, "{:?}", hs.state());
    tokio::time::sleep(RETRY * 3).await;
    assert!(waiting(), "{:?}", hs.state());
    assert!(w.deferred(), "deferred while it waits");
    assert_eq!(w.conn(), Link::Off);
    assert!(w.sim.fake.lock().unwrap().log.is_empty(), "no session");
    call(&c, "capture_record", json!({ "action": "stop" }))
        .await
        .unwrap();
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(30.0, hosting).await, "{:?}", hs.state());
    assert!(!w.deferred());
    assert_eq!(seen(&hs), Link::On, "connected before it serves");
    assert!(until(5.0, || on(&w)).await, "with the clock");
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// Another window hosts: the window stays a client and lets its deferral go, so its camera connects as it would
/// without hosting (the plug's connect, its clock set).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deferred_client() {
    let d = Dir::new("defcl");
    let w1 = Win::new(&d, false).await;
    let h = Host::attach(wopts(&d), w1.attach()).await.unwrap();
    let Role::Host(l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    tokio::spawn(front::accept(h.clone(), l, CancellationToken::new()));
    let w = Win::deferring(&d).await;
    let hs = start(&d, &w);
    let client = || matches!(hs.state(), HostSt::Client { .. });
    assert!(until(10.0, client).await, "{:?}", hs.state());
    assert!(!w.deferred());
    assert!(
        until(5.0, || w.conn() == Link::On).await,
        "its plug's connect"
    );
    assert!(until(5.0, || clocked(&w.sim)).await, "with the clock");
    let (done, _) = end(hs, END).await;
    assert!(done);
    h.shutdown().await;
}

/// Bound after a host yielded, the camera's USB claim still held a moment (that host's link's I/O thread ends on its
/// own): the window's connect refused as another process's is tried again within CLAIM, quietly (no note): it hosts,
/// no split said.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_again() {
    let d = Dir::new("claim");
    // a host without the window's camera, which yields
    let h = headless(&d, None).await;
    let w = Win::deferring(&d).await;
    w.sim.held.store(true, SeqCst);
    let hs = start(&d, &w);
    let started = || d.log().contains("started in x5desk's window");
    assert!(until(15.0, started).await, "{}", d.log());
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(h.is_closed(), "it yielded");
    // the test's copy of the worker's reports comes a moment after the window's
    let again = || w.info.lock().unwrap().tries >= 2;
    assert!(until(3.0, again).await, "tried again");
    assert_eq!(w.refusals(), 0, "quietly");
    assert!(matches!(hs.state(), HostSt::Starting), "{:?}", hs.state());
    // its host kept, not serving yet: its other threads use its own connection, which answers
    let x = hs.handle();
    assert_eq!(x.way(), Way::Own);
    let v = tokio::task::spawn_blocking(move || listed(&x))
        .await
        .unwrap();
    assert!(v["result"]["structuredContent"]["jobs"].is_array(), "{v}");
    assert!(
        matches!(hs.state(), HostSt::Starting),
        "still its claim: {:?}",
        hs.state()
    );
    w.sim.held.store(false, SeqCst);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(15.0, hosting).await, "{:?}", hs.state());
    assert_eq!(seen(&hs), Link::On);
    assert!(until(5.0, || on(&w)).await, "with the clock");
    let log = d.log();
    assert!(!log.contains("does not host"), "{log}");
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// Split, the window watches its own camera at once: the user's Connect right after the verdict makes it host well
/// before the next look (AGAIN).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn split_connect() {
    let d = Dir::new("sconn");
    let w = Win::deferring(&d).await;
    w.sim.held.store(true, SeqCst);
    let hs = start(&d, &w);
    let split = || matches!(hs.state(), HostSt::Client { why } if why.starts_with(SPLIT));
    assert!(until(10.0, split).await, "{:?}", hs.state());
    w.sim.held.store(false, SeqCst);
    w.w.tx.send(Cmd::Connect { clock: true }).unwrap();
    let t = Instant::now();
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    println!("hosting {:?} after the Connect", t.elapsed());
    assert!(t.elapsed() < AGAIN * 7 / 10, "{:?}", t.elapsed());
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// Bound with nobody there before, the window's connect refused as another process's claim decides at once: one plain
/// connect, as the plug's would have been (its refusal the Camera pane's note, once), not tried again within CLAIM.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn split_at_once() {
    let d = Dir::new("sonce");
    let w = Win::deferring(&d).await;
    w.sim.held.store(true, SeqCst);
    let t = Instant::now();
    let hs = start(&d, &w);
    let split = || matches!(hs.state(), HostSt::Client { why } if why.starts_with(SPLIT));
    assert!(until(10.0, split).await, "{:?}", hs.state());
    assert!(t.elapsed() < CLAIM / 2, "{:?}", t.elapsed());
    assert!(until(0.5, || w.refusals() == 1).await, "{:?}", w.notes);
    assert_eq!(w.info.lock().unwrap().tries, 1, "one connect");
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// Split, then a headless host of the window's own endpoint holds the camera (the other process let go, an agent of
/// that host connected): the window asks it as at first, it yields and lets go of the camera, the window hosts with
/// its own connect; while that host did not hold the camera it was not asked (no yield for nothing).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn split_here() {
    let d = Dir::new("here");
    let w = Win::deferring(&d).await;
    w.sim.held.store(true, SeqCst);
    let hs = start(&d, &w);
    let split = || matches!(hs.state(), HostSt::Client { why } if why.starts_with(SPLIT));
    assert!(until(15.0, split).await, "{:?}", hs.state());
    // a headless host of the window's endpoint on the window's camera (one usb.lock)
    let o = Opts {
        sim: Some(sim::Opts {
            dir: Some(w.sim.dir.clone()),
            ..Default::default()
        }),
        ..opts(&d, None)
    };
    let h = host_at(&d, o, true).await;
    tokio::time::sleep(AGAIN * 3).await;
    assert!(split(), "{:?}", hs.state());
    assert!(
        !h.is_closed(),
        "not asked to yield while it holds no camera"
    );
    // its camera connected while the window's own connects are still refused (only the lock is shared), then those
    // let through: the window's look finds the camera held by its endpoint's host
    let c = client(&h).await;
    let r = call(&c, "camera_connect", json!({})).await.unwrap();
    assert_eq!(r["connection"], "on", "{r}");
    w.sim.held.store(false, SeqCst);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(20.0, hosting).await, "{:?}", hs.state());
    assert!(h.is_closed(), "it yielded");
    assert_eq!(seen(&hs), Link::On);
    assert!(until(5.0, || on(&w)).await, "with the clock");
    drop(c);
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// Split, then a host of the window's endpoint answers the window's look only after `endpoint::SEEN` (a busy machine;
/// it holds no camera): looked at again, never asked to yield, which would make an idle headless one let go of its
/// agents for nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn split_slow() {
    let d = Dir::new("sslow");
    let w = Win::deferring(&d).await;
    w.sim.held.store(true, SeqCst);
    let hs = start(&d, &w);
    let split = || matches!(hs.state(), HostSt::Client { why } if why.starts_with(SPLIT));
    assert!(until(15.0, split).await, "{:?}", hs.state());
    let Role::Host(mut l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    // each connection's first request's method; a look answered late, as a headless host without the camera
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let a = asked.clone();
    let host = tokio::spawn(async move {
        while let Ok((r, mut o)) = l.accept().await {
            let a = a.clone();
            tokio::spawn(async move {
                let mut s = String::new();
                let _ = BufReader::new(r).read_line(&mut s).await;
                let v: Value = serde_json::from_str(&s).unwrap_or_default();
                let m = v["method"].as_str().unwrap_or_default().to_string();
                a.lock().unwrap().push(m.clone());
                if m == endpoint::LOOK {
                    tokio::time::sleep(endpoint::SEEN + Duration::from_millis(500)).await;
                    let x =
                        r#"{"jsonrpc":"2.0","id":1,"result":{"kind":"headless","camera":false}}"#;
                    let _ = o.write_all(format!("{x}\n").as_bytes()).await;
                }
                // a yield is never answered: the connection kept open meanwhile
                tokio::time::sleep(Duration::from_secs(10)).await;
            });
        }
    });
    let looks = || asked.lock().unwrap().len() >= 2;
    assert!(until(15.0, looks).await, "{:?}", asked.lock().unwrap());
    assert!(
        asked.lock().unwrap().iter().all(|m| m == endpoint::LOOK),
        "only looked at: {:?}",
        asked.lock().unwrap()
    );
    assert!(split(), "{:?}", hs.state());
    host.abort();
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// Split, then another window hosts the window's endpoint: the window is its client as at first (that window's
/// refusal its reason), and no longer looks at the camera itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn split_window() {
    let d = Dir::new("swin");
    let w = Win::deferring(&d).await;
    w.sim.held.store(true, SeqCst);
    let hs = start(&d, &w);
    let split = || matches!(hs.state(), HostSt::Client { why } if why.starts_with(SPLIT));
    assert!(until(15.0, split).await, "{:?}", hs.state());
    let d2 = Dir::new("swin2");
    let w2 = Win::new(&d2, false).await;
    let h2 = Host::attach(wopts(&d2), w2.attach()).await.unwrap();
    let Role::Host(l) = endpoint::elect(&d.sock()).await.unwrap() else {
        panic!("it hosts")
    };
    tokio::spawn(front::accept(h2.clone(), l, CancellationToken::new()));
    let refused =
        || matches!(hs.state(), HostSt::Client { why } if why.contains("window already hosts"));
    assert!(until(10.0, refused).await, "{:?}", hs.state());
    let n = w.sim.fake.lock().unwrap().log.len();
    let tries = w.info.lock().unwrap().tries;
    tokio::time::sleep(AGAIN * 3).await;
    assert!(refused(), "{:?}", hs.state());
    assert_eq!(w.info.lock().unwrap().tries, tries, "no look at the camera");
    assert_eq!(w.sim.fake.lock().unwrap().log.len(), n);
    let log = d.log();
    assert!(
        log.contains("x5desk's window does not host: x5desk's window already hosts"),
        "{log}"
    );
    let (done, _) = end(hs, END).await;
    assert!(done);
    h2.shutdown().await;
}

/// The window's end while a split host's end runs (its lane's detach acked 2 s late) waits for that end: within a
/// 1 s bound it is not done (the host it never served with still holds the window's camera worker).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn split_end() {
    let d = Dir::new("send");
    let w = Win::deferring(&d).await;
    w.sim.held.store(true, SeqCst);
    // the window's camera commands through here: a detach acked 2 s late
    let (tx, rx) = mpsc::channel::<Cmd>();
    let cam = w.w.tx.clone();
    std::thread::spawn(move || {
        for c in rx {
            match c {
                Cmd::Lane(None, ack) => {
                    let cam = cam.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(2));
                        let _ = cam.send(Cmd::Lane(None, ack));
                    });
                }
                c => {
                    let _ = cam.send(c);
                }
            }
        }
    });
    let a = Attach {
        cam: tx,
        ..w.attach()
    };
    let hs = Hosting::start(wopts(&d), a, d.sock()).unwrap();
    let split = || matches!(hs.state(), HostSt::Client { why } if why.starts_with(SPLIT));
    assert!(until(15.0, split).await, "{:?}", hs.state());
    let (done, took) = end(hs, Duration::from_secs(1)).await;
    assert!(!done, "its done waits for that host's end, 2 s: {took:?}");
}

/// A takeover stuck on the election's lock (a process holds it for good) lets the window's camera connect on its own
/// after DEFER: nobody hosts, its auto-connect as without hosting (the clock set); once the lock is free it hosts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn defer_bound() {
    let d = Dir::new("dbound");
    let l = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(d.0.join("s.lock"))
        .unwrap();
    l.lock().unwrap();
    let w = Win::deferring(&d).await;
    let hs = start(&d, &w);
    tokio::time::sleep(DEFER - Duration::from_secs(1)).await;
    assert!(w.deferred() && w.conn() == Link::Off, "{:?}", hs.state());
    assert!(
        until(5.0, || w.conn() == Link::On).await,
        "its plug's connect"
    );
    assert!(!w.deferred());
    assert!(until(5.0, || clocked(&w.sim)).await, "with the clock");
    assert_eq!(hs.state(), HostSt::Starting);
    drop(l);
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(10.0, hosting).await, "{:?}", hs.state());
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// What [`fake_cam`] was sent: when, and which (`claim`, `connect`).
type Sent = Arc<Mutex<Vec<(Instant, &'static str)>>>;

/// A camera worker as [`claim`] sees it: its first report `first` (plugged in for the app); each `Claim` and `Connect`
/// noted with when it came and answered as refused by another process's claim.
fn fake_cam(first: Link) -> (Sender<Cmd>, Sent) {
    fake_cam_by(first, |_, _| (Duration::ZERO, false))
}

/// [`fake_cam`] answering each `Claim` and `Connect` as `answer` says from which and when it came: after how long (the
/// worker's commands wait meanwhile, as while the real one opens), and whether it comes on (else it is refused so).
fn fake_cam_by(
    first: Link,
    answer: impl Fn(&'static str, Instant) -> (Duration, bool) + Send + 'static,
) -> (Sender<Cmd>, Sent) {
    let (tx, rx) = mpsc::channel::<Cmd>();
    let got = Arc::new(Mutex::new(vec![]));
    let g = got.clone();
    std::thread::spawn(move || {
        let mut i = Info {
            plug: Some(Plug::App),
            conn: first,
            ..Default::default()
        };
        let mut tees = vec![];
        for c in rx {
            let k = match c {
                Cmd::Tee(t) => {
                    let _ = t.send(Up::Info(i.clone()));
                    tees.push(t);
                    continue;
                }
                Cmd::Claim => "claim",
                Cmd::Connect { .. } => "connect",
                _ => continue,
            };
            let at = Instant::now();
            g.lock().unwrap().push((at, k));
            let (after, on) = answer(k, at);
            std::thread::sleep(after);
            i.tries += 1;
            (i.conn, i.held) = match on {
                true => (Link::On, false),
                false => (Link::Off, true),
            };
            for t in &tees {
                let _ = t.send(Up::Info(i.clone()));
            }
        }
    });
    (tx, got)
}

/// The window's state as [`Hosting::start`] makes it, its log nowhere.
fn me() -> Arc<Me> {
    Arc::new(Me::new(Log::new(None, Secrets::default())))
}

/// This thread's CPU time.
fn cpu() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes the timespec it is given, which lives for the call
    let r = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    assert_eq!(r, 0);
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

/// While a connect the claim did not send is under way (a lend's still syncing, the user's own) it can send none: it
/// waits for the worker's next report, it does not spin.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_waits() {
    let d = Dir::new("cwait");
    let w = Win::deferring(&d).await;
    let (cam, got) = fake_cam(Link::Connecting);
    let a = Attach { cam, ..w.attach() };
    let me = me();
    let me2 = me.clone();
    let t = std::thread::spawn(move || {
        let c = cpu();
        let r = claim(&me2, &a, For::Bound { after: true });
        (r, cpu() - c)
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    me.halt.store(true, Relaxed);
    let (r, c) = tokio::task::spawn_blocking(move || t.join().unwrap())
        .await
        .unwrap();
    assert_eq!(r, Ok(()));
    assert!(
        c < Duration::from_millis(250),
        "CPU {c:?} in a second's wait"
    );
    assert!(got.lock().unwrap().is_empty(), "nothing sent");
}

/// The window's end stops a claim under way at once (the camera held by another process, tried again): no connect
/// more, not the split's, and the deferral kept (a quitting window connects nothing).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_end() {
    let d = Dir::new("cend");
    let w = Win::deferring(&d).await;
    let (cam, got) = fake_cam(Link::Off);
    let a = Attach { cam, ..w.attach() };
    let me = me();
    let me2 = me.clone();
    let t = std::thread::spawn(move || {
        let r = claim(&me2, &a, For::Bound { after: true });
        (r, Instant::now())
    });
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(got.lock().unwrap().len() >= 2, "tried again while held");
    // as `Hosting::begin` begins the end
    let e = Instant::now();
    me.ending.store(true, Relaxed);
    me.halt.store(true, Relaxed);
    let (r, at) = tokio::task::spawn_blocking(move || t.join().unwrap())
        .await
        .unwrap();
    assert_eq!(r, Ok(()));
    assert!(at - e < Duration::from_millis(400), "{:?}", at - e);
    let g = got.lock().unwrap();
    assert!(
        (g.iter()).all(|(t, k)| *k == "claim" && *t < e + Duration::from_millis(50)),
        "{g:?}"
    );
    assert!(w.deferred(), "kept at the end");
}

/// A claim that panics still lets the takeover's deferral go: the window's camera connects on its own (as the plug).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_panics() {
    let d = Dir::new("cpanic");
    let w = Win::deferring(&d).await;
    let me = me();
    // its camera's state poisoned: the claim panics at the worker's first report
    let p = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _g = me.info.lock().unwrap();
        panic!("poisoned on purpose")
    }));
    assert!(p.is_err());
    let a = w.attach();
    let r = tokio::task::block_in_place(|| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            claim(&me, &a, For::Bound { after: false })
        }))
    });
    assert!(r.is_err(), "it panicked");
    assert!(!w.deferred(), "the deferral let go of all the same");
    assert!(
        until(5.0, || w.conn() == Link::On).await,
        "its plug's connect"
    );
}

/// A quiet claim still under way when CLAIM ends, refused as another process's a moment after (it says nothing until it
/// got past the claim): its outcome decides, the split (its plain connect refused too); none sent after the bound.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_late() {
    let d = Dir::new("clate");
    let w = Win::deferring(&d).await;
    let t0 = Instant::now();
    // refused at once, then for the last 600 ms before the bound 100 ms after it
    let (late, wake) = (
        t0 + CLAIM - Duration::from_millis(600),
        t0 + CLAIM + Duration::from_millis(100),
    );
    let (cam, got) = fake_cam_by(Link::Off, move |_, at| match at >= late {
        true => (wake.saturating_duration_since(at), false),
        false => (Duration::ZERO, false),
    });
    let a = Attach { cam, ..w.attach() };
    let me = me();
    let r = tokio::task::spawn_blocking(move || claim(&me, &a, For::Bound { after: true }))
        .await
        .unwrap();
    assert!(r.as_ref().is_err_and(|e| e.starts_with(SPLIT)), "{r:?}");
    let g = got.lock().unwrap();
    let (last, claims) = g.split_last().unwrap();
    assert_eq!(last.1, "connect", "{g:?}");
    assert!(
        (claims.iter()).all(|(t, k)| *k == "claim" && *t < t0 + CLAIM),
        "{g:?}"
    );
    assert!(
        claims.last().unwrap().0 >= late,
        "one under way at the bound: {g:?}"
    );
}

/// Quiet claims refused as another process's until the bound, then the split's plain connect goes through (that
/// process let go meanwhile): the window serves, no split.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_lets_go() {
    let d = Dir::new("cgo");
    let w = Win::deferring(&d).await;
    let (cam, got) = fake_cam_by(Link::Off, |k, _| (Duration::ZERO, k == "connect"));
    let a = Attach { cam, ..w.attach() };
    let me = me();
    let r = tokio::task::spawn_blocking(move || claim(&me, &a, For::Bound { after: true }))
        .await
        .unwrap();
    assert_eq!(r, Ok(()));
    let g = got.lock().unwrap();
    assert!(g.len() > 2 && g.last().unwrap().1 == "connect", "{g:?}");
}

/// The takeover's task ended by a panic (its state's reason lock poisoned: the first state it sets panics, right after
/// its bind) still lets the deferral go: the window's camera connects on its own (as the plug); its socket is gone and
/// no longer said to be the window's (its other threads use the endpoint again), its state says why it hosts none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn drive_panics() {
    let d = Dir::new("dpanic");
    let w = Win::deferring(&d).await;
    let me = me();
    let p = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _g = me.said.lock().unwrap();
        panic!("poisoned on purpose")
    }));
    assert!(p.is_err());
    let t = tokio::spawn(drive(me.clone(), wopts(&d), w.attach(), d.sock()));
    assert!(t.await.is_err_and(|e| e.is_panic()), "it panicked");
    assert!(!d.sock().exists(), "its socket gone with its listener");
    let x = Local {
        me: Arc::downgrade(&me),
        rt: None,
    };
    let failed = HostSt::Failed(PANICKED.into());
    assert_eq!((x.way(), x.state()), (Way::Endpoint, failed));
    assert!(!w.deferred(), "the deferral let go of all the same");
    assert!(
        until(5.0, || w.conn() == Link::On).await,
        "its plug's connect"
    );
}

/// A busy host lends the camera, its USB claim held a moment past its answer: the window's own connect, refused as
/// another process's, is tried again within the host's retry while the window waits, and comes on (the clock set): one
/// session, the deferral let go of, no note; once the window hosts no connect more.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lent_again() {
    let d = Dir::new("lagain");
    let f = fake();
    *f.gpu.lock().unwrap() = GpuSt::Ready(info());
    let h = headless(&d, Some(&f)).await;
    let c = client(&h).await;
    call(&c, "camera_connect", json!({})).await.unwrap();
    export(&c, &d, &f).await;
    let w = Win::deferring(&d).await;
    // the host's claim outlasts its answer by the window's first connect: let go of at the sim's moment, as a real one
    // is (a test's sleep, then a release, missed the claim's window under load)
    w.sim.refuse.store(1, SeqCst);
    let hs = start(&d, &w);
    let lent = || matches!(hs.state(), HostSt::Waiting { busy } if busy.lent);
    assert!(until(10.0, lent).await, "{:?}", hs.state());
    // tried again within the claim's window (the host's RETRY), the window's next ask then keeping its wait
    assert!(
        until(10.0, || w.conn() == Link::On).await,
        "tried again while it waits"
    );
    assert_eq!(w.sim.refuse.load(SeqCst), 0, "refused first");
    let log = std::fs::read_to_string(w.sim.dir.join(sim::CAMLOG)).unwrap_or_default();
    assert_eq!(
        log.lines().filter(|l| l.ends_with(" in use")).count(),
        1,
        "{log}"
    );
    assert!(lent(), "{:?}", hs.state());
    assert!(until(5.0, || clocked(&w.sim)).await, "with the clock");
    assert!(!w.deferred());
    assert_eq!((w.sessions(), w.refusals()), (1, 0));
    hs.take_now();
    let hosting = || matches!(hs.state(), HostSt::Hosting { .. });
    assert!(until(30.0, hosting).await, "{:?}", hs.state());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!((w.conn(), w.sessions()), (Link::On, 1), "no connect more");
    let (done, _) = end(hs, END).await;
    assert!(done);
}

/// A deferring window whose host cannot start after the takeover lets its deferral go: its camera connects (the clock
/// set) as without hosting; its other threads use the endpoint (its socket gone).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attach_fails_deferred() {
    let d = Dir::new("afdef");
    let (_c, stop, ft) = front(&d, opts(&d, None)).await;
    let w = Win::deferring(&d).await;
    let o = Opts {
        allow: vec![d.0.join("gone")],
        ..wopts(&d)
    };
    let hs = Hosting::start(o, w.attach(), d.sock()).unwrap();
    let failed = || matches!(hs.state(), HostSt::Failed(e) if e.contains("--allow-dir"));
    assert!(until(30.0, failed).await, "{:?}", hs.state());
    assert_eq!(hs.handle().way(), Way::Endpoint);
    assert!(!w.deferred(), "the deferral let go of");
    assert!(
        until(5.0, || w.conn() == Link::On).await,
        "its plug's connect"
    );
    assert!(until(5.0, || clocked(&w.sim)).await, "with the clock");
    let (done, _) = end(hs, END).await;
    assert!(done);
    stop.cancel();
    assert_eq!(ft.await.unwrap(), Ok(()));
}

//! The host of x5desk's window (`Host::attach`) over a window this test plays: cam's camera worker and capture worker
//! on the simulated X5 (`mcp::sim::Sim`: its fake card, a fake mounted card), their own reports read as the app reads
//! them, its own download queue and auto-connect, whether it uses the session; an rmcp client on the host. What the
//! host sends the window's workers passes counters first; the camera worker's also looks at the kept files' lock when
//! the agents' queue is let go of, can keep the lane's acks from the host, and can play a worker held up in a camera
//! call (the host's letting go never reaching it). The window is hidden: it never moves its capture worker to a new
//! session itself.

use cam::{
    album::Cache,
    camera::{Cmd, Conn as Link, Info, Taps, Up, Worker},
    capture, disk, dl,
};
use link::{Plug, code, pb};
use mcp::{
    Host, Opts, Tiers,
    config::{self, Source},
    host::{Attach, Kind},
    sim,
};
use prost::Message;
use rmcp::{Peer, RoleClient, ServiceExt, model::CallToolRequestParams, service::RunningService};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc::{self, Sender},
    },
    time::{Duration, Instant},
};

type Cli = RunningService<RoleClient, ()>;

/// What the window's own channels got.
#[derive(Default)]
struct Seen {
    done: Vec<PathBuf>,
    notes: Vec<(String, bool)>,
    info: Info,
    albums: usize,
}

/// The window: its workers on the simulated camera, its queue, what it saw and what the host sent its camera worker.
struct Window {
    sim: sim::Sim,
    dir: PathBuf,
    q: dl::Shared,
    /// the camera worker's commands, the window's own
    tx: Sender<Cmd>,
    tap: Taps,
    auto: Arc<AtomicBool>,
    uses: Arc<AtomicBool>,
    /// the window shown (`status`'s `window`)
    shown: Arc<AtomicBool>,
    seen: Arc<Mutex<Seen>>,
    /// what the host sent the camera worker, by name
    sent: Arc<Mutex<Vec<&'static str>>>,
    /// what the host sent the capture worker, by name
    cap_sent: Arc<Mutex<Vec<&'static str>>>,
    /// whether the kept files' lock was still held when the camera worker acked letting go of the agents' queue,
    /// and when the host's `Lane(None)` came (acked or not)
    held_at_ack: Arc<Mutex<Option<bool>>>,
    held_at_unlane: Arc<Mutex<Option<bool>>>,
    /// a connect of the host's comes right behind one of the window's own (with the clock): the worker takes the
    /// window's, before the host saw it begin
    #[cfg_attr(not(unix), allow(dead_code))]
    first: Arc<AtomicBool>,
    /// the lane's acks (taking the agents' queue, letting go of it) kept from the host
    mute: Arc<AtomicBool>,
    /// the camera worker held up in a camera call: the host's `Lane(None)` never reaches it (its ack kept, alive), so
    /// it keeps the agents' queue
    stuck: Arc<AtomicBool>,
    /// the camera notes the window's capture worker was passed; while `deaf`, none (it learns nothing of a capture's
    /// end but by its own reads)
    notes: Arc<AtomicUsize>,
    deaf: Arc<AtomicBool>,
    /// the host's album sources held back from the camera worker meanwhile
    hold: Arc<AtomicBool>,
    /// the host's way to the camera worker and to the capture worker (through the counters)
    cam: Sender<Cmd>,
    cap: Sender<capture::Cmd>,
    w: Option<Worker>,
    /// the window's capture worker (its own commands go straight to it)
    cw: capture::Worker,
}

impl Window {
    fn new(name: &str, rate: u64, size: usize) -> Window {
        let dir =
            std::env::temp_dir().join(format!("x5desk-mcp-attached-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("window")).unwrap();
        let sim = sim::Sim::new(&sim::Opts {
            rate,
            size,
            dir: Some(dir.clone()),
            share: false,
        })
        .unwrap();
        let q: dl::Shared = Default::default();
        let (tap, auto) = (Taps::default(), Arc::new(AtomicBool::new(false)));
        // the window's capture screen: the camera's notes passed on to its worker (counted), its reports read
        let mut cw = capture::Worker::spawn(|| {});
        let (t2, notes, deaf) = (
            cw.tx.clone(),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (n2, d2) = (notes.clone(), deaf.clone());
        tap.lock().unwrap().notes = Some(Box::new(move |n: &link::Note| {
            if !d2.load(Relaxed) {
                n2.fetch_add(1, Relaxed);
                drop(t2.send(capture::Cmd::Note(n.clone())))
            }
        }));
        let crx = std::mem::replace(&mut cw.rx, mpsc::channel().1);
        std::thread::spawn(move || for _ in crx {});
        let mut w = Worker::spawn(
            sim.connect(),
            q.clone(),
            Cache::at(None),
            auto.clone(),
            false,
            tap.clone(),
            || {},
        );
        let _ = w.tx.send(Cmd::Plug(Plug::App));
        let seen = Arc::new(Mutex::new(Seen::default()));
        let rx = std::mem::replace(&mut w.rx, mpsc::channel().1);
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for u in rx {
                let mut s = s2.lock().unwrap();
                match u {
                    Up::Done(p) => s.done.push(p),
                    Up::Note(n, e) => s.notes.push((n, e)),
                    Up::Info(i) => s.info = i,
                    Up::Album(..) => s.albums += 1,
                    _ => {}
                }
            }
        });
        // what the host sends goes through here
        let (cam, prx) = mpsc::channel::<Cmd>();
        let (sent, held_at_ack) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(None)));
        let (held_at_unlane, first) =
            (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
        let (mute, stuck) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (k3, hold) = (stuck.clone(), Arc::new(AtomicBool::new(false)));
        let o3 = hold.clone();
        let (tx, s3, h3, m3, lock) = (
            w.tx.clone(),
            sent.clone(),
            held_at_ack.clone(),
            mute.clone(),
            dir.join("mcp-downloads.lock"),
        );
        let (u3, f3) = (held_at_unlane.clone(), first.clone());
        std::thread::spawn(move || {
            // the acks kept from the host (alive: it waits them out)
            let mut kept = vec![];
            for c in prx {
                let n = match &c {
                    Cmd::Disconnect => "disconnect",
                    Cmd::Quit => "quit",
                    Cmd::Connect { .. } => "connect",
                    Cmd::Wifi { .. } => "wifi",
                    Cmd::Source(_) => "source",
                    Cmd::Tee(_) => "tee",
                    Cmd::Lane(Some(_), _) => "lane",
                    Cmd::Lane(None, _) => "unlane",
                    Cmd::Ask { .. } => "ask",
                    Cmd::Refresh => "refresh",
                    Cmd::Want(_) => "want",
                    Cmd::Time => "time",
                    Cmd::Plug(_) => "plug",
                    Cmd::Watch(_) => "watch",
                    Cmd::Delete(_) => "delete",
                    Cmd::Fav(_) => "fav",
                    _ => "other",
                };
                // the kept files' lock when the lane is let go of (looked at before it is counted): the host's
                if let Cmd::Lane(None, _) = &c
                    && let Ok(f) = config::lock_file(&lock)
                {
                    let held = f.try_lock().is_err();
                    drop(f);
                    if let Ok(mut u) = u3.lock() {
                        *u = Some(held)
                    }
                }
                s3.lock().unwrap().push(n);
                while matches!(c, Cmd::Source(_)) && o3.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(10))
                }
                if matches!(c, Cmd::Connect { .. }) && f3.load(Relaxed) {
                    let _ = tx.send(Cmd::Connect { clock: true });
                }
                let c = match c {
                    // never reaches the worker
                    Cmd::Lane(None, ack) if k3.load(Relaxed) => {
                        kept.push(ack);
                        continue;
                    }
                    // kept from the host
                    Cmd::Lane(q, ack) if m3.load(Relaxed) => {
                        kept.push(ack);
                        Cmd::Lane(q, mpsc::channel().0)
                    }
                    // the ack looked at: the kept files' lock must still be the host's then
                    Cmd::Lane(None, ack) => {
                        let (mine, back) = mpsc::channel();
                        let (h3, lock) = (h3.clone(), lock.clone());
                        std::thread::spawn(move || {
                            if back.recv().is_ok() {
                                let f = config::lock_file(&lock).unwrap();
                                *h3.lock().unwrap() = Some(f.try_lock().is_err());
                                drop(f);
                                let _ = ack.send(());
                            }
                        });
                        Cmd::Lane(None, mine)
                    }
                    c => c,
                };
                if tx.send(c).is_err() {
                    break;
                }
            }
        });
        let (cap, crx) = mpsc::channel::<capture::Cmd>();
        let (cap_sent, ctx) = (Arc::new(Mutex::new(vec![])), cw.tx.clone());
        let s4 = cap_sent.clone();
        std::thread::spawn(move || {
            for c in crx {
                s4.lock().unwrap().push(match &c {
                    capture::Cmd::Cam(..) => "cam",
                    capture::Cmd::Follow(..) => "follow",
                    capture::Cmd::Tee(_) => "tee",
                    capture::Cmd::Ask { .. } => "ask",
                    capture::Cmd::Note(_) => "note",
                    _ => "other",
                });
                if ctx.send(c).is_err() {
                    break;
                }
            }
        });
        Window {
            sim,
            dir,
            q,
            tx: w.tx.clone(),
            tap,
            auto,
            uses: Arc::new(AtomicBool::new(false)),
            shown: Arc::new(AtomicBool::new(false)),
            seen,
            sent,
            cap_sent,
            held_at_ack,
            held_at_unlane,
            first,
            mute,
            stuck,
            notes,
            deaf,
            hold,
            cam,
            cap,
            w: Some(w),
            cw,
        }
    }

    /// A host attached to it with `tiers`, its agent folder, log and kept files in the window's dir.
    async fn attach(&self, tiers: &str) -> Arc<Host> {
        self.attach_with(Opts {
            tiers: Some(Source::Fixed(Tiers::parse(tiers).unwrap())),
            ..Default::default()
        })
        .await
    }

    /// A host attached to it with `o`, its agent folder, log and kept files in the window's dir.
    async fn attach_with(&self, o: Opts) -> Arc<Host> {
        self.try_attach(o).await.unwrap()
    }

    /// [`Window::attach_with`], or why not.
    async fn try_attach(&self, o: Opts) -> Result<Arc<Host>, String> {
        let u = self.uses.clone();
        Host::attach(
            Opts {
                dir: Some(self.dir.clone()),
                ..o
            },
            Attach {
                cam: self.cam.clone(),
                cap: self.cap.clone(),
                tap: self.tap.clone(),
                queue: dl::Ro::new(&self.q),
                auto: self.auto.clone(),
                sim: true,
                uses: Arc::new(move || u.load(Relaxed)),
                encoding: Arc::new(|| None),
                shown: self.shown.clone(),
                player: None,
            },
        )
        .await
    }

    /// The window watches the fake card: its album shows it when no camera is connected.
    async fn watch(&self) {
        let _ = self
            .tx
            .send(Cmd::Watch(disk::Watch::hook(vec![self.sim.card.clone()])));
        assert!(
            until(5.0, || !self.seen.lock().unwrap().info.disk.is_empty()).await,
            "the window sees the card"
        );
    }

    fn count(&self, c: u16) -> usize {
        cam::sim::count(&self.sim.fake, c)
    }

    fn sent(&self, n: &str) -> usize {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|x| **x == n)
            .count()
    }

    fn cap_sent(&self, n: &str) -> usize {
        (self.cap_sent.lock().unwrap().iter())
            .filter(|x| **x == n)
            .count()
    }

    /// The host sent the window's workers nothing of a host's own: no clock, bus, card watch or worker end, and never
    /// moved the window's capture worker to a session (it follows the camera worker's).
    fn quiet(&self) {
        let v = self.sent.lock().unwrap().clone();
        for n in ["time", "plug", "watch", "quit", "wifi", "other"] {
            assert!(!v.contains(&n), "{n}: {v:?}");
        }
        let v = self.cap_sent.lock().unwrap().clone();
        assert!(!v.contains(&"cam") && !v.contains(&"other"), "{v:?}");
    }

    fn conn(&self) -> Link {
        self.seen.lock().unwrap().info.conn
    }

    /// The window's own file of camera file `n`.
    fn mine(&self, n: &str) -> PathBuf {
        self.dir.join("window").join(n)
    }

    /// Queues camera file `n` in the window's own queue.
    fn download(&self, n: &str) -> PathBuf {
        let p = self.mine(n);
        self.q
            .lock()
            .unwrap()
            .add(&format!("/DCIM/Camera01/{n}"), p.clone());
        p
    }

    /// The window's queue's state of `p`.
    fn st(&self, p: &Path) -> Option<dl::St> {
        let q = self.q.lock().unwrap();
        q.v.iter().find(|d| d.dst == p).map(|d| d.st)
    }

    /// Empties the window's queue (a running download stopped first).
    async fn clear(&self) {
        {
            let mut q = self.q.lock().unwrap();
            for i in 0..q.v.len() {
                q.cancel(i)
            }
        }
        let run = || (self.q.lock().unwrap().v.iter()).any(|d| d.st == dl::St::Running);
        assert!(until(5.0, || !run()).await, "the window's download stopped");
        let mut q = self.q.lock().unwrap();
        while !q.v.is_empty() {
            q.remove(0)
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn connect(h: &Arc<Host>) -> Cli {
    connect_as(h, "test").await
}

async fn connect_as(h: &Arc<Host>, client: &str) -> Cli {
    let (a, b) = tokio::io::duplex(1 << 20);
    let (r, w) = tokio::io::split(b);
    let (hh, c) = (h.clone(), client.to_string());
    tokio::spawn(async move { hh.serve(r, w, &c, None).await });
    ().serve(a).await.unwrap()
}

/// The window's own connection ([`Host::serve_window`]).
async fn connect_window(h: &Arc<Host>) -> Cli {
    let (a, b) = tokio::io::duplex(1 << 20);
    let (r, w) = tokio::io::split(b);
    let hh = h.clone();
    tokio::spawn(async move { hh.serve_window(r, w).await });
    ().serve(a).await.unwrap()
}

/// A call's JSON, or its error text.
async fn call(c: &Peer<RoleClient>, name: &str, a: Value) -> Result<Value, String> {
    let p =
        CallToolRequestParams::new(name.to_string()).with_arguments(a.as_object().unwrap().clone());
    let r = c
        .call_tool(p)
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let t: Vec<String> = (r.content.iter())
        .filter_map(|c| c.as_text())
        .map(|t| t.text.clone())
        .collect();
    match r.is_error {
        Some(true) => Err(t.join("\n")),
        _ => Ok(r.structured_content.unwrap_or_default()),
    }
}

async fn ok(c: &Peer<RoleClient>, name: &str, a: Value) -> Value {
    call(c, name, a)
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

async fn err(c: &Peer<RoleClient>, name: &str, a: Value) -> String {
    match call(c, name, a).await {
        Ok(v) => panic!("{name} should fail: {v}"),
        Err(e) => e,
    }
}

async fn until(secs: f64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await
    }
    f()
}

/// The key of the album item with file `f`.
async fn key(c: &Peer<RoleClient>, f: &str) -> String {
    let l = ok(c, "album_list", json!({ "limit": 500 })).await;
    (l["items"].as_array().unwrap().iter())
        .find(|i| i["files"].as_array().unwrap().iter().any(|x| x == f))
        .unwrap_or_else(|| panic!("no item with {f}: {l}"))["key"]
        .as_str()
        .unwrap()
        .to_string()
}

fn log(w: &Window) -> String {
    std::fs::read_to_string(w.dir.join("mcp.log")).unwrap_or_default()
}

/// Nothing set the camera's clock.
fn clockless(w: &Window) {
    use pb::Setting::*;
    for (_, c, b) in w.sim.fake.lock().unwrap().log.iter() {
        if *c == code::WRITE_SETTINGS {
            let q = pb::WriteSettings::decode(&b[..]).unwrap();
            for t in [Clock, UtcOffset, Zone] {
                assert!(!q.keys.contains(&(t as i32)), "{t:?}: {q:?}");
            }
        }
    }
}

/// The tools over the window's workers: status says whose host it is (and whether the window is shown), an agent's
/// connect is its session (never the clock), the album and the camera's state from the copies of the window's
/// reports, the capture worker kept on the session by the host while the window is hidden, a capture asked through it
/// gets its outcome, and a card opened by an agent is what the window's album shows.
#[tokio::test(flavor = "multi_thread")]
async fn tools() {
    let w = Window::new("tools", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    assert_eq!(h.kind(), Kind::Window);
    assert!(h.memory().is_none());
    assert_eq!(
        *w.sent.lock().unwrap(),
        ["tee", "lane"],
        "its tee, then the lane, nothing else"
    );
    assert!(until(5.0, || !w.cap_sent.lock().unwrap().is_empty()).await);
    assert_eq!(w.cap_sent.lock().unwrap()[0], "tee");
    let c = connect(&h).await;
    let st = ok(&c, "status", json!({})).await;
    assert_eq!(st["host"]["kind"], "window", "{st}");
    let note = st["host"]["note"].as_str().unwrap();
    assert!(
        note.contains("auto-connect is off: a lost link ends an agent's session"),
        "{note}"
    );
    w.auto.store(true, Relaxed);
    let st = ok(&c, "status", json!({})).await;
    let note = st["host"]["note"].as_str().unwrap();
    assert!(
        note.contains("auto-connect is on: it also reconnects an agent's session"),
        "{note}"
    );
    w.auto.store(false, Relaxed);
    assert_eq!(st["host"]["simulated_camera"], true);
    // whether the window is shown, as it set it last
    assert_eq!(st["host"]["window"], json!({ "shown": false }), "{st}");
    w.shown.store(true, Relaxed);
    let st = ok(&c, "status", json!({})).await;
    assert_eq!(st["host"]["window"]["shown"], true, "{st}");
    assert!(st["host"]["jobs_note"].is_null(), "{st}");
    assert!(st["camera"]["session"].is_null(), "not connected: {st}");

    let s = ok(&c, "camera_connect", json!({})).await;
    assert_eq!(
        (s["connection"].as_str(), s["session"].as_str()),
        (Some("on"), Some("an agent's (camera_connect)")),
        "{s}"
    );
    assert!(
        until(5.0, || w.conn() == Link::On).await,
        "the window's own reports say so too"
    );
    assert!(log(&w).contains("camera: connected"), "{}", log(&w));
    let l = ok(&c, "album_list", json!({})).await;
    assert!(l["total"].as_u64().unwrap() > 0, "{l}");
    let cs = ok(&c, "camera_status", json!({})).await;
    assert_eq!(cs["session"], "an agent's (camera_connect)");
    let st = ok(&c, "status", json!({})).await;
    assert_eq!(
        st["camera"]["session"], "an agent's (camera_connect)",
        "{st}"
    );
    // a thumbnail: asked of the window's worker, back through the copy of its reports
    let k = key(&c, "IMG_20260116_174103_00_620.jpg").await;
    let p = CallToolRequestParams::new("album_thumbnail")
        .with_arguments(json!({ "key": k }).as_object().unwrap().clone());
    let r = c.call_tool(p).await.unwrap();
    assert!(
        r.is_error != Some(true) && r.content.iter().any(|x| x.as_image().is_some()),
        "{r:?}"
    );
    // the window never sent its capture worker the session: the host's following did
    let cap = ok(&c, "capture_status", json!({})).await;
    assert_eq!(cap["mode"]["name"], "PHOTO_SINGLE", "{cap}");
    let n = w.count(code::TAKE_PHOTO);
    let p = ok(&c, "capture_photo", json!({ "self_timer": false })).await;
    assert!(p["file"].as_str().unwrap().ends_with(".insp"), "{p}");
    assert_eq!(w.count(code::TAKE_PHOTO), n + 1);
    let mine = format!("capture: photo taken {}", p["uri"].as_str().unwrap());
    assert!(log(&w).contains(&mine), "the agent's: {}", log(&w));
    // the window's own photo (straight to its capture worker): in the host's notes, not in its log
    let _ = w.cw.tx.send(capture::Cmd::Shoot);
    let theirs = || {
        h.with(|s| {
            (s.notes.iter())
                .find(|n| n.1.starts_with("capture: photo taken") && n.1 != mine)
                .map(|n| n.1.clone())
        })
    };
    assert!(
        until(10.0, || theirs().is_some()).await,
        "the window's photo"
    );
    assert_eq!(w.count(code::TAKE_PHOTO), n + 2);
    assert!(!log(&w).contains(&theirs().unwrap()), "{}", log(&w));
    let m = ok(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" })).await;
    assert_eq!(m["mode"], "VIDEO_NORMAL");

    // a card: the window's album follows
    w.watch().await;
    let card = w.sim.card.display().to_string();
    ok(&c, "card_open", json!({ "path": card })).await;
    assert!(
        until(5.0, || w.seen.lock().unwrap().info.src.as_deref()
            == Some(w.sim.card.as_path()))
        .await
    );
    ok(&c, "card_close", json!({})).await;
    assert!(until(5.0, || w.seen.lock().unwrap().info.src.is_none()).await);
    clockless(&w);
    assert!(w.cap_sent("follow") > 0 && w.cap_sent("ask") >= 2);
    h.shutdown().await;
    w.quiet();
}

/// An agent's download runs on the window's camera worker beside the window's own: its file lands in the agent
/// folder byte-identical, never in the window's reports; the window's own download is the window's alone, not in
/// the host's log.
#[tokio::test(flavor = "multi_thread")]
async fn downloads() {
    let w = Window::new("downloads", 4_000_000, 1_000_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let vid = key(&c, "VID_20260116_152935_00_603.insv").await;
    let mine = w.download("IMG_20260116_174103_00_620.jpg");
    let j = ok(&c, "album_download", json!({ "keys": [vid] })).await;
    let r = ok(&c, "job_wait", json!({ "job": j["job"], "wait_s": 30 })).await;
    assert_eq!(r["state"], "done", "{r}");
    let fake = w.sim.fake.lock().unwrap().data.clone();
    let mut agent = vec![];
    for f in r["files"].as_array().unwrap() {
        let p = PathBuf::from(f["path"].as_str().unwrap());
        assert!(p.starts_with(h.agent()), "{}", p.display());
        let n = p.file_name().unwrap().to_str().unwrap();
        assert_eq!(
            std::fs::read(&p).unwrap(),
            **fake.get(&format!("/DCIM/Camera01/{n}")).unwrap(),
            "{n}"
        );
        agent.push(p)
    }
    assert!(until(10.0, || w.seen.lock().unwrap().done.contains(&mine)).await);
    let done = w.seen.lock().unwrap().done.clone();
    assert!(
        agent.iter().all(|p| !done.contains(p)),
        "the agents' files never in the window's reports: {done:?}"
    );
    let l = log(&w);
    for p in &agent {
        assert!(l.contains(&format!("downloaded {}", p.display())), "{l}");
    }
    assert!(!l.contains(&mine.display().to_string()), "{l}");
    h.shutdown().await;
}

/// An agent's delete over the window's worker: refused for items the window downloads (queued, running or paused),
/// nothing sent; one the window downloaded counted verified, not one whose file changed since; the window's own
/// favourite flags and an agent's, and the window's own delete and an agent's, interleaved, each with its own outcome
/// (the window's note never taken for the agent's); the agent's outcomes in camera_status's notes and the host's log,
/// the window's not in the log.
#[tokio::test(flavor = "multi_thread")]
async fn deletes() {
    let w = Window::new("deletes", 20_000, 1_000_000);
    let h = w.attach("read,local,camera,delete,untested").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let v = key(&c, "VID_20260116_152935_00_603.insv").await;
    let x = key(&c, "VID_20260117_141148_00_635.insv").await;
    let a = key(&c, "IMG_20260116_174103_00_620.jpg").await;
    let b = key(&c, "IMG_20260116_175112_00_621.jpg").await;
    let lone = key(&c, "LRV_20260503_190639_01_710.lrv").await;
    // the window's queue: one running, one queued, one paused
    let run = w.download("VID_20260116_152935_00_603.insv");
    assert!(until(10.0, || w.st(&run) == Some(dl::St::Running)).await);
    let queued = w.download("VID_20260117_141148_00_635.insv");
    let paused = w.download("IMG_20260116_175112_00_621.jpg");
    {
        let mut q = w.q.lock().unwrap();
        let i = q.v.iter().position(|d| d.dst == paused).unwrap();
        q.cancel(i)
    }
    assert_eq!(
        (w.st(&queued), w.st(&paused)),
        (Some(dl::St::Queued), Some(dl::St::Paused))
    );
    let n = w.count(code::DELETE_FILES);
    for k in [&v, &x, &b] {
        let e = err(&c, "camera_delete", json!({ "keys": [k, lone] })).await;
        assert!(
            e.contains("x5desk's window is downloading these") && e.contains(k.as_str()),
            "{e}"
        );
    }
    assert_eq!(w.count(code::DELETE_FILES), n, "nothing sent");
    w.clear().await;

    // what the window downloaded, at the camera's size: verified; an item one of whose files grew since: not
    let got = w.download("IMG_20260116_174103_00_620.jpg");
    let other = w.download("IMG_20260116_175112_00_621.jpg");
    let grew = w.download("IMG_20260116_175112_00_621.dng");
    let done = |p: &PathBuf| w.st(p) == Some(dl::St::Done);
    assert!(until(30.0, || done(&got) && done(&other) && done(&grew)).await);
    std::fs::OpenOptions::new()
        .append(true)
        .open(&grew)
        .unwrap()
        .write_all(b"x")
        .unwrap();
    let r = ok(
        &c,
        "camera_delete",
        json!({ "keys": [a, b, lone], "downloaded_only": true }),
    )
    .await;
    assert_eq!(
        r["deleted"],
        json!([{ "key": a, "local": "verified" }]),
        "{r}"
    );
    assert_eq!(
        r["kept_not_downloaded"],
        json!([{ "key": b, "local": "none" }, { "key": lone, "local": "none" }])
    );

    // the window's favourite flag (one file) first, slow; the agent's (two) behind it gets its own outcome
    let bj = "/DCIM/Camera01/IMG_20260116_175112_00_621.jpg".to_string();
    w.sim
        .fake
        .lock()
        .unwrap()
        .slow
        .insert(code::SET_FAVORITES, Duration::from_millis(1500));
    let n = w.count(code::SET_FAVORITES);
    let _ = w.tx.send(Cmd::Fav(vec![(bj, true)]));
    assert!(until(5.0, || w.count(code::SET_FAVORITES) > n).await);
    let r = ok(
        &c,
        "camera_favourite",
        json!({ "keys": [v, x], "on": true }),
    )
    .await;
    assert_eq!(r["note"], "favorite flag set on 2 files", "{r}");
    let notes = w.seen.lock().unwrap().notes.clone();
    assert!(
        notes.contains(&("favorite flag set on 1 files".into(), false)),
        "the window's own: {notes:?}"
    );
    w.sim.fake.lock().unwrap().slow.clear();

    // the window's delete (three files) first, slow; the agent's (two) waits behind it on the worker, sent while the
    // window's runs, and gets its own outcome
    w.sim
        .fake
        .lock()
        .unwrap()
        .slow
        .insert(code::DELETE_FILES, Duration::from_millis(1500));
    let n = w.count(code::DELETE_FILES);
    let _ = w.tx.send(Cmd::Delete(vec![
        "/DCIM/Camera01/IMG_20260116_175112_00_621.jpg".into(),
        "/DCIM/Camera01/IMG_20260116_175112_00_621.dng".into(),
        "/DCIM/Camera01/LRV_20260503_190639_01_710.lrv".into(),
    ]));
    assert!(until(5.0, || w.count(code::DELETE_FILES) > n).await);
    let asks = w.sent("ask");
    let t = tokio::spawn({
        let (c, x) = (c.peer().clone(), x.clone());
        async move { ok(&c, "camera_delete", json!({ "keys": [x] })).await }
    });
    assert!(until(5.0, || w.sent("ask") > asks).await);
    let mine = ("deleted 3 of 3 files".to_string(), false);
    assert!(
        !w.seen.lock().unwrap().notes.contains(&mine),
        "the agent's asked while the window's ran"
    );
    let r = t.await.unwrap();
    assert_eq!(r["deleted"], json!([{ "key": x, "local": "none" }]), "{r}");
    assert_eq!(r["not_deleted"], json!([]), "{r}");
    assert_eq!(r["note"], "deleted 2 of 2 files", "{r}");
    assert!(
        w.seen.lock().unwrap().notes.contains(&mine),
        "the window's own"
    );
    let left = w.sim.fake.lock().unwrap().uris.clone();
    assert!(
        left.iter()
            .all(|u| !u.contains("_621.") && !u.contains("_635") && !u.contains("_710")),
        "{left:?}"
    );
    // the agent's outcomes in camera_status's notes (as the pump noted them)
    let cs = ok(&c, "camera_status", json!({})).await;
    let texts: Vec<&str> = (cs["notes"].as_array().unwrap().iter())
        .map(|n| n["text"].as_str().unwrap())
        .collect();
    for t in [
        "favorite flag set on 2 files",
        "deleted 2 of 2 files",
        "deleted 1 of 1 files",
    ] {
        assert!(texts.contains(&t), "{t}: {texts:?}");
    }
    // the window's notes stay out of the host's log; the agent's outcomes are in, once each
    let l = log(&w);
    assert!(l.contains("test deletes 2 files"), "{l}");
    assert_eq!(l.matches("camera: deleted 2 of 2 files").count(), 1, "{l}");
    assert_eq!(l.matches("camera: deleted 1 of 1 files").count(), 1, "{l}");
    assert_eq!(
        l.matches("camera: favorite flag set on 2 files").count(),
        1,
        "{l}"
    );
    assert!(
        !l.contains("deleted 3 of 3") && !l.contains("set on 1 files"),
        "{l}"
    );
    h.shutdown().await;
    w.quiet();
}

/// A stopped agent's delete. By a recording begun (the session stays): its last round's answered files are judged
/// on the album the worker lists once the recording ended, so what the answer calls deleted is what the camera no
/// longer has (a file the camera answered for but kept is not deleted); while the recording goes on nothing is listed
/// (none asked for), and the answer says what is gone is not known. By the window's Disconnect: not known either.
#[tokio::test(flavor = "multi_thread")]
async fn stopped_delete() {
    let w = Window::new("stopped", 50_000_000, 200_000);
    let h = w.attach("read,local,camera,delete").await;
    let c = connect(&h).await;
    // 25 photos more, an item each; the camera answers for the fourth but keeps it
    let names: Vec<String> = (0..25)
        .map(|i| format!("IMG_20260301_1200{i:02}_00_{:03}.jpg", 800 + i))
        .collect();
    {
        let mut f = w.sim.fake.lock().unwrap();
        for n in &names {
            let u = format!("/DCIM/Camera01/{n}");
            f.data.insert(u.clone(), Arc::new(vec![7; 1000]));
            f.uris.push(u)
        }
        f.stuck.insert(format!("/DCIM/Camera01/{}", names[3]), 2);
    }
    ok(&c, "camera_connect", json!({})).await;
    let mut keys = vec![];
    for n in &names {
        keys.push(key(&c, n).await)
    }
    let link = || w.sim.fake.lock().unwrap().link.clone().unwrap();
    let state = |s: pb::CaptureState| {
        w.sim.fake.lock().unwrap().cap = s as i32;
        let n = pb::CaptureNote {
            state: s as i32,
            ..Default::default()
        };
        link().note(8208, &n.encode_to_vec())
    };
    let slow = || {
        w.sim
            .fake
            .lock()
            .unwrap()
            .slow
            .insert(code::DELETE_FILES, Duration::from_millis(600))
    };
    let refresh = w.sent("refresh");
    // a delete stopped by a recording begun while its first request runs; asked for no listing, it gets the one the
    // worker makes once the recording ended
    slow();
    let n = w.count(code::DELETE_FILES);
    let t = tokio::spawn({
        let (c, k) = (c.peer().clone(), keys.clone());
        async move { call(&c, "camera_delete", json!({ "keys": k })).await }
    });
    assert!(until(10.0, || w.count(code::DELETE_FILES) > n).await);
    state(pb::CaptureState::Recording);
    assert!(
        until(10.0, || h.with(|s| s.deleting.is_none())).await,
        "its outcome came"
    );
    state(pb::CaptureState::Idle);
    let e = t.await.unwrap().expect_err("stopped");
    assert!(
        e.contains("delete: stopped after 10 of 25 files: the camera started recording"),
        "{e}"
    );
    let v: Value = serde_json::from_str(e.split_once('\n').unwrap().1).unwrap();
    let left = w.sim.fake.lock().unwrap().uris.clone();
    let gone: Vec<&String> = (keys.iter().zip(&names))
        .filter(|(_, n)| !left.iter().any(|u| u.ends_with(n.as_str())))
        .map(|x| x.0)
        .collect();
    assert_eq!(gone.len(), 9, "{left:?}");
    let deleted: Vec<&str> = (v["deleted"].as_array().unwrap().iter())
        .map(|x| x["key"].as_str().unwrap())
        .collect();
    assert_eq!(deleted, gone, "{v}");
    let rest: Vec<String> = (v["not_deleted"].as_array().unwrap().iter())
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    assert_eq!(rest.len(), 16, "{v}");
    assert!(rest.contains(&keys[3]), "answered for, kept: {v}");
    assert!(!v["note"].as_str().unwrap().contains("not known"), "{v}");

    // stopped likewise, the recording going on: nothing listed meanwhile, what is gone is not known
    let n = w.count(code::DELETE_FILES);
    let t = tokio::spawn({
        let (c, k) = (c.peer().clone(), rest.clone());
        async move { call(&c, "camera_delete", json!({ "keys": k })).await }
    });
    assert!(until(10.0, || w.count(code::DELETE_FILES) > n).await);
    state(pb::CaptureState::Recording);
    let e = t.await.unwrap().expect_err("stopped");
    assert!(
        e.contains("stopped after 10 of 16 files: the camera started recording")
            && e.contains("what is gone is not known"),
        "{e}"
    );
    assert_eq!(w.sent("refresh"), refresh, "no listing asked for");
    let quiet = "the camera is recording: its files are listed once it stops";
    assert!(
        !(w.seen.lock().unwrap().notes.iter()).any(|n| n.0 == quiet),
        "no note of a listing put off"
    );
    let a0 = h.with(|s| s.albums);
    state(pb::CaptureState::Idle);
    assert!(
        until(10.0, || h.with(|s| s.albums > a0)).await,
        "listed once it stopped"
    );

    // the window's Disconnect stops the next: what is gone is not known
    let have = w.sim.fake.lock().unwrap().uris.clone();
    let rest: Vec<String> = (keys.iter().zip(&names))
        .filter(|(k, n)| **k != keys[3] && have.iter().any(|u| u.ends_with(n.as_str())))
        .map(|x| x.0.clone())
        .collect();
    assert_eq!(rest.len(), 6, "{have:?}");
    let n = w.count(code::DELETE_FILES);
    let t = tokio::spawn({
        let c = c.peer().clone();
        async move { call(&c, "camera_delete", json!({ "keys": rest })).await }
    });
    assert!(until(10.0, || w.count(code::DELETE_FILES) > n).await);
    let _ = w.tx.send(Cmd::Disconnect);
    let e = t.await.unwrap().expect_err("stopped");
    assert!(
        e.contains("stopped after")
            && e.contains("disconnected")
            && e.contains("what is gone is not known"),
        "{e}"
    );
    h.shutdown().await;
}

/// `camera_release` leaves the session while the window uses it (its callback; a download of its own queued, here
/// behind an agent's running on the lane, or running; its own delete running; its own connect, from its opening until
/// its clock sync is answered) and ends it once nothing of the window's does.
#[tokio::test(flavor = "multi_thread")]
async fn release() {
    let w = Window::new("release", 20_000, 1_000_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let kept = |r: &Value| {
        r["connection"] == "on"
            && r["note"] == "x5desk's window still uses the camera; it stays connected"
    };
    w.uses.store(true, Relaxed);
    let r = ok(&c, "camera_release", json!({})).await;
    assert!(kept(&r), "{r}");
    w.uses.store(false, Relaxed);
    // an agent's download runs on the lane: the window's waits for its end, queued
    let vid = key(&c, "VID_20260116_152935_00_603.insv").await;
    let j = ok(&c, "album_download", json!({ "keys": [vid] })).await;
    let part = PathBuf::from(format!("{}.part", j["files"][0]["path"].as_str().unwrap()));
    assert!(until(10.0, || part.metadata().is_ok_and(|m| m.len() > 0)).await);
    let q = w.download("VID_20260117_141148_00_635.insv");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(w.st(&q), Some(dl::St::Queued));
    let r = ok(&c, "camera_release", json!({})).await;
    assert!(kept(&r), "queued: {r}");
    assert_eq!(w.st(&q), Some(dl::St::Queued), "queued all along");
    ok(&c, "job_cancel", json!({ "job": j["job"] })).await;
    assert!(until(10.0, || w.st(&q) == Some(dl::St::Running)).await);
    let r = ok(&c, "camera_release", json!({})).await;
    assert!(kept(&r), "running: {r}");
    assert_eq!(w.sent("disconnect"), 0);
    w.clear().await;
    // the window's own delete running (a request answered after 1.5 s)
    let slow = |v: &[(u16, u64)]| {
        let m = v.iter().map(|&(c, ms)| (c, Duration::from_millis(ms)));
        w.sim.fake.lock().unwrap().slow = m.collect()
    };
    slow(&[(code::DELETE_FILES, 1500)]);
    let lrv = "/DCIM/Camera01/LRV_20260503_190639_01_710.lrv".to_string();
    let _ = w.tx.send(Cmd::Delete(vec![lrv]));
    assert!(
        until(5.0, || h.with(|s| s.info.acting)).await,
        "the window's delete runs"
    );
    let r = ok(&c, "camera_release", json!({})).await;
    assert!(kept(&r), "its delete: {r}");
    let gone = ("deleted 1 of 1 files".to_string(), false);
    assert!(until(10.0, || w.seen.lock().unwrap().notes.contains(&gone)).await);
    assert!(until(5.0, || h.with(|s| !s.info.acting)).await);
    slow(&[]);
    assert_eq!(w.sent("disconnect"), 0);
    let r = ok(&c, "camera_release", json!({})).await;
    assert_eq!(r["connection"], "off", "{r}");
    assert_eq!(w.sent("disconnect"), 1);
    assert!(until(5.0, || w.conn() == Link::Off).await);
    assert!(log(&w).contains("camera: disconnected"), "{}", log(&w));

    // the window's own connect (with the clock): opening (its identity and settings read slowly), then the session up
    // reading its capture state and syncing the clock (answered slowly): the window's until its clock is answered
    slow(&[
        (code::READ_SETTINGS, 800),
        (code::CAPTURE_STATUS, 800),
        (code::WRITE_SETTINGS, 800),
    ]);
    let _ = w.tx.send(Cmd::Connect { clock: true });
    assert!(until(5.0, || h.with(|s| s.info.conn == Link::Connecting)).await);
    let r = ok(&c, "camera_release", json!({})).await;
    assert_eq!(
        (r["connection"].as_str(), r["note"].as_str()),
        (
            Some("connecting"),
            Some("x5desk's window is connecting the camera; its connect goes on")
        ),
        "{r}"
    );
    assert!(until(10.0, || h.with(|s| s.info.conn == Link::On)).await);
    let r = ok(&c, "camera_release", json!({})).await;
    assert!(kept(&r), "its capture state and clock: {r}");
    assert!(until(10.0, || h.with(|s| !s.info.acting)).await);
    slow(&[]);
    let clocked =
        || (w.seen.lock().unwrap().notes.iter()).any(|n| n.0.contains("camera clock set to"));
    assert!(
        until(5.0, clocked).await,
        "the window's connect went through"
    );
    assert_eq!((w.sent("disconnect"), w.conn()), (1, Link::On));
    let r = ok(&c, "camera_release", json!({})).await;
    assert_eq!(r["connection"], "off", "{r}");
    assert_eq!(w.sent("disconnect"), 2);
    h.shutdown().await;
}

/// An attached host never releases the camera for idleness, whatever `Opts::idle` says: the window's session.
#[tokio::test(flavor = "multi_thread")]
async fn never_idle() {
    let w = Window::new("idle", 50_000_000, 200_000);
    let h = w
        .attach_with(Opts {
            tiers: Some(Source::Fixed(Tiers::parse("read,local,camera").unwrap())),
            idle: Duration::from_millis(200),
            ..Default::default()
        })
        .await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(w.conn(), Link::On);
    assert_eq!(w.sent("disconnect"), 0);
    assert!(!log(&w).contains("released the camera"), "{}", log(&w));
    h.shutdown().await;
}

/// `camera_connect` while connected leaves the window's album where it is (a card); the session an agent opened
/// stays the agent's across the window's auto-connect after a lost link, and ends with a Disconnect (the window's
/// own connect then is the window's), or when the window connects itself after a lost link (it sets the clock); an
/// agent's recording whose link was lost may still run in the camera, which capture_status says.
#[tokio::test(flavor = "multi_thread")]
async fn sessions() {
    let w = Window::new("sessions", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    // the window connected itself (with the clock) and shows the card
    let _ = w.tx.send(Cmd::Connect { clock: true });
    assert!(until(10.0, || w.conn() == Link::On).await);
    w.watch().await;
    let _ = w.tx.send(Cmd::Source(Some(w.sim.card.clone())));
    assert!(until(5.0, || w.seen.lock().unwrap().info.src.is_some()).await);
    let r = ok(&c, "camera_connect", json!({})).await;
    assert_eq!(r["session"], "x5desk's window's", "{r}");
    let note = r["note"].as_str().unwrap();
    assert!(
        note.starts_with("connected already; the album shows the card"),
        "{note}"
    );
    assert_eq!(w.sent("source"), 0, "no Source sent");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(w.seen.lock().unwrap().info.src.is_some(), "still the card");
    let _ = w.tx.send(Cmd::Source(None));
    let _ = w.tx.send(Cmd::Disconnect);
    assert!(until(5.0, || w.conn() == Link::Off).await);

    // the agent's session, and its reconnect after a lost link (the window's auto-connect)
    w.auto.store(true, Relaxed);
    ok(&c, "camera_connect", json!({})).await;
    let at = h.with(|s| s.agent.clone()).expect("the agent's");
    assert_eq!(at.serial, "SIM0001");
    let l = w.sim.fake.lock().unwrap().link.clone().unwrap();
    l.unplug();
    assert!(until(5.0, || w.conn() == Link::Off).await);
    assert!(until(10.0, || w.conn() == Link::On).await, "reconnected");
    let cs = ok(&c, "camera_status", json!({})).await;
    assert_eq!(cs["session"], "an agent's (camera_connect)", "{cs}");
    let now = h.with(|s| s.agent.clone()).unwrap();
    assert!(
        now.serial == at.serial && now.sid > at.sid,
        "{at:?} {now:?}"
    );
    // the window's Disconnect ends it; its own connect is its own
    let _ = w.tx.send(Cmd::Disconnect);
    assert!(until(5.0, || w.conn() == Link::Off).await);
    assert!(until(5.0, || h.with(|s| s.agent.is_none())).await);
    let _ = w.tx.send(Cmd::Connect { clock: true });
    assert!(until(10.0, || w.conn() == Link::On).await);
    let cs = ok(&c, "camera_status", json!({})).await;
    assert_eq!(cs["session"], "x5desk's window's", "{cs}");

    // an agent's session whose link is lost and not back (auto-connect off), then the window's own connect: the
    // window's session
    w.auto.store(false, Relaxed);
    let _ = w.tx.send(Cmd::Disconnect);
    assert!(until(5.0, || w.conn() == Link::Off).await);
    ok(&c, "camera_connect", json!({})).await;
    let l = w.sim.fake.lock().unwrap().link.clone().unwrap();
    l.unplug();
    assert!(until(5.0, || w.conn() == Link::Off).await);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(h.with(|s| s.agent.is_some()), "a lost link keeps it");
    let _ = w.tx.send(Cmd::Connect { clock: true });
    assert!(until(10.0, || w.conn() == Link::On).await);
    assert!(until(5.0, || h.with(|s| s.agent.is_none())).await);
    let cs = ok(&c, "camera_status", json!({})).await;
    assert_eq!(cs["session"], "x5desk's window's", "{cs}");

    // an agent's recording, the link lost and not back: it may still run in the camera
    ok(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" })).await;
    ok(&c, "capture_record", json!({ "action": "start" })).await;
    let l = w.sim.fake.lock().unwrap().link.clone().unwrap();
    l.unplug();
    assert!(until(5.0, || w.conn() == Link::Off).await);
    let e = err(&c, "capture_status", json!({})).await;
    assert!(e.contains("may still run in the camera"), "{e}");
    assert!(h.recording().is_some() && !h.unfinished().is_empty());
    // the window's connects (with the clock) stay out of the host's log, the agent's are in
    let l = log(&w);
    assert!(
        !l.contains("camera clock set to") && l.contains("camera: connected"),
        "{l}"
    );
    h.shutdown().await;
    w.quiet();
}

/// The window's Disconnect question: `Host::stop_own` stops the agent's recording, and the Disconnect sent at once
/// after it leaves nothing of it behind (no recording for the quit question, the plain not-connected answers,
/// `camera_release` free); a camera that shuts down while an agent records ends the recording too. Both also when the
/// camera's capture report of it does not come (the window's capture worker deaf to the camera's notes: the session
/// closed first).
#[tokio::test(flavor = "multi_thread")]
async fn stop_then_disconnect() {
    let w = Window::new("stopdis", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    ok(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" })).await;
    ok(&c, "capture_record", json!({ "action": "start" })).await;
    assert!(h.recording().is_some());
    assert!(until(5.0, || h.with(mcp::host::capturing)).await);
    w.deaf.store(true, Relaxed);
    let stops = w.count(code::STOP_RECORDING);
    let h2 = h.clone();
    let l = tokio::task::spawn_blocking(move || h2.stop_own())
        .await
        .unwrap();
    let _ = w.tx.send(Cmd::Disconnect);
    assert!(
        l.as_deref()
            .is_some_and(|l| l.starts_with("stopped the recording this host started")),
        "{l:?}"
    );
    assert_eq!(w.count(code::STOP_RECORDING), stops + 1);
    assert!(h.recording().is_none() && h.unfinished().is_empty());
    assert!(until(5.0, || w.conn() == Link::Off).await);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(h.recording().is_none() && h.unfinished().is_empty());
    let e = err(&c, "capture_status", json!({})).await;
    assert_eq!(
        e,
        "the camera is not connected: camera_connect connects it (camera tier)"
    );
    let r = ok(&c, "camera_release", json!({})).await;
    assert_eq!(r["connection"], "off", "{r}");
    assert_eq!(h.stop_own(), None, "nothing to stop");

    // a camera that shuts down while an agent records: it records no more
    w.deaf.store(false, Relaxed);
    let _ = w.tx.send(Cmd::Connect { clock: true });
    assert!(until(10.0, || w.conn() == Link::On).await);
    ok(&c, "capture_record", json!({ "action": "start" })).await;
    assert!(h.recording().is_some());
    assert!(until(5.0, || h.with(mcp::host::capturing)).await);
    w.deaf.store(true, Relaxed);
    let l = w.sim.fake.lock().unwrap().link.clone().unwrap();
    l.note(8197, &pb::ShutdownNote::default().encode_to_vec());
    assert!(until(5.0, || w.conn() == Link::Off).await);
    assert!(until(5.0, || h.recording().is_none()).await);
    let e = err(&c, "capture_status", json!({})).await;
    assert_eq!(
        e,
        "the camera is not connected: camera_connect connects it (camera tier)"
    );
    h.shutdown().await;
}

/// The window's Stop: every unfinished agents' download cancelled at once (its partial file kept), none left for a
/// quit to end.
#[tokio::test(flavor = "multi_thread")]
async fn stop_jobs() {
    let w = Window::new("stop", 20_000, 1_000_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let vid = key(&c, "VID_20260116_152935_00_603.insv").await;
    let photo = key(&c, "IMG_20260116_174103_00_620.jpg").await;
    let j = ok(&c, "album_download", json!({ "keys": [vid] })).await;
    let k = ok(&c, "album_download", json!({ "keys": [photo] })).await;
    let part = PathBuf::from(format!("{}.part", j["files"][0]["path"].as_str().unwrap()));
    assert!(until(10.0, || part.metadata().is_ok_and(|m| m.len() > 0)).await);
    assert_eq!(h.stop_jobs(), 2);
    for x in [&j, &k] {
        let s = ok(&c, "job_wait", json!({ "job": x["job"], "wait_s": 5 })).await;
        assert_eq!(s["state"], "cancelled", "{s}");
    }
    assert!(part.exists(), "its partial file stays");
    assert!(h.unfinished().is_empty());
    assert_eq!(h.stop_jobs(), 0, "nothing left");
    assert!(log(&w).contains("x5desk's window stopped agents' jobs: 2"));
    h.shutdown().await;
}

/// An agent's photo is being taken (`Host::shooting`, the window's Capture screen says so) from its shutter's ask
/// until the camera answered it, not before nor after, and during its self-timer; another capture command (a mode
/// switch, while the camera has yet to answer it) is none; the window's own photo, straight to its capture worker, is
/// none either.
#[tokio::test(flavor = "multi_thread")]
async fn shooting() {
    let w = Window::new("shooting", 50_000_000, 200_000);
    let h = w.attach("read,local,camera,untested").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let slow = |k, ms| {
        let mut f = w.sim.fake.lock().unwrap();
        f.slow.insert(k, Duration::from_millis(ms));
    };
    // the mode switch's answer slow: none while it waits for it
    ok(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" })).await;
    slow(code::WRITE_SETTINGS, 1500);
    let n = w.count(code::WRITE_SETTINGS);
    let c2 = c.peer().clone();
    let m =
        tokio::spawn(
            async move { ok(&c2, "capture_mode", json!({ "mode": "PHOTO_SINGLE" })).await },
        );
    assert!(until(5.0, || w.count(code::WRITE_SETTINGS) > n).await);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!m.is_finished(), "the mode switch still waits");
    assert!(!h.shooting(), "a mode switch");
    m.await.unwrap();
    slow(code::WRITE_SETTINGS, 0);
    assert!(!h.shooting(), "a mode switch");
    let slow = |ms| slow(code::TAKE_PHOTO, ms);
    slow(1500);
    let n = w.count(code::TAKE_PHOTO);
    let _ = w.cw.tx.send(capture::Cmd::Shoot);
    assert!(until(5.0, || w.count(code::TAKE_PHOTO) > n).await);
    assert!(!h.shooting(), "the window's own photo");
    // the camera answers the window's photo first: the agent's shutter waits its turn (the act lock is the host's)
    tokio::time::sleep(Duration::from_millis(1700)).await;
    let c2 = c.peer().clone();
    let p =
        tokio::spawn(async move { ok(&c2, "capture_photo", json!({ "self_timer": false })).await });
    assert!(
        until(5.0, || h.shooting()).await,
        "the agent's shutter asked"
    );
    let t0 = Instant::now();
    let p = p.await.unwrap();
    assert!(p["file"].as_str().is_some(), "{p}");
    assert!(
        t0.elapsed() >= Duration::from_millis(500),
        "it took the slow answer"
    );
    assert!(!h.shooting(), "answered");
    slow(0);
    // its self-timer: from its start, before the shutter is asked
    ok(
        &c,
        "capture_set",
        json!({ "key": "photography_self_timer", "value": 2 }),
    )
    .await;
    let n = w.count(code::TAKE_PHOTO);
    let c2 = c.peer().clone();
    let p = tokio::spawn(async move { ok(&c2, "capture_photo", json!({})).await });
    assert!(until(1.5, || h.shooting()).await, "during the self-timer");
    assert_eq!(w.count(code::TAKE_PHOTO), n, "the shutter not asked yet");
    let p = p.await.unwrap();
    assert_eq!(p["self_timer_s"], 2, "{p}");
    assert!(!h.shooting(), "answered");
    h.shutdown().await;
}

/// The card an agent's `card_open` showed (`Host::opened`: the window's Library says so): none for a card the camera
/// worker showed by itself (mounted while no camera is connected); the card once an agent opened it, also when the
/// album showed it already; none after its `card_close`, once the window's own pick shows another source, and when the
/// window shows that card again itself.
#[tokio::test(flavor = "multi_thread")]
async fn opened() {
    let w = Window::new("opened", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    let card = w.sim.card.clone();
    let shown = |p: Option<&Path>| w.seen.lock().unwrap().info.src.as_deref() == p;
    let both = |p: Option<&Path>| shown(p) && h.with(|s| s.info.src.as_deref() == p);
    w.watch().await;
    assert!(
        until(5.0, || both(Some(&card))).await,
        "shown by the worker"
    );
    assert_eq!(h.opened(), None, "the worker's own");
    let path = card.display().to_string();
    ok(&c, "card_open", json!({ "path": path })).await;
    assert_eq!(h.opened().as_deref(), Some(card.as_path()), "shown already");
    ok(&c, "card_close", json!({})).await;
    assert_eq!(h.opened(), None);
    ok(&c, "card_open", json!({ "path": path })).await;
    assert_eq!(h.opened().as_deref(), Some(card.as_path()));
    // the window's own picks: the camera's album, then that card again
    let _ = w.tx.send(Cmd::Source(None));
    assert!(until(5.0, || both(None)).await);
    assert_eq!(h.opened(), None, "the window's pick");
    let _ = w.tx.send(Cmd::Source(Some(card.clone())));
    assert!(until(5.0, || both(Some(&card))).await);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(h.opened(), None, "the window's own again");
    h.shutdown().await;
}

/// An agent's `card_open` while the album shows that card still, but the window's pick of another source, sent
/// before it, has yet to come back: the card is the agent's once the worker shows it after that pick (here the
/// agent's source is held back from the worker until the window's pick came back, as a busy worker would order them).
#[tokio::test(flavor = "multi_thread")]
async fn opened_late() {
    let w = Window::new("openlate", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    let card = w.sim.card.clone();
    let shown = |p: Option<&Path>| w.seen.lock().unwrap().info.src.as_deref() == p;
    let both = |p: Option<&Path>| shown(p) && h.with(|s| s.info.src.as_deref() == p);
    w.watch().await;
    assert!(until(5.0, || both(Some(&card))).await);
    assert_eq!(h.opened(), None);
    w.hold.store(true, Relaxed);
    let path = card.display().to_string();
    // answered at once: the album shows that card
    ok(&c, "card_open", json!({ "path": path })).await;
    let _ = w.tx.send(Cmd::Source(None));
    assert!(until(5.0, || both(None)).await, "the window's pick");
    assert_eq!(h.opened().as_deref(), Some(card.as_path()), "not seen yet");
    w.hold.store(false, Relaxed);
    assert!(until(5.0, || both(Some(&card))).await, "the agent's");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        h.opened().as_deref(),
        Some(card.as_path()),
        "the agent's card"
    );
    let _ = w.tx.send(Cmd::Source(None));
    assert!(until(5.0, || both(None)).await);
    assert_eq!(h.opened(), None, "the window's pick after it");
    h.shutdown().await;
}

/// `Host::stop_own` one at a time (the window's Stop agents' jobs and its Disconnect question can overlap): a second
/// call while the first waits for the camera's slow answer to its stop sends no stop of its own and finds nothing
/// left to stop; the first stopped the recording.
#[tokio::test(flavor = "multi_thread")]
async fn stop_once() {
    let w = Window::new("stoponce", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    ok(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" })).await;
    ok(&c, "capture_record", json!({ "action": "start" })).await;
    assert!(until(5.0, || h.with(mcp::host::capturing)).await);
    let stops = w.count(code::STOP_RECORDING);
    (w.sim.fake.lock().unwrap().slow).insert(code::STOP_RECORDING, Duration::from_millis(1500));
    let (h1, h2) = (h.clone(), h.clone());
    let a = tokio::task::spawn_blocking(move || h1.stop_own());
    assert!(until(5.0, || w.count(code::STOP_RECORDING) > stops).await);
    let b = tokio::task::spawn_blocking(move || h2.stop_own());
    let (a, b) = (a.await.unwrap(), b.await.unwrap());
    w.sim.fake.lock().unwrap().slow.clear();
    assert!(
        a.as_deref()
            .is_some_and(|l| l.starts_with("stopped the recording this host started")),
        "{a:?}"
    );
    assert_eq!(b, None, "nothing left to stop");
    assert_eq!(w.count(code::STOP_RECORDING), stops + 1, "one stop");
    assert!(!log(&w).contains("may still run"), "{}", log(&w));
    h.shutdown().await;
}

/// The attached end while a stop of the window's (`Host::stop_own`) still waits for the camera's answer, here 7 s
/// late: the end waits for it only within its own bound (`host::WINDOW_STOPPING`), sends no stop of its own and says
/// so, so the end stays within its bound (`window::END`); the window's stop gives up after its own 5.5 s.
#[tokio::test(flavor = "multi_thread")]
async fn stop_end() {
    let w = Window::new("stopend", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    ok(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" })).await;
    ok(&c, "capture_record", json!({ "action": "start" })).await;
    assert!(until(5.0, || h.with(mcp::host::capturing)).await);
    let stops = w.count(code::STOP_RECORDING);
    (w.sim.fake.lock().unwrap().slow).insert(code::STOP_RECORDING, Duration::from_secs(7));
    let h1 = h.clone();
    let a = tokio::task::spawn_blocking(move || h1.stop_own());
    assert!(until(5.0, || w.count(code::STOP_RECORDING) > stops).await);
    let t0 = Instant::now();
    h.shutdown().await;
    let took = t0.elapsed();
    let a = a.await.unwrap();
    w.sim.fake.lock().unwrap().slow.clear();
    assert!(
        took < mcp::host::WINDOW_STOPPING + Duration::from_secs(1),
        "{took:?}"
    );
    assert_eq!(
        w.count(code::STOP_RECORDING),
        stops + 1,
        "no stop of the end's own"
    );
    let l = log(&w);
    assert!(
        l.contains(
            "the recording this host started may still run: an earlier stop of it had no outcome within 2.5 s"
        ),
        "{l}"
    );
    assert!(
        a.as_deref()
            .is_some_and(|l| l.ends_with("no answer to its stop within 5 s")),
        "{a:?}"
    );
}

/// An agent's delete on the camera (`Host::deleting`: x5desk's window's Camera place says so): how many files, from
/// its ask until its outcome came (the camera's answer slow here); none before and after, nor for the window's own.
#[tokio::test(flavor = "multi_thread")]
async fn deleting() {
    let w = Window::new("deleting", 50_000_000, 200_000);
    let h = w.attach("read,local,camera,delete").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    (w.sim.fake.lock().unwrap().slow).insert(code::DELETE_FILES, Duration::from_millis(1500));
    // the window's own
    let lrv = "/DCIM/Camera01/LRV_20260503_190639_01_710.lrv".to_string();
    let _ = w.tx.send(Cmd::Delete(vec![lrv]));
    assert!(until(5.0, || h.with(|s| s.info.acting)).await);
    assert_eq!(h.deleting(), None, "the window's own");
    assert!(until(10.0, || h.with(|s| !s.info.acting)).await);
    assert_eq!(h.deleting(), None);
    let k = key(&c, "IMG_20260116_175112_00_621.jpg").await;
    let c2 = c.peer().clone();
    let d = tokio::spawn(async move { ok(&c2, "camera_delete", json!({ "keys": [k] })).await });
    assert!(until(5.0, || h.deleting().is_some()).await, "the agent's");
    // the item's two files
    assert_eq!(h.deleting(), Some(2));
    let r = d.await.unwrap();
    assert_eq!(r["note"], "deleted 2 of 2 files", "{r}");
    assert_eq!(h.deleting(), None, "its outcome came");
    w.sim.fake.lock().unwrap().slow.clear();
    h.shutdown().await;
}

/// What the quit question lists of agents' downloads: an unfinished one counted, which a quit does not end (the next
/// host resumes it), so it alone leaves nothing to ask about; a cancelled one not counted.
#[tokio::test(flavor = "multi_thread")]
async fn unfinished_downloads() {
    let w = Window::new("unfdl", 20_000, 1_000_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let vid = key(&c, "VID_20260116_152935_00_603.insv").await;
    let j = ok(&c, "album_download", json!({ "keys": [vid] })).await;
    let u = h.unfinished();
    assert_eq!(u.downloads, 1, "{u:?}");
    assert!(u.is_empty() && u.renders.is_empty(), "{u:?}");
    ok(&c, "job_cancel", json!({ "job": j["job"] })).await;
    assert_eq!(h.unfinished().downloads, 0);
    h.shutdown().await;
}

/// Pause refuses new calls but status and the job tools; the window's own connection keeps job_list and job_cancel
/// with every tier off (its job_list not logged one by one), while any other connection, also one calling itself
/// `window`, follows the tiers.
#[tokio::test(flavor = "multi_thread")]
async fn pause_and_window() {
    let w = Window::new("pause", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    h.pause(true);
    assert!(h.paused());
    for t in ["camera_connect", "album_list", "capture_status"] {
        let e = err(&c, t, json!({})).await;
        assert!(e.contains("paused agents"), "{t}: {e}");
    }
    assert_eq!(ok(&c, "status", json!({})).await["host"]["kind"], "window");
    ok(&c, "job_list", json!({})).await;
    let e = err(&c, "job_cancel", json!({ "job": "zz.0000-1" })).await;
    assert!(e.contains("unknown job"), "{e}");
    let e = err(&c, "job_status", json!({ "job": "zz.0000-1" })).await;
    assert!(e.contains("unknown job"), "{e}");
    let e = err(&c, "job_wait", json!({ "job": "zz.0000-1", "wait_s": 1 })).await;
    assert!(e.contains("unknown job"), "{e}");
    h.pause(false);
    ok(&c, "camera_connect", json!({})).await;
    h.shutdown().await;

    let h = w.attach("").await;
    let (c, wc, named) = (
        connect(&h).await,
        connect_window(&h).await,
        connect_as(&h, "window").await,
    );
    for x in [&c, &named] {
        for t in ["job_list", "job_cancel"] {
            let e = err(x, t, json!({ "job": "zz.0000-1" })).await;
            assert!(e.contains("not enabled"), "{t}: {e}");
        }
    }
    let l = ok(&wc, "job_list", json!({})).await;
    assert!(l["jobs"].is_array(), "{l}");
    let e = err(&wc, "job_cancel", json!({ "job": "zz.0000-1" })).await;
    assert!(e.contains("unknown job"), "{e}");
    let e = err(&wc, "album_list", json!({})).await;
    assert!(
        e.contains("not enabled"),
        "the other tools follow the tiers: {e}"
    );
    h.shutdown().await;
    let l = log(&w);
    assert!(
        l.contains("window job_cancel") && !l.contains("window job_list {} ok"),
        "{l}"
    );
    assert!(l.contains("x5desk's window paused agents"), "{l}");
}

/// While the window quits once its running work ends (its quit question's Quit when done) new calls are refused as
/// under Pause but saying so, not Pause's way back, also while paused besides; status and the job tools answer; once
/// it stays open after all, calls are answered again (under Pause still Pause's text).
#[tokio::test(flavor = "multi_thread")]
async fn quitting() {
    let w = Window::new("quitting", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    h.quitting(true);
    for paused in [false, true] {
        h.pause(paused);
        for t in ["camera_connect", "album_list"] {
            let e = err(&c, t, json!({})).await;
            assert!(
                e.contains("quits once its running work ends") && !e.contains("Activity"),
                "{t}: {e}"
            );
        }
    }
    h.pause(false);
    ok(&c, "status", json!({})).await;
    ok(&c, "job_list", json!({})).await;
    let e = err(&c, "job_status", json!({ "job": "zz.0000-1" })).await;
    assert!(e.contains("unknown job"), "{e}");
    h.quitting(false);
    ok(&c, "camera_connect", json!({})).await;
    h.pause(true);
    let e = err(&c, "album_list", json!({})).await;
    assert!(e.contains("paused agents"), "{e}");
    h.shutdown().await;
    let l = log(&w);
    assert!(
        l.contains("x5desk's window quits once its running work ends")
            && l.contains("x5desk's window stays open"),
        "{l}"
    );
}

/// The recent calls the window shows are the log's lines, scrubbed: a secret put through a call is not in them.
#[tokio::test(flavor = "multi_thread")]
async fn calls() {
    let w = Window::new("calls", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "status", json!({})).await;
    let p = format!("/{}.insv", sim::MARKER);
    err(&c, "file_info", json!({ "path": p })).await;
    let v = h.calls();
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v[0].1.starts_with("test status {} ok"), "{v:?}");
    assert!(
        v[1].1.contains("file_info") && v[1].1.contains("[redacted]"),
        "{v:?}"
    );
    assert!(v.iter().all(|x| !x.1.contains(sim::MARKER)), "{v:?}");
    h.shutdown().await;
}

/// The kept files' lock another's at the attach (waited for up to HANDOVER): the agents' queue and jobs stay in
/// memory, and the host says so (status, `Host::memory`); downloads still run.
#[tokio::test(flavor = "multi_thread")]
async fn kept_elsewhere() {
    let w = Window::new("elsewhere", 50_000_000, 200_000);
    let lock = config::lock_file(&w.dir.join("mcp-downloads.lock")).unwrap();
    lock.try_lock().unwrap();
    let (h, ()) = tokio::join!(w.attach("read,local,camera"), async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(
            w.sent.lock().unwrap().is_empty(),
            "no tee before the kept files"
        );
    });
    assert_eq!(w.sent.lock().unwrap()[..2], ["tee", "lane"]);
    let m = h.memory().expect("in memory").to_string();
    assert!(m.contains("another host holds the download queue"), "{m}");
    let c = connect(&h).await;
    let st = ok(&c, "status", json!({})).await;
    assert_eq!(st["host"]["jobs_kept"], false, "{st}");
    let n = st["host"]["jobs_note"].as_str().unwrap();
    assert!(
        n.contains("stays in memory") && n.contains("end with it"),
        "{n}"
    );
    ok(&c, "camera_connect", json!({})).await;
    let k = key(&c, "IMG_20260116_174103_00_620.jpg").await;
    let j = ok(&c, "album_download", json!({ "keys": [k] })).await;
    let r = ok(&c, "job_wait", json!({ "job": j["job"], "wait_s": 20 })).await;
    assert_eq!(r["state"], "done", "{r}");
    h.shutdown().await;
    assert!(!w.dir.join("mcp-downloads").exists(), "nothing kept");
    drop(lock);
}

/// The host's end leaves the window's session and workers alone: still connected, the camera's notes still the
/// window's capture worker's, no Disconnect and no Quit sent; the agent's recording stopped; the agents' queue let go
/// of (acked) while the kept files' lock was still held, its running download back in the kept queue with its
/// `.part`, which the next host attached to the window resumes and finishes under the same handle.
#[tokio::test(flavor = "multi_thread")]
async fn end() {
    // the agent's download (6 MB at 4 × 100 kB/s) still runs at the end
    let w = Window::new("end", 100_000, 3_000_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let vid = key(&c, "VID_20260116_152935_00_603.insv").await;
    let j = ok(&c, "album_download", json!({ "keys": [vid] })).await;
    let part = PathBuf::from(format!("{}.part", j["files"][0]["path"].as_str().unwrap()));
    assert!(until(10.0, || part.metadata().is_ok_and(|m| m.len() > 0)).await);
    ok(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" })).await;
    ok(&c, "capture_record", json!({ "action": "start" })).await;
    assert!(h.unfinished().recording.is_some());
    let (sid, stops) = (w.tap.lock().unwrap().sid, w.count(code::STOP_RECORDING));
    let t0 = Instant::now();
    h.shutdown().await;
    let took = t0.elapsed();
    assert!(took < Duration::from_secs(8), "{took:?}");
    assert_eq!((w.sent("disconnect"), w.sent("quit")), (0, 0));
    assert_eq!(w.sent("unlane"), 1);
    assert_eq!(
        *w.held_at_ack.lock().unwrap(),
        Some(true),
        "acked before the kept files' lock went"
    );
    let lock = config::lock_file(&w.dir.join("mcp-downloads.lock")).unwrap();
    assert!(lock.try_lock().is_ok(), "let go of at the end");
    drop(lock);
    assert_eq!(
        w.count(code::STOP_RECORDING),
        stops + 1,
        "the agent's recording"
    );
    assert_eq!(w.conn(), Link::On, "the window's session lives on");
    {
        let t = w.tap.lock().unwrap();
        assert!(t.sid == sid && t.cam.is_some() && t.notes.is_some());
    }
    // the camera's notes still reach the window's capture worker through its own closure
    let n = w.notes.load(Relaxed);
    let l = w.sim.fake.lock().unwrap().link.clone().unwrap();
    let idle = pb::CaptureNote::default();
    l.note(8208, &idle.encode_to_vec());
    assert!(until(5.0, || w.notes.load(Relaxed) > n).await);
    let kept = std::fs::read_to_string(w.dir.join("mcp-downloads")).unwrap();
    assert!(
        kept.lines()
            .any(|l| l.starts_with("queued\t") && l.contains("VID_20260116")),
        "{kept}"
    );
    assert!(part.exists());
    let log = log(&w);
    assert!(
        log.contains("stopped the recording this host started"),
        "{log}"
    );
    // the window's worker works on: a listing of its own
    let a = w.seen.lock().unwrap().albums;
    let _ = w.tx.send(Cmd::Refresh);
    assert!(until(5.0, || w.seen.lock().unwrap().albums > a).await);

    // the next host on the window: the download resumes on its lane, under its handle
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    let mut r = Value::Null;
    for _ in 0..3 {
        r = ok(&c, "job_wait", json!({ "job": j["job"], "wait_s": 30 })).await;
        if r["finished"] == true {
            break;
        }
    }
    assert_eq!(r["state"], "done", "{r}");
    h.shutdown().await;
    assert_eq!((w.sent("disconnect"), w.sent("quit")), (0, 0));
    w.quiet();
}

/// The window's workers keep the outcome of an earlier host's last ask (the capture worker across sessions): a host
/// attached after it never takes that for one of its own asks, its numbers never an earlier host's.
#[tokio::test(flavor = "multi_thread")]
async fn asks_across_hosts() {
    let w = Window::new("asks", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    // one ask: a stop in a photo mode, refused by the worker
    let e = err(&c, "capture_record", json!({ "action": "stop" })).await;
    assert!(e.contains("no recording or timelapse mode"), "{e}");
    h.shutdown().await;
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    let n = w.count(code::TAKE_PHOTO);
    let p = ok(&c, "capture_photo", json!({ "self_timer": false })).await;
    assert!(p["file"].as_str().unwrap().ends_with(".insp"), "{p}");
    assert_eq!(w.count(code::TAKE_PHOTO), n + 1);
    h.shutdown().await;
}

/// The window's camera worker not acking the lane (its commands still reach it): the attach goes on after `LANE` (its
/// worker takes the queue when it gets there), and the end hands the agents' queue on without the ack, saying so: the
/// running download in the kept queue, K let go of; no Disconnect, no Quit. (The worker's own letting go still runs
/// here; `stuck_end` holds the worker up.)
#[tokio::test(flavor = "multi_thread")]
async fn unacked() {
    let w = Window::new("unacked", 20_000, 1_000_000);
    w.mute.store(true, Relaxed);
    let t0 = Instant::now();
    let h = w.attach("read,local,camera").await;
    assert!(t0.elapsed() >= Duration::from_secs(3), "{:?}", t0.elapsed());
    assert!(
        log(&w).contains("did not take the agents' queue within 3 s"),
        "{}",
        log(&w)
    );
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let vid = key(&c, "VID_20260116_152935_00_603.insv").await;
    let j = ok(&c, "album_download", json!({ "keys": [vid] })).await;
    let part = PathBuf::from(format!("{}.part", j["files"][0]["path"].as_str().unwrap()));
    assert!(until(10.0, || part.metadata().is_ok_and(|m| m.len() > 0)).await);
    let t0 = Instant::now();
    h.shutdown().await;
    let took = t0.elapsed();
    assert!(
        took >= Duration::from_secs(3) && took < Duration::from_secs(8),
        "{took:?}"
    );
    let l = log(&w);
    assert!(
        l.contains("did not let go of the agents' queue within 3 s"),
        "{l}"
    );
    let kept = std::fs::read_to_string(w.dir.join("mcp-downloads")).unwrap();
    assert!(
        kept.lines()
            .any(|l| l.starts_with("queued\t") && l.contains("VID_20260116")),
        "{kept}"
    );
    let lock = config::lock_file(&w.dir.join("mcp-downloads.lock")).unwrap();
    assert!(lock.try_lock().is_ok(), "let go of");
    assert_eq!((w.sent("disconnect"), w.sent("quit")), (0, 0));
    assert_eq!(w.conn(), Link::On);
}

/// An attach given up while it waits for the lane's ack (its future dropped: the window quits meanwhile) lets go of
/// the agents' queue on the window's camera worker before K.
#[tokio::test(flavor = "multi_thread")]
async fn attach_dropped() {
    let w = Window::new("dropped", 50_000_000, 200_000);
    w.mute.store(true, Relaxed);
    let r = tokio::time::timeout(Duration::from_secs(1), w.attach("read,local,camera")).await;
    assert!(r.is_err(), "still waiting for the ack");
    assert!(
        until(2.0, || w.sent("unlane") == 1).await,
        "{:?}",
        w.sent.lock().unwrap()
    );
    assert_eq!(
        *w.held_at_unlane.lock().unwrap(),
        Some(true),
        "the lane let go of before K"
    );
    // K once the worker acked (here kept back: after LANE)
    let lock = config::lock_file(&w.dir.join("mcp-downloads.lock")).unwrap();
    assert!(until(5.0, || lock.try_lock().is_ok()).await, "K let go of");
    drop(lock);
    // the next host attaches as usual
    w.mute.store(false, Relaxed);
    let h = w.attach("read,local,camera").await;
    assert!(h.memory().is_none());
    h.shutdown().await;
}

/// The window's camera worker ending first ends the host: serving stops (the fronts elect again), the kept files go.
#[tokio::test(flavor = "multi_thread")]
async fn worker_gone() {
    let mut w = Window::new("gone", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "status", json!({})).await;
    drop(w.w.take());
    assert!(until(5.0, || h.is_closed()).await, "serving ends");
    let lock = config::lock_file(&w.dir.join("mcp-downloads.lock")).unwrap();
    assert!(until(8.0, || lock.try_lock().is_ok()).await, "K let go of");
    let l = log(&w);
    assert!(l.contains("x5desk's window's camera worker ended"), "{l}");
    // the worker's own end stopped and saved the agents' queue: said so, not as an ack that came late
    assert!(
        l.contains("camera worker is gone: its end stopped and saved the agents' queue")
            && !l.contains("within 3 s"),
        "{l}"
    );
    h.shutdown().await;
}

/// An attach to a window whose camera worker is gone fails at once (no wait for the lane's ack, no host), the kept
/// files let go of.
#[tokio::test(flavor = "multi_thread")]
async fn attach_gone() {
    let mut w = Window::new("attgone", 50_000_000, 200_000);
    drop(w.w.take());
    let t0 = Instant::now();
    let r = w
        .try_attach(Opts {
            tiers: Some(Source::Fixed(Tiers::parse("read").unwrap())),
            ..Default::default()
        })
        .await;
    let e = r.err().expect("no host");
    assert!(e.contains("camera worker is gone"), "{e}");
    assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
    let l = log(&w);
    assert!(
        l.contains("camera worker is gone: no host attached") && !l.contains("within 3 s"),
        "{l}"
    );
    let lock = config::lock_file(&w.dir.join("mcp-downloads.lock")).unwrap();
    assert!(until(5.0, || lock.try_lock().is_ok()).await, "K let go of");
}

/// The window's own connect (with the clock) begun just before an agent's, which the worker then leaves: the session
/// is the window's, not the agent's, and the window's clock note stays out of the host's log.
#[tokio::test(flavor = "multi_thread")]
async fn connect_race() {
    let w = Window::new("race", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    w.first.store(true, Relaxed);
    let r = ok(&c, "camera_connect", json!({})).await;
    assert_eq!(r["session"], "x5desk's window's", "{r}");
    assert_eq!(w.sent("connect"), 1, "the agent's went too");
    assert!(h.with(|s| s.agent.is_none()));
    let st = ok(&c, "status", json!({})).await;
    assert_eq!(st["camera"]["session"], "x5desk's window's", "{st}");
    let l = log(&w);
    assert!(
        l.contains("camera: connected by x5desk's window (its own session)")
            && !l.contains("camera clock set to"),
        "{l}"
    );
    h.shutdown().await;
}

/// Camera writes of calls that waited for their turn while the host's end began send the window's workers nothing:
/// a `camera_release` queued behind a slow favourite flag runs on after the end (rmcp's handlers outlive the
/// service) and leaves the window's session alone.
#[tokio::test(flavor = "multi_thread")]
async fn late_writes() {
    let w = Window::new("late", 50_000_000, 200_000);
    let h = w.attach("read,local,camera,untested").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let k = key(&c, "IMG_20260116_174103_00_620.jpg").await;
    w.sim
        .fake
        .lock()
        .unwrap()
        .slow
        .insert(code::SET_FAVORITES, Duration::from_secs(2));
    let send = |name: &'static str, a: Value| {
        let p = c.peer().clone();
        tokio::spawn(async move {
            let q = CallToolRequestParams::new(name).with_arguments(a.as_object().unwrap().clone());
            let _ = p.call_tool(q).await;
        })
    };
    let n = w.count(code::SET_FAVORITES);
    let _fav = send("camera_favourite", json!({ "keys": [k], "on": true }));
    assert!(until(5.0, || w.count(code::SET_FAVORITES) > n).await);
    let _rel = send("camera_release", json!({}));
    // its turn waited for behind the favourite's
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.shutdown().await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(w.sent("disconnect"), 0, "{:?}", w.sent.lock().unwrap());
    assert_eq!(w.conn(), Link::On, "the window's session lives on");
}

/// The attached end's stop of an agent's recording takes 3 s at most, the wait for its answer included (a host of
/// its own: 5.5 s): a camera that does not answer the stop leaves the end on time, and the log says the recording may
/// still run.
#[tokio::test(flavor = "multi_thread")]
async fn end_bound() {
    let w = Window::new("bound", 50_000_000, 200_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    ok(&c, "capture_mode", json!({ "mode": "VIDEO_NORMAL" })).await;
    ok(&c, "capture_record", json!({ "action": "start" })).await;
    assert!(until(5.0, || h.with(mcp::host::capturing)).await);
    w.sim.fake.lock().unwrap().mute.push(code::STOP_RECORDING);
    let t0 = Instant::now();
    h.shutdown().await;
    let took = t0.elapsed();
    // below a host of its own's 5.5 s, with room for a loaded machine
    assert!(
        took >= Duration::from_millis(2500) && took < Duration::from_secs(5),
        "{took:?}"
    );
    let l = log(&w);
    assert!(
        l.contains(
            "the recording this host started may still run: no answer to its stop within 2.5 s"
        ),
        "{l}"
    );
    assert_eq!((w.sent("disconnect"), w.sent("quit")), (0, 0));
}

/// The window's camera worker held up in a camera call at the end (the host's `Lane(None)` never reaches it): the end
/// gives it up after `LANE` and stops the agents' queue itself: its running download stops (its `.part` grows no more),
/// a queued one never starts although the worker still has the queue (here once the window's own download, which went
/// first, is gone), both kept as queued; K let go of, no Disconnect, no Quit.
#[tokio::test(flavor = "multi_thread")]
async fn stuck_end() {
    let part =
        |j: &Value| PathBuf::from(format!("{}.part", j["files"][0]["path"].as_str().unwrap()));
    let file = |j: &Value| PathBuf::from(j["files"][0]["path"].as_str().unwrap());
    let len = |p: &Path| p.metadata().map_or(0, |m| m.len());
    let after = |w: &Window, kept: &[&str]| {
        let l = log(w);
        assert!(
            l.contains("did not let go of the agents' queue within 3 s"),
            "{l}"
        );
        let k = std::fs::read_to_string(w.dir.join("mcp-downloads")).unwrap();
        for n in kept {
            assert!(
                k.lines()
                    .any(|l| l.starts_with("queued\t") && l.contains(n)),
                "{n}: {k}"
            );
        }
        let lock = config::lock_file(&w.dir.join("mcp-downloads.lock")).unwrap();
        assert!(lock.try_lock().is_ok(), "K let go of");
        assert_eq!((w.sent("disconnect"), w.sent("quit")), (0, 0));
        assert_eq!(w.conn(), Link::On);
    };
    // an agent's video downloads (4 MB on two connections of 200 kB/s, the sim's 128 kB chunks: one every 0.65 s on
    // each), a photo waits behind it
    let w = Window::new("stuck", 200_000, 4_000_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let vid = key(&c, "VID_20260116_152935_00_603.insv").await;
    let photo = key(&c, "IMG_20260116_174103_00_620.jpg").await;
    let j = ok(&c, "album_download", json!({ "keys": [vid] })).await;
    let k = ok(&c, "album_download", json!({ "keys": [photo] })).await;
    assert!(until(10.0, || len(&part(&j)) > 0).await);
    w.stuck.store(true, Relaxed);
    let t0 = Instant::now();
    h.shutdown().await;
    assert!(t0.elapsed() >= Duration::from_secs(3), "{:?}", t0.elapsed());
    assert_eq!(w.sent("unlane"), 1);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let n = len(&part(&j));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(len(&part(&j)), n, "stopped");
    assert!(!file(&j).exists() && !part(&k).exists() && !file(&k).exists());
    after(&w, &["VID_20260116_152935", "IMG_20260116_174103"]);

    // the window's own download runs (10 s), an agent's photo waits behind it on the lane
    let w = Window::new("stuck2", 200_000, 4_000_000);
    let h = w.attach("read,local,camera").await;
    let c = connect(&h).await;
    ok(&c, "camera_connect", json!({})).await;
    let photo = key(&c, "IMG_20260116_174103_00_620.jpg").await;
    let mine = w.download("VID_20260116_152935_00_603.insv");
    assert!(until(10.0, || w.st(&mine) == Some(dl::St::Running)).await);
    let k = ok(&c, "album_download", json!({ "keys": [photo] })).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!part(&k).exists(), "waits behind the window's");
    w.stuck.store(true, Relaxed);
    h.shutdown().await;
    // the lane free: the worker would start the photo now
    w.clear().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!part(&k).exists() && !file(&k).exists(), "never started");
    after(&w, &["IMG_20260116_174103"]);
}

/// A secret the host learns only from the copy of the window's camera worker's reports (the access point's password,
/// the window connected before the host attached: its first report) is scrubbed: not in a call's answer, the recent
/// calls or the log.
#[tokio::test(flavor = "multi_thread")]
async fn tee_secret() {
    let w = Window::new("teesecret", 50_000_000, 200_000);
    let _ = w.tx.send(Cmd::Connect { clock: true });
    assert!(until(10.0, || w.seen.lock().unwrap().info.wifi.is_some()).await);
    let h = w.attach("read,local,camera").await;
    assert!(
        until(5.0, || h.secrets().scrub(sim::AP) != sim::AP).await,
        "learnt from the window's report"
    );
    let c = connect(&h).await;
    let p = format!("/{}.insv", sim::AP);
    let e = err(&c, "file_info", json!({ "path": p })).await;
    let e2 = err(&c, "card_open", json!({ "path": sim::AP })).await;
    for t in [&e, &e2] {
        assert!(!t.contains(sim::AP), "{t}");
    }
    let v = h.calls();
    assert!(
        v.len() >= 2 && v.iter().all(|x| !x.1.contains(sim::AP)),
        "{v:?}"
    );
    h.shutdown().await;
    let l = log(&w);
    assert!(l.contains("file_info") && !l.contains(sim::AP), "{l}");
}

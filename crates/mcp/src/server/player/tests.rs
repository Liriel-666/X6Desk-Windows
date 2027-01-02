//! The player tools against the fake player (`player::tests::Fake`): hosts on simulated cameras, a host of x5desk's
//! window played by a test-owned camera worker, files in temp dirs.

use super::*;
use crate::{
    Host, Opts,
    config::Source,
    host::CLOSING,
    player::{
        OPEN,
        tests::{Fake, open},
    },
    server::render::PREVIEW_BYTES,
    sim,
};
use rmcp::{RoleClient, ServiceExt, service::RunningService};
use std::sync::atomic::Ordering::Relaxed;

type Cli = RunningService<RoleClient, ()>;

/// The six player tools, in the table's order.
const SIX: [&str; 6] = [
    "open_file",
    "seek",
    "play",
    "pause",
    "set_view",
    "view_frame",
];

/// A recording's name, as the camera names it.
const REC: &str = "VID_20260117_141148_00_635.insv";

/// A test's dir with a recording (its proxy beside it) and a few files of other kinds in it, a readable root; gone
/// when it drops.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-pl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("in")).unwrap();
        for f in [
            REC,
            "LRV_20260117_141148_01_635.lrv",
            "a.txt",
            "b.insp",
            "c.mp4",
        ] {
            std::fs::write(d.join("in").join(f), b"x").unwrap();
        }
        // canonical (/tmp is a link on macOS) and plain: an agent's paths are the ones `readable` takes
        Dir(std::path::PathBuf::from(crate::paths::shown(
            &std::fs::canonicalize(d).unwrap(),
        )))
    }

    fn rec(&self) -> PathBuf {
        self.0.join("in").join(REC)
    }

    fn file(&self, n: &str) -> String {
        self.0.join("in").join(n).display().to_string()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A host with a client, and what keeps its window's camera worker alive.
struct On {
    h: Arc<Host>,
    c: Cli,
    shown: Arc<AtomicBool>,
    _w: Option<(cam::camera::Worker, cam::capture::Worker)>,
}

impl On {
    async fn end(self) {
        let _ = self.c.cancel().await;
        self.h.shutdown().await;
    }
}

/// A client served by `h`.
async fn client(h: &Arc<Host>) -> Cli {
    let (a, b) = tokio::io::duplex(1 << 20);
    let (r, w) = tokio::io::split(b);
    let hh = h.clone();
    tokio::spawn(async move { hh.serve(r, w, "test", None).await });
    ().serve(a).await.unwrap()
}

/// A headless host on the simulated camera with `tiers`, the dir's files readable.
async fn headless(d: &Dir, tiers: &str) -> On {
    let h = Host::new(Opts {
        sim: Some(sim::Opts {
            dir: Some(d.0.join("h")),
            ..Default::default()
        }),
        tiers: Some(Source::Fixed(Tiers::parse(tiers).unwrap())),
        allow: vec![d.0.join("in")],
        ..Default::default()
    })
    .await
    .unwrap();
    let c = client(&h).await;
    On {
        h,
        c,
        shown: Arc::default(),
        _w: None,
    }
}

/// A host of x5desk's window (its camera worker on a simulated camera of its own) with `tiers` and `player`, the
/// window shown, the dir's files readable.
async fn window(d: &Dir, tiers: &str, player: Option<Arc<Fake>>) -> On {
    let w = d.0.join("w");
    let s = sim::Sim::new(&sim::Opts {
        dir: Some(w.clone()),
        ..Default::default()
    })
    .unwrap();
    let tap = cam::camera::Taps::default();
    let cw = cam::capture::Worker::spawn(|| {});
    let cam = cam::camera::Worker::spawn(
        s.connect(),
        Default::default(),
        cam::album::Cache::at(None),
        Arc::default(),
        false,
        tap.clone(),
        || {},
    );
    let shown = Arc::new(AtomicBool::new(true));
    let h = Host::attach(
        Opts {
            dir: Some(w),
            tiers: Some(Source::Fixed(Tiers::parse(tiers).unwrap())),
            allow: vec![d.0.join("in")],
            ..Default::default()
        },
        crate::host::Attach {
            cam: cam.tx.clone(),
            cap: cw.tx.clone(),
            tap,
            queue: dl::Ro::new(&Default::default()),
            auto: Arc::default(),
            sim: true,
            uses: Arc::new(|| false),
            encoding: Arc::new(|| None),
            shown: shown.clone(),
            player: player.map(|p| p as Arc<dyn Player>),
        },
    )
    .await
    .unwrap();
    let c = client(&h).await;
    On {
        h,
        c,
        shown,
        _w: Some((cam, cw)),
    }
}

async fn call(c: &Cli, n: &str, a: Value) -> CallToolResult {
    let p =
        CallToolRequestParams::new(n.to_string()).with_arguments(a.as_object().unwrap().clone());
    c.call_tool(p).await.unwrap()
}

fn text(r: &CallToolResult) -> String {
    (r.content.first().and_then(|c| c.as_text())).map_or(String::new(), |t| t.text.clone())
}

/// A call's JSON (structured, else its first text block's), or its error's text.
async fn json(c: &Cli, n: &str, a: Value) -> Result<Value, String> {
    let r = call(c, n, a).await;
    let t = text(&r);
    match r.is_error {
        Some(true) => Err(t),
        _ => Ok(r
            .structured_content
            .unwrap_or_else(|| serde_json::from_str(&t).unwrap())),
    }
}

async fn err(c: &Cli, n: &str, a: Value) -> String {
    json(c, n, a).await.expect_err(n)
}

/// Each tool's arguments for a call that would do something.
fn args(n: &str, d: &Dir) -> Value {
    match n {
        "open_file" => json!({ "path": d.rec().display().to_string() }),
        "seek" => json!({ "time_s": 1.0 }),
        "set_view" => json!({ "view": "wide" }),
        _ => json!({}),
    }
}

async fn names(c: &Cli) -> Vec<String> {
    let v = c.list_all_tools().await.unwrap();
    v.into_iter().map(|t| t.name.to_string()).collect()
}

fn unb64(s: &str) -> Vec<u8> {
    let v = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let b: Vec<u8> = s.bytes().filter(|&c| c != b'=').collect();
    let mut o = vec![];
    for ch in b.chunks(4) {
        let n = (ch.iter().enumerate()).fold(0u32, |n, (i, &c)| n | (v(c) as u32) << (18 - 6 * i));
        o.extend_from_slice(&n.to_be_bytes()[1..ch.len()]);
    }
    o
}

/// The table: the six in the player tier, the `gui` ones, none read-only; `view_frame` writes a new file each call,
/// the rest are idempotent; their arguments.
#[test]
fn table() {
    let gui: Vec<(&str, Tier)> = (TOOLS.iter().filter(|d| d.gui))
        .map(|d| (d.name, d.tier))
        .collect();
    assert_eq!(gui, SIX.map(|n| (n, Tier::Player)));
    assert!(
        TOOLS
            .iter()
            .filter(|d| d.tier == Tier::Player)
            .all(|d| d.gui && !d.gpu)
    );
    for n in SIX {
        let t = TOOLS.iter().find(|d| d.name == n).unwrap().tool();
        let a = t.annotations.unwrap();
        assert_eq!(a.read_only_hint, Some(false), "{n}");
        assert_eq!(a.idempotent_hint, Some(n != "view_frame"), "{n}");
        assert_eq!(a.destructive_hint, Some(false), "{n}");
    }
    let req = |n: &str| {
        TOOLS
            .iter()
            .find(|d| d.name == n)
            .unwrap()
            .tool()
            .input_schema
    };
    assert_eq!(req("open_file")["required"], json!(["path"]));
    assert_eq!(req("seek")["required"], json!(["time_s"]));
    let s = serde_json::to_string(&*req("set_view")).unwrap();
    for w in [
        "tiny_planet",
        "wide",
        "linear",
        "narrow",
        "equirect",
        "dewarp",
        "fov_deg",
    ] {
        assert!(s.contains(w), "{w}: {s}");
    }
    let d = TOOLS.iter().find(|d| d.name == "view_frame").unwrap();
    let s = format!("{} s", STITCH_FULL.as_secs());
    assert!(d.desc.contains("1568") && d.desc.contains(&s), "{}", d.desc);
    // listed with the tier, whatever the host has (no GPU needed)
    let on = |t: &str| -> Vec<&str> {
        listed(Tiers::parse(t).unwrap(), false)
            .map(|d| d.name)
            .collect()
    };
    assert!(SIX.iter().all(|n| on("player").contains(n)));
    assert!(
        SIX.iter()
            .all(|n| !on("read,local,camera,delete,untested").contains(n))
    );
}

/// The tools listed with the player tier and not without, alike on a headless host and on a window's with and
/// without a player; the instructions name them with the tier.
#[tokio::test(flavor = "multi_thread")]
async fn lists() {
    let d = Dir::new("lists");
    for tiers in ["read,local", "read,player"] {
        let want = tiers.contains("player");
        // one after the other: the window's hosts share their kept files
        for k in ["headless", "window", "window+player"] {
            let on = match k {
                "headless" => headless(&d, tiers).await,
                "window" => window(&d, tiers, None).await,
                _ => window(&d, tiers, Some(Arc::new(Fake::new()))).await,
            };
            let n = names(&on.c).await;
            for t in SIX {
                assert_eq!(n.iter().any(|x| x == t), want, "{k} {tiers}: {t} in {n:?}");
            }
            let ins = on.c.peer_info().unwrap().instructions.clone().unwrap();
            assert_eq!(ins.contains("open_file"), want, "{k} {tiers}: {ins}");
            on.end().await;
        }
    }
}

/// Where no window's player is, each tool answers why: a headless host that it needs the window, a window's host
/// that it gives none; nothing reaches a player. `status` says so too, for a client with the tier only.
#[tokio::test(flavor = "multi_thread")]
async fn elsewhere() {
    let d = Dir::new("elsewhere");
    let h = headless(&d, "read,player").await;
    for n in SIX {
        assert_eq!(
            err(&h.c, n, args(n, &d)).await,
            format!("{n}: {NO_WINDOW}"),
            "{n}"
        );
    }
    let st = json(&h.c, "status", json!({})).await.unwrap();
    assert_eq!(
        st["player"],
        json!({ "available": false, "note": NO_WINDOW })
    );
    h.end().await;
    let h = headless(&d, "read").await;
    let st = json(&h.c, "status", json!({})).await.unwrap();
    assert!(st.get("player").is_none(), "{st}");
    h.end().await;
    let w = window(&d, "read,player", None).await;
    for n in SIX {
        assert_eq!(
            err(&w.c, n, args(n, &d)).await,
            format!("{n}: {NO_PLAYER}"),
            "{n}"
        );
    }
    let st = json(&w.c, "status", json!({})).await.unwrap();
    assert_eq!(st["player"]["note"], NO_PLAYER);
    w.end().await;
}

/// On a window's host with a player: nothing open, then a recording opened (the checked canonical path handed on),
/// seeking (past the end: the last frame), the view turned (a field of view held within the preset's range), a frame
/// as a JPEG of at most 1568 px in the agent folder (numbered past the first, in a subfolder), playing and pausing;
/// `status` shows what the Viewer shows.
#[tokio::test(flavor = "multi_thread")]
async fn drives() {
    let d = Dir::new("drives");
    let f = Arc::new(Fake::new());
    let w = window(&d, "read,player", Some(f.clone())).await;
    let c = &w.c;
    let st = json(c, "status", json!({})).await.unwrap();
    assert_eq!(st["player"]["available"], true, "{st}");
    assert_eq!(st["player"]["shows"], Value::Null, "{st}");
    let nothing = Error::Nothing.to_string();
    for n in ["seek", "play", "pause", "set_view", "view_frame"] {
        assert_eq!(err(c, n, args(n, &d)).await, nothing, "{n}");
    }
    // opened, settled after a few steps
    f.unsettled.store(3, Relaxed);
    let v = json(c, "open_file", args("open_file", &d)).await.unwrap();
    assert_eq!(v["path"], d.rec().display().to_string(), "{v}");
    assert_eq!(
        (
            &v["duration_s"],
            &v["frames"],
            &v["fps"],
            &v["width"],
            &v["height"]
        ),
        (
            &json!(10.0),
            &json!(300),
            &json!(30.0),
            &json!(7680),
            &json!(3840)
        ),
        "{v}"
    );
    assert_eq!(
        (&v["opened_by_agent"], &v["playing"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(
        v["view"],
        json!({ "view": "linear", "dewarp": true, "yaw_deg": 0.0, "pitch_deg": 0.0, "fov_deg": 100.0 })
    );
    assert!(v.get("note").is_none(), "{v}");
    assert_eq!(f.calls(), [format!("open {}", d.rec().display())]);
    // the recording's files as checked, canonical, its proxy too: what the Viewer opens
    let lrv = d.0.join("in").join("LRV_20260117_141148_01_635.lrv");
    assert_eq!(
        f.opened.lock().unwrap().clone(),
        Some(cam::work::Work {
            main: vec![d.rec()],
            lrv: Some(lrv)
        })
    );
    // a path given another way (through `..`) reaches the player canonical
    let other = d.0.join("in").join("..").join("in").join(REC);
    json(
        c,
        "open_file",
        json!({ "path": other.display().to_string() }),
    )
    .await
    .unwrap();
    assert_eq!(f.calls()[1], format!("open {}", d.rec().display()));
    // seeking
    let v = json(c, "seek", json!({ "time_s": 3.5 })).await.unwrap();
    assert_eq!(
        (&v["frame"], &v["time_s"]),
        (&json!(105), &json!(3.5)),
        "{v}"
    );
    let v = json(c, "seek", json!({ "time_s": 99 })).await.unwrap();
    assert_eq!(v["frame"], 299, "{v}");
    assert!(v["note"].as_str().unwrap().contains("past its end"), "{v}");
    assert!(
        err(c, "seek", json!({ "time_s": -1 }))
            .await
            .contains("0 or more")
    );
    // the view
    let v = json(
        c,
        "set_view",
        json!({ "view": "wide", "dewarp": false, "yaw_deg": 370, "pitch_deg": -10, "fov_deg": 120 }),
    )
    .await
    .unwrap();
    assert_eq!(
        v["view"],
        json!({ "view": "wide", "dewarp": false, "yaw_deg": 10.0, "pitch_deg": -10.0, "fov_deg": 120.0 })
    );
    let v = json(c, "set_view", json!({ "fov_deg": 200 }))
        .await
        .unwrap();
    assert_eq!(v["view"]["fov_deg"], 140.0);
    assert!(v["note"].as_str().unwrap().contains("range"), "{v}");
    let v = json(c, "set_view", json!({ "view": "narrow" }))
        .await
        .unwrap();
    assert_eq!(v["view"]["view"], "narrow");
    assert!(f.calls().last().unwrap().contains("lens: Some(Narrow)"));
    let v = json(c, "set_view", json!({ "view": "equirect" }))
        .await
        .unwrap();
    assert_eq!(v["view"]["view"], "equirect");
    assert!(err(c, "set_view", json!({})).await.contains("give view"));
    assert!(
        err(c, "set_view", json!({ "pitch_deg": 91 }))
            .await
            .contains("pitch_deg 91")
    );
    assert!(
        err(c, "set_view", json!({ "fov_deg": 0 }))
            .await
            .contains("fov_deg 0")
    );
    assert!(
        err(c, "set_view", json!({ "view": "fisheye" }))
            .await
            .contains("unknown variant")
    );
    let views: Vec<String> = (f.calls().into_iter())
        .filter(|c| c.starts_with("view"))
        .collect();
    assert_eq!(
        views.len(),
        4,
        "the refused ones reached nothing: {views:?}"
    );
    // a frame
    json(c, "seek", json!({ "time_s": 1.25 })).await.unwrap();
    let r = call(c, "view_frame", json!({})).await;
    assert_eq!(r.is_error, Some(false), "{}", text(&r));
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    let p = PathBuf::from(v["path"].as_str().unwrap());
    let agent = w.h.agent().to_path_buf();
    assert_eq!(p.parent(), Some(agent.as_path()), "{v}");
    assert_eq!(
        p.file_name().unwrap(),
        "VID_20260117_141148_00_635_1.23s_view_1568x882.jpg",
        "{v}"
    );
    assert_eq!(
        (&v["width"], &v["height"]),
        (&json!(1568), &json!(882)),
        "{v}"
    );
    assert_eq!((&v["frame"], &v["raft"]), (&json!(37), &json!(true)), "{v}");
    let img = r.content[1].as_image().expect("an image");
    assert_eq!(img.mime_type, "image/jpeg");
    let jpg = unb64(&img.data);
    assert!(jpg.starts_with(&[0xff, 0xd8]) && jpg.len() <= PREVIEW_BYTES);
    assert_eq!(std::fs::read(&p).unwrap(), jpg, "the file is the image");
    assert_eq!(v["bytes"], jpg.len());
    assert!(f.calls().contains(&format!("frame {PREVIEW}")));
    // again: past the first; a small frame stays as it is; in a subfolder
    *f.size.lock().unwrap() = [640, 320];
    let r = call(c, "view_frame", json!({})).await;
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    assert!(
        v["path"].as_str().unwrap().ends_with("_view_640x320.jpg"),
        "{v}"
    );
    let r = call(c, "view_frame", json!({ "subdir": "frames/a" })).await;
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    assert_eq!(
        PathBuf::from(v["path"].as_str().unwrap()).parent(),
        Some(agent.join("frames/a").as_path())
    );
    *f.size.lock().unwrap() = [2400, 1350];
    let r = call(c, "view_frame", json!({})).await;
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    assert!(
        v["path"]
            .as_str()
            .unwrap()
            .ends_with("_view_1568x882-2.jpg"),
        "{v}"
    );
    assert!(
        err(c, "view_frame", json!({ "subdir": "../out" }))
            .await
            .contains("`..`")
    );
    // another file open once the frame is drawn (another agent's open_file meanwhile): named as what was drawn
    let mut o = open(
        &d.0.join("in").join("VID_20260117_150000_00_636.insv"),
        true,
    );
    (o.look.lens, o.look.sphere) = (Lens::TinyPlanet, false);
    *f.swap.lock().unwrap() = Some(("frame", Some(o)));
    let r = call(c, "view_frame", json!({})).await;
    let v: Value = serde_json::from_str(&text(&r)).unwrap();
    let n = v["path"].as_str().unwrap();
    assert!(n.contains("VID_20260117_141148_00_635_1.23s_view_"), "{v}");
    assert_eq!(v["recording"], d.rec().display().to_string(), "{v}");
    assert_eq!(v["view"]["view"], "equirect", "{v}");
    f.st.lock().unwrap().open = Some(open(&d.rec(), true));
    // playing, pausing
    let v = json(c, "play", json!({})).await.unwrap();
    assert_eq!(v["playing"], true);
    let v = json(c, "pause", json!({})).await.unwrap();
    assert_eq!(v["playing"], false);
    let st = json(c, "status", json!({})).await.unwrap();
    assert_eq!(
        st["player"]["shows"]["path"],
        d.rec().display().to_string(),
        "{st}"
    );
    assert_eq!(st["player"]["window_shown"], true, "{st}");
    w.end().await;
}

/// What keeps agents off (M4's R3): a live output streaming the Viewer refuses every changing tool but lets
/// view_frame through; a run of the Viewer's refuses open_file only; the window hidden refuses play only; nothing
/// reaches the player meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn refuses() {
    let d = Dir::new("refuses");
    let f = Arc::new(Fake::new());
    f.st.lock().unwrap().open = Some(open(&d.rec(), false));
    let w = window(&d, "read,player", Some(f.clone())).await;
    let c = &w.c;
    f.st.lock().unwrap().streaming = Some("RTMP".into());
    for n in ["open_file", "seek", "play", "pause", "set_view"] {
        assert_eq!(
            err(c, n, args(n, &d)).await,
            format!("{STREAMING} (RTMP)"),
            "{n}"
        );
    }
    assert_eq!(f.calls(), Vec::<String>::new());
    json(c, "view_frame", json!({}))
        .await
        .expect("view_frame while it streams");
    f.st.lock().unwrap().streaming = None;
    f.calls.lock().unwrap().clear();
    for r in [
        "a Deep Track run",
        "auto framing's analysis",
        "a frame grab",
    ] {
        f.st.lock().unwrap().running = Some(r.into());
        let e = err(c, "open_file", args("open_file", &d)).await;
        assert!(e.contains(&format!("runs {r} on the file it shows")), "{e}");
    }
    assert_eq!(f.calls(), Vec::<String>::new());
    json(c, "seek", json!({ "time_s": 2 }))
        .await
        .expect("seek while a run goes on");
    f.st.lock().unwrap().running = None;
    w.shown.store(false, Relaxed);
    assert_eq!(err(c, "play", json!({})).await, HIDDEN);
    assert!(!f.calls().contains(&"play".to_string()));
    json(c, "pause", json!({}))
        .await
        .expect("pause while hidden");
    json(c, "view_frame", json!({}))
        .await
        .expect("view_frame while hidden");
    let st = json(c, "status", json!({})).await.unwrap();
    assert_eq!(st["player"]["window_shown"], false, "{st}");
    w.shown.store(true, Relaxed);
    json(c, "play", json!({})).await.expect("play once shown");
    w.end().await;
}

/// A frame that does not settle: view_frame answers "still stitching" after its wait ([`STITCH`], shortened here),
/// no frame drawn; open_file answers anyway, saying the stitch goes on.
#[tokio::test(flavor = "multi_thread")]
async fn stitching() {
    let d = Dir::new("stitching");
    let f = Arc::new(Fake::new());
    let w = window(&d, "read,player", Some(f.clone())).await;
    f.unsettled.store(usize::MAX, Relaxed);
    let t = Instant::now();
    let v = json(&w.c, "open_file", args("open_file", &d))
        .await
        .unwrap();
    assert!(t.elapsed() >= SETTLE, "{:?}", t.elapsed());
    assert!(
        v["note"].as_str().unwrap().contains("view_frame waits"),
        "{v}"
    );
    let t = Instant::now();
    assert_eq!(err(&w.c, "view_frame", json!({})).await, STITCHING);
    // well past any stall of a loaded machine, still short of a wait of SETTLE and STITCH, or 30 s
    assert!(
        t.elapsed() >= STITCH && t.elapsed() < STITCH + Duration::from_secs(20),
        "{:?}",
        t.elapsed()
    );
    assert!(!f.calls().iter().any(|c| c.starts_with("frame")));
    assert!(std::fs::read_dir(w.h.agent()).map_or(true, |mut d| d.next().is_none()));
    // settled after a few steps: a frame
    f.unsettled.store(4, Relaxed);
    json(&w.c, "view_frame", json!({})).await.expect("settled");
    w.end().await;
}

/// The window's Pause refuses the player tools as any new call; status still answers.
#[tokio::test(flavor = "multi_thread")]
async fn paused() {
    let d = Dir::new("paused");
    let f = Arc::new(Fake::new());
    f.st.lock().unwrap().open = Some(open(&d.rec(), false));
    let w = window(&d, "read,player", Some(f.clone())).await;
    w.h.pause(true);
    for n in SIX {
        assert_eq!(
            err(&w.c, n, args(n, &d)).await,
            format!("{n}: {PAUSED}"),
            "{n}"
        );
    }
    assert_eq!(f.calls(), Vec::<String>::new());
    json(&w.c, "status", json!({}))
        .await
        .expect("status while paused");
    w.h.pause(false);
    json(&w.c, "seek", json!({ "time_s": 1 }))
        .await
        .expect("let on again");
    w.end().await;
}

/// open_file's path, checked as file_info's: absolute, under the read roots (a missing file there says why, one
/// outside does not), an X5 extension, a recording (no photo, no .mp4), its paired files readable too; nothing
/// reaches the player.
#[tokio::test(flavor = "multi_thread")]
async fn paths() {
    let d = Dir::new("paths");
    let f = Arc::new(Fake::new());
    let w = window(&d, "read,player", Some(f.clone())).await;
    let c = &w.c;
    let open = |p: String| json!({ "path": p });
    let out = d.0.join(REC);
    std::fs::write(&out, b"x").unwrap();
    for (p, e) in [
        (out.display().to_string(), "not under a read root"),
        (d.file("a.txt"), "not an X5 file"),
        (d.file("b.insp"), "a photo"),
        (d.file("c.mp4"), "no Insta360 trailer"),
        (REC.to_string(), "give an absolute path"),
        (
            d.file("VID_20260117_141148_00_999.insv"),
            "VID_20260117_141148_00_999.insv: ",
        ),
    ] {
        let x = err(c, "open_file", open(p.clone())).await;
        assert!(x.contains(e), "{p}: {x}");
    }
    #[cfg(unix)]
    {
        // a sibling of the recording linked out of the root
        let s = d.0.join("in").join("VID_20260117_141148_10_635.insv");
        std::os::unix::fs::symlink(&out, &s).unwrap();
        let x = err(c, "open_file", open(d.rec().display().to_string())).await;
        assert!(x.contains("not under a read root"), "{x}");
        std::fs::remove_file(&s).unwrap();
    }
    assert_eq!(f.calls(), Vec::<String>::new());
    #[cfg(unix)]
    {
        // one linked to a file inside the root: the player gets the file checked, not the link (which could point
        // elsewhere by the time it opens)
        let s = d.0.join("in").join("VID_20260117_141148_10_635.insv");
        let x = d.0.join("in").join("x.insv");
        std::fs::write(&x, b"x").unwrap();
        std::os::unix::fs::symlink(&x, &s).unwrap();
        json(c, "open_file", open(d.rec().display().to_string()))
            .await
            .expect("a sibling linked inside the root");
        let w = f.opened.lock().unwrap().take().unwrap();
        assert_eq!(w.main, [d.rec(), x], "{w:?}");
        std::fs::remove_file(&s).unwrap();
        f.calls.lock().unwrap().clear();
    }
    // a proxy beside its recording: the recording with it
    let lrv = d.0.join("in").join("LRV_20260117_141148_01_635.lrv");
    json(c, "open_file", open(lrv.display().to_string()))
        .await
        .expect("the proxy");
    let rec = cam::work::Work {
        main: vec![d.rec()],
        lrv: Some(lrv),
    };
    assert_eq!(f.opened.lock().unwrap().take(), Some(rec));
    // a proxy alone (its recording not copied): the proxy, canonical
    let lone = d.0.join("in").join("lone");
    std::fs::create_dir(&lone).unwrap();
    let p = lone.join("LRV_20260117_160000_01_637.lrv");
    std::fs::write(&p, b"x").unwrap();
    let given = lone.join("..").join("lone").join(p.file_name().unwrap());
    let v = json(c, "open_file", open(given.display().to_string()))
        .await
        .expect("a proxy alone");
    assert_eq!(v["path"], p.display().to_string(), "{v}");
    let proxy = cam::work::Work {
        main: vec![],
        lrv: Some(p),
    };
    assert_eq!(f.opened.lock().unwrap().take(), Some(proxy));
    w.end().await;
}

/// The player's own refusals and failures, in its words: a file it cannot open, the window closing, a run begun
/// under its lock, its own bound passed; a panic; a frame of the wrong size.
#[tokio::test(flavor = "multi_thread")]
async fn fails() {
    let d = Dir::new("fails");
    let f = Arc::new(Fake::new());
    let w = window(&d, "read,player", Some(f.clone())).await;
    let c = &w.c;
    *f.fail.lock().unwrap() = Some(Error::Failed("no Insta360 trailer (eof)".into()));
    assert_eq!(
        err(c, "open_file", args("open_file", &d)).await,
        "no Insta360 trailer (eof)"
    );
    json(c, "open_file", args("open_file", &d)).await.unwrap();
    *f.fail.lock().unwrap() = Some(Error::Closing);
    assert_eq!(err(c, "seek", json!({ "time_s": 1 })).await, CLOSING);
    *f.fail.lock().unwrap() = Some(Error::Busy(format!("{STREAMING} (Syphon)")));
    assert!(err(c, "pause", json!({})).await.contains("(Syphon)"));
    *f.fail.lock().unwrap() = Some(Error::Late(
        "x5desk's window did not open it within 20 s".into(),
    ));
    assert!(
        err(c, "open_file", args("open_file", &d))
            .await
            .contains("within 20 s")
    );
    f.panic.store(true, Relaxed);
    let e = err(c, "seek", json!({ "time_s": 1 })).await;
    assert!(
        e.starts_with("x5desk's window's player panicked: ")
            && e.contains("the fake player's seek panics"),
        "{e}"
    );
    json(c, "seek", json!({ "time_s": 1 }))
        .await
        .expect("the next call goes");
    *f.size.lock().unwrap() = [0, 10];
    assert!(err(c, "view_frame", json!({})).await.contains("0 x 10"));
    w.end().await;
}

/// Every player call answered within its own bound whatever the window does: a state that blocks (status says the
/// player is busy), a seek, a step of the stitch wait (still stitching), a frame's draw, an open past its bound; the
/// calls end unseen.
#[tokio::test(flavor = "multi_thread")]
async fn bounded() {
    let d = Dir::new("bounded");
    let f = Arc::new(Fake::new());
    f.st.lock().unwrap().open = Some(open(&d.rec(), false));
    let w = window(&d, "read,player", Some(f.clone())).await;
    let c = &w.c;
    let stall = |n: &'static str, t: Duration| *f.stall.lock().unwrap() = Some((n, t));
    let longer = Duration::from_secs(1);
    // status: the player busy, the rest answered
    stall("state", QUICK + longer);
    let st = json(c, "status", json!({})).await.unwrap();
    assert_eq!(st["player"], json!({ "available": true, "note": busy() }));
    assert!(st["read_roots"].is_array(), "{st}");
    // a seek, past its bound
    stall("seek", QUICK + longer);
    assert_eq!(err(c, "seek", json!({ "time_s": 2 })).await, busy());
    std::thread::sleep(longer * 2);
    // a step of the stitch wait that blocks: still stitching, no frame drawn
    f.calls.lock().unwrap().clear();
    stall("settle", STITCH + longer * 3);
    assert_eq!(err(c, "view_frame", json!({})).await, STITCHING);
    assert!(
        !f.calls().iter().any(|c| c.starts_with("frame")),
        "{:?}",
        f.calls()
    );
    std::thread::sleep(longer * 4);
    // a draw past its bound
    stall("frame", DRAW + longer);
    let e = err(c, "view_frame", json!({})).await;
    assert_eq!(
        e,
        format!(
            "x5desk's window did not draw the frame within {}; call again",
            secs(DRAW)
        )
    );
    std::thread::sleep(longer * 2);
    // an open past the host's bound for it (the app's own is OPEN)
    assert!(OPENING_FULL > OPEN && OPENING < OPENING_FULL);
    stall("open", OPENING + longer);
    let e = err(c, "open_file", args("open_file", &d)).await;
    assert_eq!(
        e,
        format!(
            "x5desk's window did not open it within {}; it may still open: status or view_frame shows what the \
             Viewer shows",
            secs(OPENING)
        )
    );
    w.end().await;
}

/// A player stuck for good costs the host at most [`CALLS`] blocking threads: those calls answered busy at their
/// bound, the next one too without reaching the player (not even once it is unstuck, when the stuck ones end),
/// `status` saying so; then calls go again.
#[tokio::test(flavor = "multi_thread")]
async fn seats() {
    /// The player unstuck however the test ends (its blocking threads would hang the runtime's end).
    struct Unblock(Arc<Fake>);
    impl Drop for Unblock {
        fn drop(&mut self) {
            self.0.block.store(false, Relaxed)
        }
    }
    let d = Dir::new("seats");
    let f = Arc::new(Fake::new());
    f.st.lock().unwrap().open = Some(open(&d.rec(), false));
    let w = window(&d, "read,player", Some(f.clone())).await;
    let c = &w.c;
    let u = Unblock(f.clone());
    f.block.store(true, Relaxed);
    let seek = || {
        let p = c.peer().clone();
        async move {
            let a = json!({ "time_s": 2 }).as_object().unwrap().clone();
            let r = p.call_tool(CallToolRequestParams::new("seek").with_arguments(a));
            text(&r.await.unwrap())
        }
    };
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..CALLS {
        set.spawn(seek());
    }
    while let Some(r) = set.join_next().await {
        assert_eq!(r.unwrap(), busy());
    }
    let seeks = || f.calls().iter().filter(|c| c.starts_with("seek")).count();
    assert_eq!(seeks(), CALLS);
    // every seat taken: the next call waits for one (SEAT) and answers without a thread of its own
    let t = Instant::now();
    assert_eq!(seek().await, crowded());
    assert!(t.elapsed() >= SEAT, "{:?}", t.elapsed());
    let st = json(c, "status", json!({})).await.unwrap();
    assert_eq!(
        st["player"],
        json!({ "available": true, "note": crowded() })
    );
    drop(u);
    // the stuck calls end (their seeks done late, as the app does them); the one refused never runs
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(seeks(), CALLS);
    json(c, "seek", json!({ "time_s": 3 }))
        .await
        .expect("seats free again");
    assert_eq!(seeks(), CALLS + 1);
    w.end().await;
}

/// Another open (the user's, another agent's) while open_file's settles: not answered as this one's, nor failed as if
/// nothing opened; seek's note on the end from the length the player has once it sought, if it still shows that
/// file.
#[tokio::test(flavor = "multi_thread")]
async fn replaced_meanwhile() {
    let d = Dir::new("replaced");
    let f = Arc::new(Fake::new());
    let w = window(&d, "read,player", Some(f.clone())).await;
    let c = &w.c;
    let y = open(
        &d.0.join("in").join("VID_20260117_150000_00_636.insv"),
        false,
    );
    *f.swap.lock().unwrap() = Some(("settle", Some(y.clone())));
    let e = err(c, "open_file", args("open_file", &d)).await;
    assert_eq!(e, replaced(Some(&y)));
    assert!(e.ends_with("VID_20260117_150000_00_636.insv"), "{e}");
    // a photo opened meanwhile: the Viewer shows no recording
    *f.swap.lock().unwrap() = Some(("settle", None));
    let e = err(c, "open_file", args("open_file", &d)).await;
    assert_eq!(e, replaced(None));
    assert!(e.ends_with("the Viewer shows no X5 recording"), "{e}");
    // the same file as the player has it after the seek: its length then
    f.st.lock().unwrap().open = Some(open(&d.rec(), true));
    let mut s = open(&d.rec(), true);
    s.duration_s = 5.0;
    *f.swap.lock().unwrap() = Some(("seek", Some(s)));
    let v = json(c, "seek", json!({ "time_s": 7 })).await.unwrap();
    assert_eq!(v["note"], "past its end (5 s): the last frame", "{v}");
    // another file by then: the length of the one sought in
    f.st.lock().unwrap().open = Some(open(&d.rec(), true));
    let mut s = y.clone();
    s.duration_s = 5.0;
    *f.swap.lock().unwrap() = Some(("seek", Some(s)));
    let v = json(c, "seek", json!({ "time_s": 7 })).await.unwrap();
    assert!(v.get("note").is_none(), "{v}");
    w.end().await;
}

/// Another open (the user's, another agent's) between a change's read of what the Viewer shows and the change: the
/// change names the file it read, so the player refuses it ([`crate::player::ANOTHER`]) and the file open now is
/// left as it was (each change set to alter it: paused for play, playing for pause).
#[tokio::test(flavor = "multi_thread")]
async fn changed_meanwhile() {
    let d = Dir::new("changed");
    let f = Arc::new(Fake::new());
    let w = window(&d, "read,player", Some(f.clone())).await;
    let c = &w.c;
    let theirs = d.0.join("in").join("VID_20260117_150000_00_636.insv");
    for (n, call) in [
        ("seek", "seek"),
        ("play", "play"),
        ("pause", "pause"),
        ("set_view", "view"),
    ] {
        f.st.lock().unwrap().open = Some(open(&d.rec(), true));
        let mut b = open(&theirs, false);
        b.playing = n == "pause";
        *f.swap.lock().unwrap() = Some(("state", Some(b.clone())));
        let e = err(c, n, args(n, &d)).await;
        assert_eq!(e, crate::player::ANOTHER, "{n}");
        let last = f.calls().last().cloned().unwrap_or_default();
        assert!(last.starts_with(call), "{n}: made, and refused: {last}");
        assert_eq!(f.st.lock().unwrap().open, Some(b), "{n}: theirs untouched");
    }
    w.end().await;
}

/// A call that gets no seat within [`SEAT`] is not made, though one frees well within its bound: it would run with
/// little of its bound left, after its tool answered; `go` is looked at once it has a seat, the call not made if it
/// says no.
#[tokio::test(flavor = "multi_thread")]
async fn late_seat() {
    let f = Arc::new(Fake::new());
    f.st.lock().unwrap().open = Some(open(Path::new("/x/VID.insv"), false));
    let s = Seat::new(f.clone());
    let all = s.free.clone().acquire_many_owned(CALLS as u32).await;
    // freed halfway between the wait for a seat and the call's bound
    let free = SEAT + (QUICK - SEAT) / 2;
    assert!(free > SEAT && free < QUICK);
    let t = tokio::spawn(async move {
        tokio::time::sleep(free).await;
        drop(all)
    });
    let t0 = Instant::now();
    let x = Path::new("/x/VID.insv");
    let r = within(&s, QUICK, ready, move |p| p.seek(x, 2.0)).await;
    assert_eq!(r, Err(No::Crowded));
    assert!(t0.elapsed() >= SEAT, "{:?}", t0.elapsed());
    t.await.unwrap();
    // a seat free at once; the call made only if `go` lets it
    let r = within(
        &s,
        QUICK,
        || Err("held off".into()),
        move |p| p.seek(x, 3.0),
    )
    .await;
    assert_eq!(r, Ok(Err("held off".to_string())));
    assert_eq!(f.calls(), Vec::<String>::new());
    let r = within(&s, QUICK, ready, move |p| p.seek(x, 4.0)).await;
    assert_eq!(r, Ok(Ok(())));
    assert_eq!(f.calls(), ["seek 4"]);
    assert_eq!(s.free.available_permits(), CALLS);
}

/// A call that changes the player looks again once it has its seat: Pause since open_file came, the window hidden
/// since play came (each waiting for a seat meanwhile, its state read slowed so the test takes them all first); the
/// player never sees either.
#[tokio::test(flavor = "multi_thread")]
async fn rechecked() {
    let d = Dir::new("rechecked");
    let f = Arc::new(Fake::new());
    f.st.lock().unwrap().open = Some(open(&d.rec(), false));
    let w = window(&d, "read,player", Some(f.clone())).await;
    let s = w.h.sh.player().unwrap();
    let ms = Duration::from_millis;
    for n in ["open_file", "play"] {
        // its state read holds a seat for a while; every seat taken here as it ends, the call's own wait after that
        *f.stall.lock().unwrap() = Some(("state", ms(300)));
        let p = w.c.peer().clone();
        let a = args(n, &d).as_object().unwrap().clone();
        let call = tokio::spawn(async move {
            let r = p.call_tool(CallToolRequestParams::new(n).with_arguments(a));
            text(&r.await.unwrap())
        });
        while f.stall.lock().unwrap().is_some() {
            tokio::time::sleep(ms(5)).await
        }
        let all = s.free.clone().acquire_many_owned(CALLS as u32).await;
        // past its first look, then changed while it waits for a seat (SEAT)
        tokio::time::sleep(ms(50)).await;
        match n {
            "open_file" => w.h.pause(true),
            _ => w.shown.store(false, Relaxed),
        }
        tokio::time::sleep(ms(100)).await;
        drop(all);
        let want = match n {
            "open_file" => format!("{n}: {PAUSED}"),
            _ => HIDDEN.into(),
        };
        assert_eq!(call.await.unwrap(), want, "{n}");
        assert_eq!(f.calls(), Vec::<String>::new(), "{n}");
        w.h.pause(false);
        w.shown.store(true, Relaxed);
    }
    w.end().await;
}

/// Once the player opened the file, open_file never answers as a call not made ("busy; call again" would have the
/// agent open it again): a state read that does not come says it opened; a settling step that found no seat counts
/// as not settled.
#[tokio::test(flavor = "multi_thread")]
async fn opened_then() {
    let d = Dir::new("openedthen");
    let f = Arc::new(Fake::new());
    let w = window(&d, "read,player", Some(f.clone())).await;
    let longer = Duration::from_secs(1);
    // the open slowed, and the read after it past its bound
    *f.stall.lock().unwrap() = Some(("open", Duration::from_millis(300)));
    let p = w.c.peer().clone();
    let a = args("open_file", &d).as_object().unwrap().clone();
    let call = tokio::spawn(async move {
        let r = p.call_tool(CallToolRequestParams::new("open_file").with_arguments(a));
        r.await.unwrap()
    });
    while f.stall.lock().unwrap().is_some() {
        tokio::time::sleep(Duration::from_millis(5)).await
    }
    *f.stall.lock().unwrap() = Some(("state", QUICK + longer));
    let r = call.await.unwrap();
    assert_eq!(r.is_error, Some(true));
    assert_eq!(
        text(&r),
        format!(
            "opened it, but x5desk's window's player has not answered since (no answer within {}): status or \
             view_frame shows what the Viewer shows",
            secs(QUICK)
        )
    );
    assert!(f.calls()[0].starts_with("open "), "{:?}", f.calls());
    std::thread::sleep(longer * 2);
    w.end().await;
    // what it answers from each outcome
    let rec = d.rec();
    let mine = [Some(rec.clone()), None];
    let st = |p: &Path| St {
        open: Some(open(p, true)),
        ..Default::default()
    };
    let said = |r: Result<CallToolResult, String>| r.map(|r| r.structured_content.unwrap());
    let v = said(opened(&mine, Err(No::Crowded), Ok(Ok(st(&rec))))).unwrap();
    assert_eq!(v["path"], rec.display().to_string(), "{v}");
    assert!(
        v["note"].as_str().unwrap().contains("still being stitched"),
        "{v}"
    );
    let v = said(opened(&mine, Ok(Ok(true)), Ok(Ok(st(&rec))))).unwrap();
    assert!(v.get("note").is_none(), "{v}");
    let since = |why: &str| {
        format!(
            "opened it, but x5desk's window's player has not answered since ({why}): status or view_frame shows \
             what the Viewer shows"
        )
    };
    let e = said(opened(&mine, Ok(Ok(true)), Err(No::Crowded))).unwrap_err();
    assert_eq!(e, since(&format!("{CALLS} calls to it still unanswered")));
    let e = said(opened(&mine, Err(No::Crowded), Err(No::Late))).unwrap_err();
    assert_eq!(e, since(&format!("no answer within {}", secs(QUICK))));
    let closing = Error::Closing.to_string();
    let e = said(opened(&mine, Ok(Err(closing.clone())), Err(No::Late))).unwrap_err();
    assert_eq!(e, since(&closing));
    // the Viewer shows its file: a settling's error as it is; another's file: replaced
    let e = said(opened(&mine, Ok(Err(closing.clone())), Ok(Ok(st(&rec))))).unwrap_err();
    assert_eq!(e, closing);
    let other = d.0.join("in").join("VID_20260117_150000_00_636.insv");
    let e = said(opened(&mine, Err(No::Crowded), Ok(Ok(st(&other))))).unwrap_err();
    assert_eq!(e, replaced(Some(&open(&other, true))));
}

/// The player tier is the user's consent to drive the Viewer: without it, or narrowed out by a client's `--tiers`
/// (a front's `_meta`), each tool is refused on a window's host with a player too, nothing reaching it.
#[tokio::test(flavor = "multi_thread")]
async fn consent() {
    let d = Dir::new("consent");
    let f = Arc::new(Fake::new());
    f.st.lock().unwrap().open = Some(open(&d.rec(), false));
    let w = window(&d, "read", Some(f.clone())).await;
    for n in SIX {
        let e = err(&w.c, n, args(n, &d)).await;
        assert!(
            e.starts_with(&format!("{n} is in the player tier, which is not enabled")),
            "{e}"
        );
    }
    w.end().await;
    let w = window(&d, "read,player", Some(f.clone())).await;
    for n in SIX {
        let mut p = CallToolRequestParams::new(n.to_string())
            .with_arguments(args(n, &d).as_object().unwrap().clone());
        let mut m = rmcp::model::RequestMetaObject::default();
        m.insert(crate::front::NARROW.into(), json!("read"));
        p.meta = Some(m);
        let r = w.c.call_tool(p).await.unwrap();
        assert_eq!(r.is_error, Some(true), "{n}");
        assert_eq!(
            text(&r),
            left_out(n, Tier::Player, Tiers::parse("read").unwrap())
        );
    }
    assert_eq!(f.calls(), Vec::<String>::new());
    w.end().await;
}

/// The waits as the window's host has them (shortened in these tests): `view_frame`'s 30 s for the first stitch as
/// its description says; `open_file` and `view_frame` each answer within [`WAIT_MAX`] whatever the window does.
#[test]
fn full_waits() {
    assert_eq!(STITCH_FULL, Duration::from_secs(30));
    assert_eq!(OPENING_FULL, OPEN + Duration::from_secs(5));
    let max = Duration::from_secs_f64(WAIT_MAX);
    // its state, the open, the settling (two steps past it at most), what it shows then
    assert!(QUICK_FULL + OPENING_FULL + SETTLE_FULL + STEP * 2 + QUICK_FULL <= max);
    // what it shows, the settling, the draw
    assert!(QUICK_FULL + STITCH_FULL + STEP * 2 + DRAW_FULL <= max);
    let d = TOOLS.iter().find(|d| d.name == "view_frame").unwrap();
    assert!(
        d.desc
            .contains(&format!("up to {} s", STITCH_FULL.as_secs())),
        "{}",
        d.desc
    );
    assert!(STITCH < STITCH_FULL && SETTLE < SETTLE_FULL && QUICK < QUICK_FULL && DRAW < DRAW_FULL);
    // the wait for a seat leaves every call most of its bound, an open more than the app's own and a few seconds (the
    // host never gives up on an open before the app does)
    assert!(SEAT_FULL <= QUICK_FULL / 2 && SEAT < SEAT_FULL);
    assert!(OPENING_FULL - SEAT_FULL >= OPEN + Duration::from_secs(3));
}

/// The checks of what set_view asks; a stem cut at a character's end; a save numbered past a `.part` and a file.
#[test]
fn bits() {
    let a = |v: Value| aim(&serde_json::from_value(v).unwrap());
    for (n, lens, sphere) in [
        ("tiny_planet", Some(Lens::TinyPlanet), false),
        ("wide", Some(Lens::Wide), false),
        ("linear", Some(Lens::Linear), false),
        ("narrow", Some(Lens::Narrow), false),
        ("equirect", None, true),
    ] {
        let want = Aim {
            lens,
            sphere: Some(sphere),
            ..Default::default()
        };
        assert_eq!(a(json!({ "view": n })).unwrap(), want, "{n}");
    }
    assert_eq!(
        a(json!({ "view": "equirect", "yaw_deg": -30 })).unwrap(),
        Aim {
            sphere: Some(true),
            yaw: Some(330.0),
            ..Default::default()
        }
    );
    // any finite yaw stays finite as f32, within 0 to 360
    for y in [1e39, -1e39, f64::MAX, 359.999999999, -1e-30, 720.0] {
        let x = a(json!({ "yaw_deg": y })).unwrap().yaw.unwrap();
        assert!(x.is_finite() && (0.0..360.0).contains(&x), "{y}: {x}");
    }
    assert_eq!(a(json!({ "dewarp": false })).unwrap().dewarp, Some(false));
    assert!(a(json!({ "pitch_deg": -90.5 })).is_err());
    assert!(a(json!({ "fov_deg": 361 })).is_err());
    let s = "é".repeat(100);
    assert!(cut(&s).len() <= STEM && s.starts_with(cut(&s)));
    assert_eq!(cut("VID_1"), "VID_1");
    let d = Dir::new("bits");
    let j = [0xff, 0xd8, 1, 2];
    std::fs::write(d.0.join("f.jpg.part"), b"").unwrap();
    std::fs::write(d.0.join("f-2.jpg"), b"").unwrap();
    let p = save(&d.0, "f.jpg", &j).unwrap();
    assert_eq!(p, d.0.join("f-3.jpg"));
    assert_eq!(std::fs::read(&p).unwrap(), j);
    assert!(!media::part::of(&p).exists());
}

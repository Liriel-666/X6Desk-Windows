//! Activity's logic: the MCP host's job files read (lines that don't parse left out), its reading and a dead host's
//! jobs merged in, the agents' rows, the groups and the filter, the header's counts, and a cancel reaching a host.

use super::{host::*, *};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn tmp(n: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("x5desk-act-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

/// A host's files in `d`: a download job of two files (one done, one waiting), an export done, a still unfinished,
/// and lines that don't parse in both job files (no JSON, no UTF-8, no job).
fn files(d: &Path) -> [SystemTime; 3] {
    // as kept: in ms
    let now = UNIX_EPOCH + Duration::from_millis(ms(SystemTime::now()));
    let t = [0, 1, 2].map(|s| now - Duration::from_secs(60 - s));
    let a = d.join("agent");
    let uri = |e: &str| format!("/DCIM/Camera01/VID_20260201_101010_00_700.{e}");
    let dst = |e: &str| a.join(format!("VID_20260201_101010_00_700.{e}"));
    let job = json!({
        "job": "h1.ab12-1", "keys": ["/DCIM/Camera01/VID_20260201_101010_700_"], "at_ms": ms(t[0]),
        "files": [
            { "uri": uri("insv"), "dst": dst("insv"), "size": 1000 },
            { "uri": uri("lrv"), "dst": dst("lrv") },
        ],
    });
    let mut j =
        format!("# x5desk mcp jobs: one JSON object a line\n{job}\nnot json\n").into_bytes();
    j.extend(b"\xff\xfe\n{\"job\": 7}\n");
    std::fs::write(d.join("mcp-jobs"), j).unwrap();
    let q = format!(
        "done\t{}\t\t{}\nqueued\t{}\t\t{}\n",
        uri("insv"),
        dst("insv").display(),
        uri("lrv"),
        dst("lrv").display()
    );
    std::fs::write(d.join("mcp-downloads"), q).unwrap();
    let export = json!({
        "job": "h1.ab12-2", "kind": "export", "at_ms": ms(t[1]), "src": ["/v/VID_20260116_152935_00_603.insv"],
        "dst": a.join("VID_20260116_152935_00_603_flat1080.mp4"), "lane": "export",
        "settings": { "preset": "flat1080", "output": "flat", "width": 1920, "height": 1080, "blur": ["faces"] },
        "frames": 1886, "bytes": 1, "end": { "state": "done", "frames": 1886, "secs": 72.4, "bytes": 154_000_000 },
    });
    let still = json!({
        "job": "h1.ab12-3", "kind": "still", "at_ms": ms(t[2]), "src": ["/v/VID_20260116_153856_00_604.insv"],
        "dst": a.join("VID_20260116_153856_00_604_0210.jpg"), "lane": "still",
        "settings": { "output": "360", "width": 5760, "height": 2880, "time_s": 130.0, "blur": [] },
        "frames": 1, "bytes": 1,
    });
    let r = format!(
        "# x5desk mcp renders: one JSON object a line\n{export}\n{{\"job\": \"x\"}}\n{still}\n"
    );
    std::fs::write(d.join("mcp-renders"), r).unwrap();
    t
}

/// The files as the window reads them: oldest first, a download job's state from the queue (a running one is kept as
/// queued), a render's from its end; what each makes; lines that don't parse counted and left out; no files, no jobs.
#[test]
fn read_files() {
    let d = tmp("read");
    let t = files(&d);
    let (v, bad) = read(&d).unwrap();
    assert_eq!(bad, 4);
    let s: Vec<(&str, &str, SystemTime)> = v.iter().map(|j| (j.h.as_str(), j.st, j.at)).collect();
    assert_eq!(
        s,
        [
            ("h1.ab12-1", "queued", t[0]),
            ("h1.ab12-2", "done", t[1]),
            ("h1.ab12-3", "queued", t[2])
        ]
    );
    assert_eq!((&v[0].what, v[0].bytes), (&What::Dl(2), 1000));
    assert_eq!(
        v[1].what,
        What::Export("Flat 1080p H.264 · faces blurred".into())
    );
    assert_eq!((v[1].secs, v[1].bytes), (72.4, 154_000_000));
    let still = What::Still(
        "VID_20260116_153856_00_604.insv".into(),
        130.0,
        [5760, 2880],
    );
    assert_eq!((&v[2].what, v[2].total), (&still, 1));
    // the queue was read, never written
    assert!(!d.join("mcp-downloads.new").exists());
    let none = tmp("read-none");
    assert_eq!(read(&none).unwrap(), (vec![], 0));
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_dir_all(&none);
}

/// The host's `job_list` by handle: downloads in bytes, renders in frames, the note; a row without a handle, a kind or
/// a known state left out.
#[test]
fn live_rows() {
    let v = json!({ "jobs": [
        { "job": "a-1", "kind": "download", "state": "running", "done_bytes": 5, "total_bytes": 9,
          "note": "waits for the camera: call camera_connect" },
        { "job": "a-2", "kind": "export", "state": "queued", "frames_done": 0, "frames_total": 655 },
        { "job": "a-3", "kind": "still", "state": "sideways" },
        { "kind": "export", "state": "done" },
        { "job": "a-5", "state": "done" },
    ], "total": 5 });
    let m = live(&v);
    assert_eq!(m.len(), 2);
    let l = &m["a-1"];
    assert_eq!((l.st, l.done, l.total), ("running", 5, 9));
    assert!(l.note.as_deref().unwrap().contains("camera_connect"));
    assert_eq!((m["a-2"].st, m["a-2"].total), ("queued", 655));
    assert!(live(&json!({ "nothing": 1 })).is_empty());
}

/// An answer: a protocol error and a tool's error are why, a result its structured content.
#[test]
fn answers() {
    let e = json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32602, "message": "unknown tool" } });
    assert_eq!(answer(&e), Err("unknown tool".into()));
    let r = json!({ "id": 2, "result": { "isError": true, "content": [{ "type": "text", "text": "not enabled" }] } });
    assert_eq!(answer(&r), Err("not enabled".into()));
    let ok =
        json!({ "id": 3, "result": { "isError": false, "structuredContent": { "jobs": [] } } });
    assert_eq!(answer(&ok), Ok(json!({ "jobs": [] })));
}

fn job(h: &str, what: What, st: &'static str) -> Job {
    Job {
        h: h.into(),
        what,
        dst: PathBuf::from(format!("/a/agent/{h}.mp4")),
        at: SystemTime::now(),
        st,
        done: 0,
        total: 0,
        err: String::new(),
        secs: 0.0,
        bytes: 0,
        note: None,
        rate: None,
    }
}

/// With the host's reading a job takes its state and progress, its rate from a second on; without a host an
/// unfinished render ends cancelled as the next host settles it, a download stopped; a host without a reading changes
/// nothing.
#[test]
fn merged() {
    let v = vec![
        job("a-1", What::Dl(2), "queued"),
        job("a-2", What::Export("x".into()), "queued"),
        job("a-3", What::Export("x".into()), "done"),
    ];
    let mut seen = HashMap::new();
    let t0 = Instant::now();
    let gone = merge(v.clone(), false, None, &mut seen, t0);
    let st: Vec<&str> = gone.iter().map(|j| j.st).collect();
    assert_eq!(st, ["stopped", "cancelled", "done"]);
    assert_eq!(gone[1].err, ::mcp::renders::GONE);
    assert_eq!(merge(v.clone(), true, None, &mut seen, t0), v);
    let l = |st, done, total| Live {
        st,
        done,
        total,
        note: None,
    };
    let mut m = HashMap::from([
        ("a-1".to_string(), l("running", 1000, 4000)),
        ("a-2".to_string(), l("running", 10, 100)),
    ]);
    let a = merge(v.clone(), true, Some(&m), &mut seen, t0);
    assert_eq!(
        (a[1].st, a[1].done, a[1].total, a[1].rate),
        ("running", 10, 100, None)
    );
    m.insert("a-2".into(), l("running", 50, 100));
    let b = merge(
        v.clone(),
        true,
        Some(&m),
        &mut seen,
        t0 + Duration::from_secs(2),
    );
    assert_eq!(b[1].rate, Some(20.0));
    assert_eq!(b[0].rate, None, "no progress since the first reading");
    m.insert("a-2".into(), l("done", 100, 100));
    merge(v, true, Some(&m), &mut seen, t0 + Duration::from_secs(3));
    assert_eq!(
        seen.keys().collect::<Vec<_>>(),
        ["a-1"],
        "a finished job's rate goes"
    );
}

/// An agent's rows as the design draws them: an export running with its frames, rate and time left, and Cancel; a
/// still done with its size; one waiting after the one before it in its lane, Cancel only while its host runs; a
/// failure in the danger colour.
#[test]
fn agent_rows() {
    let mut r = job("a-1", What::Export("Flat 1080p H.264".into()), "running");
    (r.done, r.total, r.rate) = (1240, 4376, Some(44.0));
    r.dst = "/a/agent/VID_20260116_155612_00_608_flat1080.mp4".into();
    let x = agent(&r, 0, None, true, None);
    assert_eq!(
        (x.kind, x.grp, x.name.as_str(), x.sub.as_str()),
        (
            Kind::Agent,
            0,
            "VID_20260116_155612_00_608_flat1080.mp4",
            "Export for an agent · Flat 1080p H.264 → agent folder"
        )
    );
    assert_eq!(
        (x.s1.as_str(), x.s2.as_str()),
        ("1240 of 4376 frames", "44.0 frames/s · 1:11 left")
    );
    assert!((x.bar.unwrap() - 1240.0 / 4376.0).abs() < 1e-6);
    assert_eq!(x.acts, [Act::Cancel]);
    let mut s = job(
        "a-2",
        What::Still(
            "VID_20260116_153856_00_604.insv".into(),
            130.0,
            [5760, 2880],
        ),
        "done",
    );
    s.secs = 4.2;
    let x = agent(&s, 1, None, true, None);
    assert_eq!(
        x.sub,
        "Still for an agent · VID …604 at 2:10.00 → agent folder"
    );
    assert_eq!(
        (x.grp, x.s1.as_str(), x.s2.as_str(), &x.acts[..]),
        (2, "Done in 0:04", "5760 × 2880 JPEG", &[Act::Show][..])
    );
    let w = job("a-3", What::Export("x".into()), "queued");
    let x = agent(&w, 2, Some(&r), true, None);
    assert_eq!(
        (x.grp, x.s1.as_str(), x.s2.as_str()),
        (1, "Queued", "after VID …flat1080")
    );
    assert_eq!(x.acts, [Act::Cancel]);
    assert!(agent(&w, 2, None, false, None).acts.is_empty());
    let mut d = job("a-4", What::Dl(2), "queued");
    d.note = Some("waits for the camera: call camera_connect".into());
    let x = agent(&d, 3, None, true, None);
    assert_eq!(
        (x.s2.as_str(), x.sub.as_str()),
        (
            "waiting for the camera",
            "Download for an agent · 2 files → agent folder"
        )
    );
    let mut f = job("a-5", What::Export("x".into()), "failed");
    f.err = "the GPU was lost".into();
    let x = agent(&f, 4, None, true, None);
    assert_eq!(
        (x.bad, x.s1.as_str(), x.s2.as_str()),
        (true, "Failed", "the GPU was lost")
    );
}

fn r(kind: Kind, grp: usize, name: &str) -> Row {
    Row {
        kind,
        i: 0,
        grp,
        icon: DOWNLOAD,
        name: name.into(),
        tip: String::new(),
        sub: String::new(),
        bar: None,
        s1: String::new(),
        s2: String::new(),
        why: None,
        bad: false,
        acts: vec![],
    }
}

/// The groups in order with only the kind shown, empty ones left out; the header counts every kind.
#[test]
fn groups_and_filter() {
    let rows = [
        r(Kind::Download, 3, "old"),
        r(Kind::Download, 0, "dl"),
        r(Kind::Export, 1, "ex"),
        r(Kind::Agent, 0, "ag"),
        r(Kind::Agent, 2, "done"),
    ];
    let names = |s| {
        groups(&rows, s)
            .into_iter()
            .map(|(g, v)| (g, v.iter().map(|r| r.name.as_str()).collect::<Vec<_>>()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(None),
        [
            (0, vec!["dl", "ag"]),
            (1, vec!["ex"]),
            (2, vec!["done"]),
            (3, vec!["old"])
        ]
    );
    assert_eq!(
        names(Some(Kind::Agent)),
        [(0, vec!["ag"]), (2, vec!["done"])]
    );
    assert_eq!(names(Some(Kind::Export)), [(1, vec!["ex"])]);
    assert_eq!(
        head(3, 2),
        "3 running · 2 waiting · downloads, exports and agents' jobs"
    );
    assert_eq!(
        head(0, 0),
        "Nothing running · downloads, exports and agents' jobs"
    );
    assert_eq!(
        head(0, 1),
        "1 waiting · downloads, exports and agents' jobs"
    );
    assert_eq!(
        ["downloads", "exports", "agents", "", "x"].map(Kind::parse),
        [
            Some(Kind::Download),
            Some(Kind::Export),
            Some(Kind::Agent),
            None,
            None
        ]
    );
    assert_eq!(short("VID_20260117_135110_00_631.insv"), "VID …631");
    assert_eq!(short("plain.mp4"), "plain");
    let t = UNIX_EPOCH + Duration::from_secs(86400 * 3 + 3600);
    assert_eq!((day(t, 0), day(t, -7200), day(t, 23 * 3600)), (3, 2, 4));
}

/// The agents' rows: the unfinished ones and those finished today, not older ones (the host keeps them) nor those
/// Clear finished took off.
#[test]
fn agents_today() {
    let ctx = egui::Context::default();
    let mut a = Agents::new(&ctx, None, Ok(None));
    let mut old = job("a-1", What::Export("x".into()), "done");
    old.at = SystemTime::now() - Duration::from_secs(3 * 86400);
    let v = vec![
        old,
        job("a-2", What::Export("x".into()), "done"),
        job("a-3", What::Export("x".into()), "running"),
    ];
    *a.snap.lock().unwrap() = Snap {
        jobs: v,
        read: true,
        host: true,
        ..Default::default()
    };
    let names = |a: &mut Agents| a.rows().into_iter().map(|r| r.name).collect::<Vec<_>>();
    assert_eq!(names(&mut a), ["a-2.mp4", "a-3.mp4"]);
    assert_eq!(a.busy(), 1);
    a.clear();
    assert_eq!(names(&mut a), ["a-3.mp4"]);
}

/// Waits up to `secs` for `f`.
fn until(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// A cancel reaches the host: nothing is asked of a host while Activity doesn't show its jobs; shown, its
/// `job_list` (MCP 2026-07-28, no handshake) gives the export's progress; Cancel sends `job_cancel` with its handle,
/// and the export ends as the host settles it. The host here is a socket of the test's answering as the host would.
#[cfg(unix)]
#[test]
fn cancel_reaches_the_host() {
    use std::io::{BufRead, BufReader, Write};
    let d = tmp("cancel");
    let rec = json!({
        "job": "t1.0000-1", "kind": "export", "at_ms": ms(SystemTime::now()), "src": ["/v/v627.insv"],
        "dst": d.join("agent/v627_flat1080.mp4"), "lane": "export", "settings": { "preset": "flat1080" },
        "frames": 100, "bytes": 1,
    });
    std::fs::write(d.join("mcp-renders"), format!("{rec}\n")).unwrap();
    // the lock a host holds while it runs
    let lock = std::fs::File::create(d.join("mcp-downloads.lock")).unwrap();
    lock.lock().unwrap();
    let ep = d.join("mcp.sock");
    let l = std::os::unix::net::UnixListener::bind(&ep).unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<(String, Value, Value)>();
    std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        let mut w = s.try_clone().unwrap();
        let mut cancelled = false;
        for line in BufReader::new(s).lines() {
            let Ok(line) = line else { return };
            let v: Value = serde_json::from_str(&line).unwrap();
            let p = &v["params"];
            let name = p["name"].as_str().unwrap_or("").to_string();
            cancelled |= name == "job_cancel";
            let st = if cancelled { "cancelled" } else { "running" };
            let sc = match name.as_str() {
                "job_list" => json!({ "jobs": [{ "job": "t1.0000-1", "kind": "export", "state": st,
                                                 "frames_done": 40, "frames_total": 100 }], "total": 1 }),
                _ => json!({ "job": "t1.0000-1", "state": st }),
            };
            let a = json!({ "jsonrpc": "2.0", "id": v["id"], "result": { "isError": false, "structuredContent": sc,
                                                                         "content": [] } });
            writeln!(w, "{a}").unwrap();
            let _ = tx.send((name, p["arguments"].clone(), p["_meta"].clone()));
        }
    });
    let ctx = egui::Context::default();
    let mut a = Agents::new(&ctx, Some((d.clone(), Some(d.join("agent")))), Ok(Some(ep)));
    assert!(
        until(10, || a.snap.lock().unwrap().host),
        "the lock says a host runs"
    );
    assert!(
        rx.recv_timeout(Duration::from_millis(1500)).is_err(),
        "asked while not shown"
    );
    a.look.store(true, std::sync::atomic::Ordering::Relaxed);
    let s1 = |a: &mut Agents| a.rows().first().map(|r| r.s1.clone());
    assert!(
        until(10, || s1(&mut a).as_deref() == Some("40 of 100 frames")),
        "{:?}",
        s1(&mut a)
    );
    let (n, args, meta) = rx.recv().unwrap();
    assert_eq!((n.as_str(), &args), ("job_list", &json!({ "limit": 500 })));
    assert_eq!(
        meta["io.modelcontextprotocol/protocolVersion"],
        "2026-07-28"
    );
    let rows = a.rows();
    assert_eq!(rows[0].acts, [Act::Cancel]);
    assert_eq!(a.act(rows[0].i, Act::Cancel), Ok(None));
    assert!(
        until(10, || s1(&mut a).as_deref() == Some("Canceled")),
        "{:?}",
        s1(&mut a)
    );
    let got: Vec<(String, Value)> = rx.try_iter().map(|x| (x.0, x.1)).collect();
    assert!(
        got.contains(&("job_cancel".into(), json!({ "job": "t1.0000-1" }))),
        "{got:?}"
    );
    assert!(a.err().is_none());
    drop(a);
    let _ = std::fs::remove_dir_all(&d);
}

/// Jobs of one ms in the files listed as made, as `job_list` lists them (`job::seq`: by number, 9 before 10), whatever
/// the order of their records: a render that ended moves to the end of `mcp-renders`, and downloads are read first.
#[test]
fn read_order() {
    let d = tmp("order");
    let at = ms(SystemTime::now());
    let rec = |n: u64| {
        json!({
            "job": format!("h1.ab12-{n}"), "kind": "still", "at_ms": at, "src": ["/v/v.insv"],
            "dst": d.join(format!("agent/v{n}.jpg")), "lane": "still", "settings": { "time_s": 1.0 },
            "frames": 1, "bytes": 1,
        })
    };
    let r: Vec<String> = [10, 3, 9].map(|n| rec(n).to_string()).into();
    std::fs::write(d.join("mcp-renders"), r.join("\n") + "\n").unwrap();
    let job = json!({
        "job": "h1.ab12-4", "keys": ["k"], "at_ms": at,
        "files": [{ "uri": "/DCIM/Camera01/v4.insv", "dst": d.join("agent/v4.insv") }],
    });
    // an older one first all the same
    let old = json!({
        "job": "h1.ab12-11", "keys": ["k"], "at_ms": at - 1,
        "files": [{ "uri": "/DCIM/Camera01/v11.insv", "dst": d.join("agent/v11.insv") }],
    });
    std::fs::write(d.join("mcp-jobs"), format!("{job}\n{old}\n")).unwrap();
    let (v, bad) = read(&d).unwrap();
    assert_eq!(bad, 0);
    let hs: Vec<&str> = v.iter().map(|j| j.h.as_str()).collect();
    assert_eq!(
        hs,
        [
            "h1.ab12-11",
            "h1.ab12-3",
            "h1.ab12-4",
            "h1.ab12-9",
            "h1.ab12-10"
        ]
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// A host the test plays on `s` (`tag` names the way it is reached): `job_list` shows one export running until a
/// `job_cancel`; each call, and the connection's end, sent to `tx` with the tag.
#[cfg(unix)]
fn host(
    s: std::os::unix::net::UnixStream,
    tag: &'static str,
    tx: std::sync::mpsc::Sender<(&'static str, String)>,
) {
    use std::io::{BufRead, BufReader, Write};
    std::thread::spawn(move || {
        let mut w = s.try_clone().unwrap();
        let mut cancelled = false;
        for line in BufReader::new(s).lines() {
            let Ok(line) = line else { break };
            let v: Value = serde_json::from_str(&line).unwrap();
            let name = v["params"]["name"].as_str().unwrap_or("").to_string();
            cancelled |= name == "job_cancel";
            let st = if cancelled { "cancelled" } else { "running" };
            let sc = match name.as_str() {
                "job_list" => json!({ "jobs": [{ "job": "t1.0000-1", "kind": "export", "state": st,
                                                 "frames_done": 40, "frames_total": 100 }], "total": 1 }),
                _ => json!({ "job": "t1.0000-1", "state": st }),
            };
            let a = json!({ "jsonrpc": "2.0", "id": v["id"], "result": { "isError": false, "structuredContent": sc,
                                                                         "content": [] } });
            if writeln!(w, "{a}").is_err() {
                break;
            }
            let _ = tx.send((tag, name));
        }
        let _ = tx.send((tag, "end".into()));
    });
}

/// This window's own hosting as the test plays it: which way its host is reached, whether it gives a connection; each
/// one it gives served by [`host`] as `own`.
#[cfg(unix)]
struct Fake {
    way: std::sync::Arc<std::sync::Mutex<Via>>,
    gives: std::sync::Arc<std::sync::atomic::AtomicBool>,
    tx: std::sync::mpsc::Sender<(&'static str, String)>,
}

#[cfg(unix)]
impl Own for Fake {
    fn via(&self) -> Via {
        *self.way.lock().unwrap()
    }

    fn conn(&self) -> Option<std::os::unix::net::UnixStream> {
        if !self.gives.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        host(b, "own", self.tx.clone());
        Some(a)
    }
}

/// The host reached over this window's own connection while it hosts, over the endpoint while another process does,
/// and changed over within seconds when that changes, without a new `Agents`: the endpoint's reading first; the
/// window hosts: the endpoint's connection let go of, nothing asked of the endpoint while the window gives no
/// connection, then the reading and a Cancel over the window's own; the window no longer hosts: its connection let go
/// of, the endpoint's reading again.
#[cfg(unix)]
#[test]
fn own_or_endpoint() {
    use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering::Relaxed};
    let d = tmp("own");
    let rec = json!({
        "job": "t1.0000-1", "kind": "export", "at_ms": ms(SystemTime::now()), "src": ["/v/v627.insv"],
        "dst": d.join("agent/v627_flat1080.mp4"), "lane": "export", "settings": { "preset": "flat1080" },
        "frames": 100, "bytes": 1,
    });
    std::fs::write(d.join("mcp-renders"), format!("{rec}\n")).unwrap();
    let lock = std::fs::File::create(d.join("mcp-downloads.lock")).unwrap();
    lock.lock().unwrap();
    let ep = d.join("mcp.sock");
    let l = std::os::unix::net::UnixListener::bind(&ep).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let t2 = tx.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(s) = s else { return };
            host(s, "endpoint", t2.clone())
        }
    });
    let (way, gives) = (
        Arc::new(std::sync::Mutex::new(Via::Endpoint)),
        Arc::new(AtomicBool::new(false)),
    );
    let f = Fake {
        way: way.clone(),
        gives: gives.clone(),
        tx,
    };
    let ctx = egui::Context::default();
    let at = Some((d.clone(), Some(d.join("agent"))));
    let mut a = Agents::with(&ctx, at, Ok(Some(ep)), Some(Box::new(f)));
    a.look.store(true, Relaxed);
    // the next call or end seen within `secs`, skipping the job_lists of `skip`
    let next = |secs: u64, skip: &str| {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok((t, n)) if !(t == skip && n == "job_list") => break Some((t, n)),
                Ok(_) => {}
                Err(_) => break None,
            }
        }
    };
    assert_eq!(next(10, ""), Some(("endpoint", "job_list".into())));
    *way.lock().unwrap() = Via::Own;
    assert_eq!(next(5, "endpoint"), Some(("endpoint", "end".into())));
    assert_eq!(
        next(2, ""),
        None,
        "nothing asked while the window gives no connection"
    );
    gives.store(true, Relaxed);
    assert_eq!(next(5, ""), Some(("own", "job_list".into())));
    let rows = a.rows();
    assert_eq!(a.act(rows[0].i, Act::Cancel), Ok(None));
    assert_eq!(next(5, "own"), Some(("own", "job_cancel".into())));
    // the window's connection's end and the endpoint's reading, in either order
    *way.lock().unwrap() = Via::Endpoint;
    let (mut seen, end) = (vec![], Instant::now() + Duration::from_secs(5));
    while seen.len() < 2
        && let Ok(x) = rx.recv_timeout(end.saturating_duration_since(Instant::now()))
    {
        if !seen.contains(&x) && x != ("own", "job_list".into()) {
            seen.push(x)
        }
    }
    seen.sort();
    assert_eq!(
        seen,
        [("endpoint", "job_list".into()), ("own", "end".into())]
    );
    drop(a);
    let _ = std::fs::remove_dir_all(&d);
}

/// An export running in the files of a host that holds them (its lock taken), in a temp dir `name`; the lock.
#[cfg(unix)]
fn running(name: &str) -> (PathBuf, std::fs::File) {
    let d = tmp(name);
    let rec = json!({
        "job": "t1.0000-1", "kind": "export", "at_ms": ms(SystemTime::now()), "src": ["/v/v627.insv"],
        "dst": d.join("agent/v627_flat1080.mp4"), "lane": "export", "settings": { "preset": "flat1080" },
        "frames": 100, "bytes": 1,
    });
    std::fs::write(d.join("mcp-renders"), format!("{rec}\n")).unwrap();
    let lock = std::fs::File::create(d.join("mcp-downloads.lock")).unwrap();
    lock.lock().unwrap();
    (d, lock)
}

/// While the endpoint is this window's own socket and its host is not there yet (its attach), nothing is written to
/// the endpoint, whose backlog nobody reads until the window serves (then as an endpoint's client): no connection
/// made there, a Cancel pressed meanwhile not failed but sent over the window's own connection once its host is
/// there, after that connection answered a job_list.
#[cfg(unix)]
#[test]
fn own_waits() {
    use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering::Relaxed};
    let (d, _lock) = running("wait");
    let ep = d.join("mcp.sock");
    // bound, never accepting: as the window's socket before it serves
    let l = std::os::unix::net::UnixListener::bind(&ep).unwrap();
    l.set_nonblocking(true).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let way = Arc::new(std::sync::Mutex::new(Via::Wait));
    let f = Fake {
        way: way.clone(),
        gives: Arc::new(AtomicBool::new(true)),
        tx,
    };
    let ctx = egui::Context::default();
    let at = Some((d.clone(), Some(d.join("agent"))));
    let mut a = Agents::with(&ctx, at, Ok(Some(ep)), Some(Box::new(f)));
    a.look.store(true, Relaxed);
    // nothing in the backlog
    let nothing = |l: &std::os::unix::net::UnixListener| {
        let r = l.accept().map(drop).map_err(|e| e.kind());
        r == Err(std::io::ErrorKind::WouldBlock)
    };
    std::thread::sleep(Duration::from_millis(2500));
    assert!(nothing(&l), "a connection to the endpoint while waiting");
    let s = a.snap.lock().unwrap().clone();
    assert_eq!((s.read, s.err, s.live), (true, None, false));
    let rows = a.rows();
    assert_eq!(rows[0].acts, [Act::Cancel]);
    assert_eq!(a.act(rows[0].i, Act::Cancel), Ok(None));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(nothing(&l), "a connection to the endpoint for the Cancel");
    assert!(
        rx.try_recv().is_err(),
        "the window's own connection while waiting"
    );
    assert_eq!(a.err(), None, "the Cancel failed while waiting");
    *way.lock().unwrap() = Via::Own;
    let calls: Vec<String> = (0..2)
        .map(|_| rx.recv_timeout(Duration::from_secs(5)).expect("a call").1)
        .collect();
    assert_eq!(calls, ["job_list", "job_cancel"]);
    let canceled = || a.rows().first().map(|r| r.s1.clone()) == Some("Canceled".into());
    assert!(until(10, canceled), "{:?}", a.snap.lock().unwrap().err);
    assert!(nothing(&l), "a connection to the endpoint");
    drop(a);
    let _ = std::fs::remove_dir_all(&d);
}

/// This window's own hosting whose attach takes the kept files' lock in the very look at its way that turns `Own` (as
/// `Host::attach` takes it before the window stores its host): `Wait` until `go`, then the lock taken (once) and
/// `Own`; each connection it gives served by [`host`] as `own`.
#[cfg(unix)]
struct Takes {
    go: std::sync::Arc<std::sync::atomic::AtomicBool>,
    lock: std::sync::Mutex<Option<std::fs::File>>,
    dir: PathBuf,
    tx: std::sync::mpsc::Sender<(&'static str, String)>,
}

#[cfg(unix)]
impl Own for Takes {
    fn via(&self) -> Via {
        if !self.go.load(std::sync::atomic::Ordering::Relaxed) {
            return Via::Wait;
        }
        let mut g = self.lock.lock().unwrap();
        if g.is_none() {
            let f = std::fs::File::create(self.dir.join("mcp-downloads.lock")).unwrap();
            f.lock().unwrap();
            *g = Some(f)
        }
        Via::Own
    }

    fn conn(&self) -> Option<std::os::unix::net::UnixStream> {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        host(b, "own", self.tx.clone());
        Some(a)
    }
}

/// A Cancel pressed while the window waits for its host goes to that host also when the window's attach takes the
/// kept files' lock in the round its way turns `Own` (the host before it let go of the lock, nobody held it since):
/// the way read before the lock, that round sees a host and sends the Cancel over the window's own connection, after
/// a job_list, instead of failing it as "x5desk mcp does not run".
#[cfg(unix)]
#[test]
fn own_attaches() {
    use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering::Relaxed};
    let (d, old) = running("attach");
    let (tx, rx) = std::sync::mpsc::channel();
    let go = Arc::new(AtomicBool::new(false));
    let f = Takes {
        go: go.clone(),
        lock: std::sync::Mutex::default(),
        dir: d.clone(),
        tx,
    };
    let ctx = egui::Context::default();
    let at = Some((d.clone(), Some(d.join("agent"))));
    let mut a = Agents::with(&ctx, at, Ok(None), Some(Box::new(f)));
    a.look.store(true, Relaxed);
    let host = |a: &Agents| a.snap.lock().unwrap().host;
    assert!(until(10, || host(&a)), "the host before the window's");
    let rows = a.rows();
    assert_eq!(rows[0].acts, [Act::Cancel]);
    assert_eq!(a.act(rows[0].i, Act::Cancel), Ok(None));
    // that host ends: nobody holds the kept files until the window's attach takes them
    drop(old);
    assert!(until(10, || !host(&a)), "the lock let go of");
    assert_eq!(a.err(), None, "the Cancel failed while waiting");
    go.store(true, Relaxed);
    let calls: Vec<String> = (0..2)
        .map(|_| rx.recv_timeout(Duration::from_secs(5)).expect("a call").1)
        .collect();
    assert_eq!(calls, ["job_list", "job_cancel"], "{:?}", a.err());
    let canceled = || a.rows().first().map(|r| r.s1.clone()) == Some("Canceled".into());
    assert!(until(10, canceled), "{:?}", a.snap.lock().unwrap().err);
    assert_eq!(a.err(), None);
    drop(a);
    let _ = std::fs::remove_dir_all(&d);
}

/// A Cancel goes only over a connection that answered: a host bound but not serving yet (a headless one waiting for
/// the kept files) takes the connection into its backlog and answers nothing; the Cancel fails here, and what was
/// written there, read once that host serves, is the job_list that went first, no job_cancel that would run then.
#[cfg(unix)]
#[test]
fn cancel_after_an_answer() {
    use std::io::{BufRead, BufReader};
    let (d, _lock) = running("answer");
    let ep = d.join("mcp.sock");
    let l = std::os::unix::net::UnixListener::bind(&ep).unwrap();
    let ctx = egui::Context::default();
    let mut a = Agents::new(&ctx, Some((d.clone(), Some(d.join("agent")))), Ok(Some(ep)));
    assert!(until(10, || a.snap.lock().unwrap().read), "the files read");
    let rows = a.rows();
    assert_eq!(a.act(rows[0].i, Act::Cancel), Ok(None));
    let failed = || {
        (a.snap.lock().unwrap().err.as_deref()).is_some_and(|e| e.starts_with("Cancel t1.0000-1: "))
    };
    assert!(until(20, failed), "{:?}", a.snap.lock().unwrap().err);
    l.set_nonblocking(true).unwrap();
    let (s, _) = l.accept().expect("Activity's connection in the backlog");
    s.set_nonblocking(true).unwrap();
    let names: Vec<String> = (BufReader::new(s).lines().map_while(Result::ok))
        .map(|l| {
            serde_json::from_str::<Value>(&l).unwrap()["params"]["name"]
                .as_str()
                .map(String::from)
        })
        .collect::<Option<_>>()
        .unwrap();
    assert_eq!(names, ["job_list"]);
    drop(a);
    let _ = std::fs::remove_dir_all(&d);
}

/// The Agents header's host line for each state of this window's hosting: while it hosts, with what it lends agents
/// and their count; while a headless host finishes its jobs first, with what for (an export's share, a still's, how
/// many renders, its recording with its time and timer, a delete, a timed recording's start, several of them) and
/// Take over now; another window, an older x5desk mcp, the split endpoint (danger, mcp's reason as tooltip), another
/// host that stays; a failure with Retry, none where Retry cannot act (its takeover's task ended); the passing
/// states; without a hosting, why. The Camera place's wait text.
#[cfg(unix)]
#[test]
fn head_lines() {
    use head::{HostAct, line};
    use mcp::{endpoint, window::HostSt::*};
    let l = |st| {
        let x = line(&st, true);
        (x.text, x.bad, x.act)
    };
    let ok = |s: &str, a| (s.to_string(), false, a);
    assert_eq!(
        l(Hosting { clients: 2 }),
        ok(
            "Agents work through this window: its camera session and GPU (2 connected)",
            None
        )
    );
    let busy = |renders: Vec<(&str, f64)>| endpoint::Busy {
        renders: (renders.into_iter().enumerate())
            .map(|(i, (k, x))| (format!("h-{i}"), k.to_string(), x))
            .collect(),
        recording: None,
        deleting: false,
        timed: false,
        lent: true,
        retry: Duration::from_secs(5),
    };
    let take = Some(HostAct::Take);
    assert_eq!(
        l(Waiting {
            busy: busy(vec![("export", 0.423)])
        }),
        ok(
            "An agent's x5desk mcp is finishing an export (42 %); this window takes over then",
            take
        )
    );
    let w = |b: &endpoint::Busy| head::wait(b);
    assert_eq!(w(&busy(vec![("still", 0.1)])), "a still (10 %)");
    assert_eq!(w(&busy(vec![("still", 0.1), ("export", 0.0)])), "2 renders");
    assert_eq!(w(&busy(vec![])), "its jobs");
    let mut b = busy(vec![]);
    b.recording = Some((74.0, None));
    assert_eq!(w(&b), "its recording (1:14)");
    b.recording = Some((74.0, Some(46.0)));
    assert_eq!(w(&b), "its recording (1:14, its timer stops it in 0:46)");
    let mut b = busy(vec![("export", 0.5)]);
    (b.deleting, b.timed) = (true, true);
    assert_eq!(
        w(&b),
        "an export (50 %), a delete on the camera and a timed recording's start"
    );
    b.timed = false;
    assert_eq!(w(&b), "an export (50 %) and a delete on the camera");
    assert_eq!(
        head::camera(&busy(vec![("export", 0.5)])),
        "An agent's x5desk mcp has the camera while it finishes an export (50 %); this window takes it over then"
    );
    for why in [endpoint::WINDOW, endpoint::ANOTHER] {
        assert_eq!(
            l(Client { why: why.into() }),
            ok(
                "Another x5desk window hosts agents; this one takes over once it closes",
                None
            )
        );
    }
    assert_eq!(
        l(Client {
            why: mcp::window::OLD.into()
        }),
        ok(
            "An older x5desk mcp hosts agents and cannot hand them to this window; restart the agent's session",
            None
        )
    );
    let why = format!(
        "{}; it hosts them once its own camera is connected",
        mcp::window::SPLIT
    );
    let x = line(&Client { why: why.clone() }, true);
    assert!(x.bad && x.tip == Some(why) && x.act.is_none(), "{x:?}");
    assert_eq!(
        l(Client {
            why: mcp::window::DROPPED.into()
        }),
        ok(
            "An agent's x5desk mcp hosts: the x5desk mcp that hosts closed the connection without answering; this \
             window asks again every 30 s",
            None
        )
    );
    let e = "the agents' endpoint: No such file or directory (os error 2)";
    assert_eq!(
        l(Failed(e.into())),
        (
            format!("This window hosts no agents: {e}"),
            true,
            Some(HostAct::Retry)
        )
    );
    let gone = "the window's host ended with its camera worker";
    assert_eq!(
        line(&Failed(gone.into()), false).act,
        None,
        "Retry cannot act"
    );
    assert_eq!(
        l(Starting),
        ok("This window is taking the agents over", None)
    );
    assert_eq!(l(Ending), ok("This window hands the agents back", None));
    let n = head::none(e);
    assert_eq!(
        (n.text, n.bad, n.act),
        (format!("This window hosts no agents: {e}"), true, None)
    );
}

/// The Agents header as drawn (its texts and buttons in the AccessKit tree, in order, which are what the header kept
/// of the pass for the test hook, `Head::drew`): while this window hosts, Pause agents while this window is open (or
/// Resume and what pausing does, while paused), Stop agents' jobs, the lasting stop, the recent calls newest first
/// with their times, Show log; the memory note; while another hosts its line, Take over now and Show log, none of
/// Pause, Stop and the calls; Retry beside the host line after a failure; without a hosting its line alone. Each
/// button pressed gives its own act; under All only that agents are paused, with Resume.
#[test]
fn head_shows() {
    use head::{Act, Head, HostAct, Line};
    let s = 12 * 3600 + 34 * 60 + 56;
    let (at, when) = (
        UNIX_EPOCH + Duration::from_secs(s),
        crate::library::secs(crate::library::stamp(s as i64)),
    );
    let calls = [
        "endpoint 1 status {} ok 1 ms",
        "endpoint 1 file_info {\"path\":\"/[redacted].insv\"} error: x 2 ms",
    ];
    let mut h = Head {
        line: Line {
            text: "Agents work through this window: its camera session and GPU (1 connected)"
                .into(),
            tip: None,
            bad: false,
            act: None,
        },
        hosts: true,
        paused: false,
        memory: None,
        calls: calls.iter().map(|c| (at, c.to_string())).collect(),
        log: Some("/a/mcp.log".into()),
        off: 0,
        drew: vec![],
    };
    let raw = |ev: Vec<egui::Event>| egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 900.0),
        )),
        events: ev,
        ..Default::default()
    };
    let draw = |ctx: &egui::Context, h: &mut Head, all: bool, ev: Vec<egui::Event>| {
        let mut a = None;
        let mut o = ctx.run_ui(raw(ev), |ui| {
            a = match all {
                false => h.ui(ui),
                true => h.paused_ui(ui),
            }
        });
        o.textures_delta.clear();
        (
            a,
            o.platform_output.accesskit_update.expect("AccessKit is on"),
        )
    };
    // what a first pass draws (a context of its own: no tooltip of an earlier pass's pointer), in tree order: the
    // labels' texts and the buttons' labels; the same as the header kept of it
    let drawn = |h: &mut Head, all: bool| {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        ctx.enable_accesskit();
        let (_, u) = draw(&ctx, h, all, vec![]);
        let m: HashMap<_, _> = u.nodes.iter().map(|(i, x)| (*i, x)).collect();
        let (mut v, mut st) = (vec![], vec![u.tree.expect("its root").root]);
        while let Some(i) = st.pop() {
            let Some(x) = m.get(&i) else { continue };
            match x.role() {
                egui::Role::Label => v.extend(x.value().map(String::from)),
                egui::Role::Button => v.extend(x.label().map(String::from)),
                _ => {}
            }
            st.extend(x.children().iter().rev())
        }
        assert_eq!(v, h.drew, "as kept for the hook");
        v
    };
    let lasting = "For a lasting stop, switch the tiers off in Settings › AI agents.";
    let paused =
        "Paused while this window is open: agents' new calls are refused, what runs goes on.";
    let newest = [format!("{when}{}", calls[1]), format!("{when}{}", calls[0])];
    let line = h.line.text.clone();
    assert_eq!(
        drawn(&mut h, false),
        [
            "AGENTS",
            &line,
            "Pause agents while this window is open",
            "Stop agents' jobs",
            lasting,
            "RECENT CALLS",
            "Show log",
            &newest[0],
            &newest[1],
        ]
    );
    // the buttons drawn, by label and centre, and what a click on one gives
    let ctx = egui::Context::default();
    crate::theme::apply(&ctx);
    ctx.enable_accesskit();
    let pass = |h: &mut Head, all: bool, ev: Vec<egui::Event>| {
        let (a, u) = draw(&ctx, h, all, ev);
        let btns: Vec<(String, egui::Pos2)> = (u.nodes.iter())
            .filter(|(_, x)| x.role() == egui::Role::Button)
            .filter_map(|(_, x)| {
                let b = x.bounds()?;
                let m = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
                Some((x.label()?.to_string(), m))
            })
            .collect();
        (a, btns)
    };
    let click = |h: &mut Head, all: bool, label: &str| {
        let (_, b) = pass(h, all, vec![]);
        let names: Vec<&str> = b.iter().map(|x| x.0.as_str()).collect();
        let Some(m) = b.iter().find(|x| x.0 == label).map(|x| x.1) else {
            return (None, names.join(", "));
        };
        let e = |pressed| egui::Event::PointerButton {
            pos: m,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let got = [egui::Event::PointerMoved(m), e(true), e(false)]
            .into_iter()
            .filter_map(|x| pass(h, all, vec![x]).0)
            .collect::<Vec<_>>();
        assert!(got.len() <= 1, "{got:?}");
        (got.first().copied(), names.join(", "))
    };
    assert_eq!(
        click(&mut h, false, "Pause agents while this window is open").0,
        Some(Act::Pause)
    );
    assert_eq!(click(&mut h, false, "Stop agents' jobs").0, Some(Act::Stop));
    assert_eq!(click(&mut h, false, "Show log").0, Some(Act::Log));
    let (none, names) = click(&mut h, false, "Take over now");
    assert!(none.is_none() && !names.contains("Resume"), "{names}");
    h.paused = true;
    assert_eq!(click(&mut h, false, "Resume").0, Some(Act::Resume));
    assert_eq!(
        drawn(&mut h, false),
        [
            "AGENTS",
            &line,
            "Resume",
            "Stop agents' jobs",
            paused,
            lasting,
            "RECENT CALLS",
            "Show log",
            &newest[0],
            &newest[1],
        ]
    );
    assert_eq!(
        click(&mut h, true, "Resume").0,
        Some(Act::Resume),
        "under All"
    );
    assert_eq!(
        drawn(&mut h, true),
        ["Agents are paused while this window is open", "Resume"]
    );
    // another hosts: its line, its button and Show log (the agents' log is that host's too), as the window fills it
    h = Head {
        line: Line {
            text:
                "An agent's x5desk mcp is finishing an export (42 %); this window takes over then"
                    .into(),
            tip: None,
            bad: false,
            act: Some(HostAct::Take),
        },
        hosts: false,
        paused: false,
        memory: None,
        calls: vec![],
        log: Some("/a/mcp.log".into()),
        off: 0,
        drew: vec![],
    };
    let line = h.line.text.clone();
    assert_eq!(
        drawn(&mut h, false),
        ["AGENTS", &line, "Take over now", "Show log"]
    );
    let (a, names) = click(&mut h, false, "Take over now");
    assert_eq!(
        (a, names.as_str()),
        (Some(Act::Host(HostAct::Take)), "Take over now, Show log")
    );
    h.line.act = Some(HostAct::Retry);
    assert_eq!(drawn(&mut h, false), ["AGENTS", &line, "Retry", "Show log"]);
    assert_eq!(
        click(&mut h, false, "Retry").0,
        Some(Act::Host(HostAct::Retry))
    );
    // a host that keeps agents' jobs in memory, no call yet
    (h.line.act, h.hosts) = (None, true);
    h.memory = Some("/c/mcp-downloads.lock: another host holds the download queue".into());
    assert_eq!(
        drawn(&mut h, false),
        [
            "AGENTS",
            &line,
            "Pause agents while this window is open",
            "Stop agents' jobs",
            lasting,
            "This window's host keeps agents' jobs in memory, so Activity lists none of them and they end with it: \
             /c/mcp-downloads.lock: another host holds the download queue",
            "RECENT CALLS",
            "Show log",
            "No calls yet",
        ]
    );
    // no hosting: why, alone
    h = Head {
        line: Line {
            text: "This window hosts no agents: why".into(),
            tip: None,
            bad: true,
            act: None,
        },
        hosts: false,
        paused: false,
        memory: None,
        calls: vec![],
        log: None,
        off: 0,
        drew: vec![],
    };
    assert_eq!(
        drawn(&mut h, false),
        ["AGENTS", "This window hosts no agents: why"]
    );
}

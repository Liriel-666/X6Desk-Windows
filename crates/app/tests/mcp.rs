//! `x5desk mcp` as clients start it: the real binary, `--sim`, on an endpoint in a temp dir (never the user's; in
//! `/tmp` when its path would not fit `sun_path`; home, config, cache and temp dirs point into the temp dir too, and
//! on macOS `CFFIXED_USER_HOME`, which Core ML's cache follows), driven over its stdio with the JSON-RPC lines of a
//! 2025-11-25 client. Every child is killed and reaped when its guard drops, also when a test fails.

use child::Only;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, OnceLock, mpsc},
    time::{Duration, Instant},
};

/// `p` canonical and plain: the form `mcp::paths::readable` takes (it refuses std's verbatim `\\?\` form on Windows).
fn canonical(p: impl AsRef<Path>) -> PathBuf {
    PathBuf::from(mcp::paths::shown(&std::fs::canonicalize(p).unwrap()))
}

/// A temp dir of the test's and its endpoint, removed whole when it drops.
struct Tmp {
    d: PathBuf,
    /// the endpoint the processes of this test share: a pipe named after the test, or a socket in `d`
    ep: PathBuf,
    /// a short dir of the socket's own when `d`'s path would not fit `sun_path`
    short: Option<PathBuf>,
}

impl Tmp {
    fn new(name: &str) -> Tmp {
        let n = format!("x5mcp-{name}-{}", std::process::id());
        let d = std::env::temp_dir().join(&n);
        let _ = std::fs::remove_dir_all(&d);
        for s in ["home", "config", "cache", "tmp"] {
            std::fs::create_dir_all(d.join(s)).unwrap();
        }
        #[cfg(unix)]
        let short = (d.join("mcp.sock").as_os_str().len() >= mcp::endpoint::SUN).then(|| {
            let s = Path::new("/tmp").join(&n);
            let _ = std::fs::remove_dir_all(&s);
            std::fs::create_dir_all(&s).unwrap();
            s
        });
        #[cfg(not(unix))]
        let short = None;
        let ep = match cfg!(windows) {
            true => format!(r"\\.\pipe\x5desk-test-{name}-{}", std::process::id()).into(),
            false => short.as_ref().unwrap_or(&d).join("mcp.sock"),
        };
        Tmp { d, ep, short }
    }

    /// The endpoint the processes of this test share.
    fn endpoint(&self) -> PathBuf {
        self.ep.clone()
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.d);
        if let Some(s) = &self.short {
            let _ = std::fs::remove_dir_all(s);
        }
    }
}

/// `x5desk <args>` with the test's dirs and endpoint.
fn x5desk(t: &Tmp, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_x5desk"));
    c.stdio_only()
        .args(args)
        .env("X5DESK_MCP_ENDPOINT", t.endpoint())
        .env("HOME", t.d.join("home"))
        .env("CFFIXED_USER_HOME", t.d.join("home"))
        .env("XDG_CONFIG_HOME", t.d.join("config"))
        .env("XDG_CACHE_HOME", t.d.join("cache"))
        .env("TMPDIR", t.d.join("tmp"))
        // Windows' temp dir
        .env("TMP", t.d.join("tmp"))
        .env("TEMP", t.d.join("tmp"))
        .env("USERPROFILE", t.d.join("home"))
        .env("APPDATA", t.d.join("config"))
        .env("LOCALAPPDATA", t.d.join("cache"))
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("X5DESK_TEST")
        .env_remove("X5DESK_MCP_TIERS");
    c
}

/// A running `x5desk mcp --sim`.
struct Kid {
    c: Child,
    stdin: Option<ChildStdin>,
    /// stdout's lines as they come
    out: mpsc::Receiver<String>,
    /// all of stdout and stderr so far
    all: Arc<Mutex<Vec<String>>>,
    err: Arc<Mutex<String>>,
    next: u64,
    /// a 2026-07-28 client: no handshake, its version and capabilities in every request's `_meta`
    modern: bool,
}

impl Drop for Kid {
    fn drop(&mut self) {
        let _ = self.c.kill();
        let _ = self.c.wait();
    }
}

fn spawn(t: &Tmp, env: &[(&str, &str)]) -> Kid {
    spawn_args(t, &["mcp", "--sim"], env)
}

fn spawn_args(t: &Tmp, args: &[&str], env: &[(&str, &str)]) -> Kid {
    let mut c = x5desk(t, args);
    c.envs(env.iter().copied());
    spawn_cmd(c)
}

/// Runs `c` with its stdio piped.
fn spawn_cmd(mut c: Command) -> Kid {
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut c = c.spawn().unwrap();
    let (tx, out) = mpsc::channel();
    let (all, err) = (
        Arc::new(Mutex::new(vec![])),
        Arc::new(Mutex::new(String::new())),
    );
    let (o, a) = (c.stdout.take().unwrap(), all.clone());
    std::thread::spawn(move || {
        for l in BufReader::new(o).lines() {
            let Ok(l) = l else { break };
            a.lock().unwrap().push(l.clone());
            let _ = tx.send(l);
        }
    });
    let (mut e, ee) = (c.stderr.take().unwrap(), err.clone());
    std::thread::spawn(move || {
        let mut b = [0; 4096];
        while let Ok(n @ 1..) = e.read(&mut b) {
            ee.lock()
                .unwrap()
                .push_str(&String::from_utf8_lossy(&b[..n]));
        }
    });
    Kid {
        stdin: c.stdin.take(),
        c,
        out,
        all,
        err,
        next: 0,
        modern: false,
    }
}

impl Kid {
    fn send(&mut self, v: Value) {
        let i = self.stdin.as_mut().unwrap();
        writeln!(i, "{v}").unwrap();
        i.flush().unwrap();
    }

    fn request(&mut self, method: &str, mut params: Value) -> u64 {
        self.next += 1;
        let id = self.next;
        if self.modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": { "name": "x5desk-test", "version": "1" },
            });
        }
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    /// The answer to request `id`, notifications on the way skipped.
    fn answer(&mut self, id: u64) -> Value {
        self.answer_in(id, 20).0
    }

    /// The answer to request `id` within `secs`, and the notifications before it.
    fn answer_in(&mut self, id: u64, secs: u64) -> (Value, Vec<Value>) {
        let (end, mut notes) = (Instant::now() + Duration::from_secs(secs), vec![]);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let l = (self.out.recv_timeout(left)).unwrap_or_else(|e| {
                panic!(
                    "no answer to {id}: {e}; stderr:\n{}",
                    self.err.lock().unwrap()
                )
            });
            let v: Value = serde_json::from_str(&l).unwrap();
            if v["id"] == id {
                return (v, notes);
            }
            if v.get("id").is_none() {
                notes.push(v)
            }
        }
    }

    /// The 2025-11-25 handshake.
    fn init(&mut self) -> Value {
        let p = json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "x5desk-test", "version": "1" },
        });
        let id = self.request("initialize", p);
        let r = self.answer(id);
        self.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        r
    }

    /// A tool call's answer: a result or an error.
    fn call(&mut self, name: &str, args: Value) -> Value {
        let id = self.request("tools/call", json!({ "name": name, "arguments": args }));
        self.answer(id)
    }

    /// A tool call's JSON, which must succeed.
    fn ok(&mut self, name: &str, args: Value) -> Value {
        let r = self.call(name, args);
        assert_eq!(r["result"]["isError"], false, "{name}: {r}");
        r["result"]["structuredContent"].clone()
    }

    /// Ends stdin and waits for the exit.
    fn close(&mut self) -> ExitStatus {
        drop(self.stdin.take());
        self.wait()
    }

    fn wait(&mut self) -> ExitStatus {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            if let Some(s) = self.c.try_wait().unwrap() {
                return s;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("still running; stderr:\n{}", self.err.lock().unwrap())
    }

    fn stderr(&self) -> String {
        self.err.lock().unwrap().clone()
    }
}

/// Every line on stdout is JSON-RPC, a forced `println!` lands on stderr, the marker and the camera's access-point
/// password never on stdout, and stdin's end stops the host cleanly: exit 0, its socket and temp dir gone.
#[test]
fn stdout_is_protocol() {
    let t = Tmp::new("stdout");
    let mut k = spawn(&t, &[("X5DESK_TEST", "mcp-print")]);
    let r = k.init();
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25", "{r}");
    assert_eq!(r["result"]["serverInfo"]["name"], "x5desk");
    let id = k.request("tools/list", json!({}));
    let tools = k.answer(id);
    assert!(
        tools["result"]["tools"].as_array().unwrap().len() > 10,
        "{tools}"
    );
    let s = k.ok("status", json!({}));
    assert_eq!(
        (
            &s["host"]["kind"],
            &s["host"]["simulated_camera"],
            &s["client"],
            &s["protocol"]
        ),
        (
            &json!("headless"),
            &json!(true),
            &json!("stdio"),
            &json!("2025-11-25")
        )
    );
    assert_eq!(k.ok("camera_connect", json!({}))["connection"], "on");
    k.ok("camera_status", json!({}));
    assert!(
        !k.ok("album_list", json!({}))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    if !cfg!(windows) {
        assert!(t.endpoint().exists(), "the host's socket");
    }
    assert!(k.close().success(), "stderr:\n{}", k.stderr());
    // the reader thread has seen stdout's end once the process is gone and its pipe drained
    std::thread::sleep(Duration::from_millis(200));
    let all = k.all.lock().unwrap().clone();
    assert_eq!(all.len(), 6, "an answer to each request");
    for l in &all {
        let v: Value =
            serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON on stdout: {l:?}: {e}"));
        assert_eq!(v["jsonrpc"], "2.0", "{l}");
        assert!(
            !l.contains(mcp::sim::MARKER) && !l.contains(mcp::sim::AP),
            "{l}"
        );
    }
    let e = k.stderr();
    assert!(
        e.contains("X5DESK_TEST=mcp-print: a line printed on stdout"),
        "{e}"
    );
    assert!(!e.contains(mcp::sim::MARKER) && !e.contains(mcp::sim::AP));
    assert!(!t.endpoint().exists(), "the socket goes with its host");
    let left: Vec<_> = std::fs::read_dir(t.d.join("tmp")).unwrap().collect();
    assert!(
        left.is_empty(),
        "the simulated camera's temp dir goes with its host: {left:?}"
    );
}

/// A start-again variable the process did not set itself (`X5DESK_MCP_AGAIN`: inherited from another process, or
/// naming stdio, closed descriptors or nothing) starts afresh: said on stderr, nothing of the process's closed, stdout
/// the protocol's (a `println!` on stderr), the client served as on any start.
#[cfg(unix)]
#[test]
fn again_afresh() {
    let t = Tmp::new("again");
    for v in ["$$:0:1", "$$:1:2", "$$:97:98", "x", "1:3:4"] {
        let x = x5desk(&t, &[]);
        let mut c = Command::new("/bin/sh");
        c.stdio_only();
        for (k, val) in x.get_envs() {
            match val {
                Some(val) => c.env(k, val),
                None => c.env_remove(k),
            };
        }
        // the shell's pid ($$) is the server's: exec keeps it
        c.arg("-c")
            .arg(format!("X5DESK_MCP_AGAIN=\"{v}\" exec \"$0\" mcp --sim"))
            .arg(env!("CARGO_BIN_EXE_x5desk"))
            .env("X5DESK_TEST", "mcp-print");
        let mut k = spawn_cmd(c);
        let r = k.init();
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25", "{v}: {r}");
        let s = k.ok("status", json!({}));
        assert_eq!(
            (&s["client"], &s["host"]["kind"]),
            (&json!("stdio"), &json!("headless")),
            "{v}: {s}"
        );
        assert!(k.close().success(), "{v}: {}", k.stderr());
        let e = k.stderr();
        assert!(
            e.contains("x5desk mcp: X5DESK_MCP_AGAIN=") && e.contains("; starting afresh"),
            "{v}: {e}"
        );
        assert!(!e.contains("started again"), "{v}: {e}");
        assert!(
            e.contains("X5DESK_TEST=mcp-print: a line printed on stdout"),
            "{v}: {e}"
        );
        for l in k.all.lock().unwrap().iter() {
            let j: Value = serde_json::from_str(l).unwrap_or_else(|e| panic!("{v}: {l:?}: {e}"));
            assert_eq!(j["jsonrpc"], "2.0", "{v}: {l}");
        }
    }
}

/// A process started again that cannot read what the one before handed over (here a hand-over file still linked) ends
/// at once: said, exit 1, the client's stdout at its end with nothing on it (a front without the client's handshake
/// would serve it uninitialised).
#[cfg(unix)]
#[test]
fn again_refused() {
    let t = Tmp::new("refused");
    let f = t.d.join("handover.json");
    let h = json!({ "v": 1, "init": null, "inited": null, "lines": [], "rest": [], "skip": false });
    std::fs::write(&f, h.to_string()).unwrap();
    let x = x5desk(&t, &[]);
    let mut c = Command::new("/bin/sh");
    c.stdio_only();
    for (k, val) in x.get_envs() {
        match val {
            Some(val) => c.env(k, val),
            None => c.env_remove(k),
        };
    }
    // the shell's pid ($$) is the server's: exec keeps it; fd 6 a copy of stdout, as the process before hands it over
    c.arg("-c")
        .arg("exec 5<\"$1\" 6>&1; X5DESK_MCP_AGAIN=\"$$:5:6\" exec \"$0\" mcp --sim")
        .arg(env!("CARGO_BIN_EXE_x5desk"))
        .arg(&f);
    let mut k = spawn_cmd(c);
    let s = k.wait();
    // stdout's end, nothing on it
    let end = k.out.recv_timeout(Duration::from_secs(10));
    let said =
        "X5DESK_MCP_AGAIN: not an unlinked file; the client's session not handed over; ending";
    let t0 = Instant::now();
    while !k.stderr().contains(said) && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20))
    }
    let e = k.stderr();
    assert_eq!(s.code(), Some(1), "{e}");
    assert!(e.contains(said), "{e}");
    assert!(
        matches!(end, Err(mpsc::RecvTimeoutError::Disconnected)),
        "{end:?}"
    );
}

/// Status's host id once it is not `not`, calls that meet the host's end (-32603) tried again.
fn host_id(k: &mut Kid, not: &str) -> String {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        let r = k.call("status", json!({}));
        if let Some(e) = r.get("error") {
            assert_eq!(e["code"], -32603, "{r}");
            assert_eq!(e["message"], "host ended; try again");
            continue;
        }
        let s = &r["result"]["structuredContent"];
        let id = s["host"]["id"].as_str().unwrap().to_string();
        if id != not {
            // the new host saw the replayed 2025-11-25 handshake; a 2026-07-28 client needs none
            let v = if k.modern { "2026-07-28" } else { "2025-11-25" };
            assert_eq!(s["protocol"], v, "{s}");
            return id;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("no new host; stderr:\n{}", k.stderr())
}

/// Three clients share the first one's host (one of them on 2026-07-28); with it killed, the others elect one of
/// them, the 2025-11-25 client's handshake replayed, and agree on it.
#[test]
fn shared_host() {
    let t = Tmp::new("shared");
    let mut a = spawn(&t, &[]);
    a.init();
    let s = a.ok("status", json!({}));
    let first = s["host"]["id"].as_str().unwrap().to_string();
    let mut b = spawn(&t, &[]);
    let mut c = spawn(&t, &[]);
    c.modern = true;
    assert_eq!(b.init()["result"]["protocolVersion"], "2025-11-25");
    for k in [&mut b, &mut c] {
        let s = k.ok("status", json!({}));
        assert_eq!(s["host"]["id"], first, "proxied: {s}");
        assert!(
            s["client"].as_str().unwrap().starts_with("endpoint "),
            "{s}"
        );
    }
    assert!(
        b.stderr().contains("proxy to the host at"),
        "{}",
        b.stderr()
    );
    a.c.kill().unwrap();
    a.c.wait().unwrap();
    let nb = host_id(&mut b, &first);
    let nc = host_id(&mut c, &first);
    assert_eq!(nb, nc, "one host for both");
    for k in [&b, &c] {
        assert!(k.stderr().contains("the host went away"), "{}", k.stderr());
    }
    // the new host's camera, through either client
    assert_eq!(b.ok("camera_connect", json!({}))["connection"], "on");
    assert_eq!(c.ok("camera_status", json!({}))["connection"], "on");
    assert!(b.close().success(), "{}", b.stderr());
    assert!(c.close().success(), "{}", c.stderr());
}

/// `X5DESK_TEST=mcp-sim-dir=<dir>`: two `x5desk mcp --sim` processes on that dir, each hosting on an endpoint of its
/// own (as with another XDG_RUNTIME_DIR), share one simulated camera and one kept state: while the first's session
/// lives the second's connect is refused as a claim another process holds (`usb.lock`), and goes through once the
/// first released the camera; the first's download is the second's local copy (one agent folder) and a job the next
/// host on the dir knows. (One fake card too: `sim_album`.)
#[test]
fn sim_dir() {
    let t = Tmp::new("simdir");
    let d = t.d.join("cam");
    let test = format!("mcp-sim-dir={}", d.display());
    let mut a = spawn(&t, &[("X5DESK_TEST", &test)]);
    a.init();
    assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
    let la = a.ok("album_list", json!({ "limit": 500 }));
    let keys = |l: &Value| -> Vec<Value> {
        (l["items"].as_array().unwrap().iter())
            .map(|i| i["key"].clone())
            .collect()
    };
    let k = keys(&la)[0].clone();
    let j = a.ok("album_download", json!({ "keys": [k] }));
    let r = a.ok("job_wait", json!({ "job": j["job"], "wait_s": 30 }));
    assert_eq!(r["state"], "done", "{r}");
    let files: Vec<PathBuf> = (r["files"].as_array().unwrap().iter())
        .map(|f| PathBuf::from(f["path"].as_str().unwrap()))
        .collect();
    assert!(
        files
            .iter()
            .all(|f| f.starts_with(d.join("agent")) && f.is_file()),
        "{files:?}"
    );
    let mut c = x5desk(&t, &["mcp", "--sim"]);
    let e2 = t.short.as_ref().unwrap_or(&t.d).join("b.sock");
    c.env("X5DESK_MCP_ENDPOINT", &e2).env("X5DESK_TEST", &test);
    let mut b = spawn_cmd(c);
    // its host waits for the kept files the first holds (15 s), then keeps them in memory
    let p = json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": { "name": "x5desk-test", "version": "1" },
    });
    let id = b.request("initialize", p);
    b.answer_in(id, 60);
    b.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    let (sa, sb) = (a.ok("status", json!({})), b.ok("status", json!({})));
    assert_ne!(sa["host"]["id"], sb["host"]["id"], "two hosts: {sa} {sb}");
    let r = b.call("camera_connect", json!({}));
    let e = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        r["result"]["isError"] == true && e.contains("exclusive access"),
        "in use: {r}"
    );
    assert_eq!(a.ok("camera_release", json!({}))["connection"], "off");
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let r = b.call("camera_connect", json!({}));
        if r["result"]["isError"] == false {
            break;
        }
        assert!(Instant::now() < end, "{r}");
        std::thread::sleep(Duration::from_millis(100));
    }
    // one agent folder: the first's download is the second's local copy of that item
    let lb = b.ok("album_list", json!({ "limit": 500 }));
    let it = (lb["items"].as_array().unwrap().iter())
        .find(|i| i["key"] == k)
        .unwrap_or_else(|| panic!("no {k}: {lb}"));
    let mut local: Vec<PathBuf> = (it["local"].as_array().into_iter().flatten())
        .map(|p| PathBuf::from(p.as_str().unwrap()))
        .collect();
    let mut want = files.clone();
    local.sort();
    want.sort();
    assert_eq!(local, want, "{it}");
    assert!(a.close().success(), "{}", a.stderr());
    // the next host on the dir knows the first's download
    let mut c = spawn(&t, &[("X5DESK_TEST", &test)]);
    c.init();
    let v = c.ok("job_status", json!({ "job": j["job"] }));
    assert_eq!(v["state"], "done", "{v}");
    assert!(c.close().success(), "{}", c.stderr());
    assert!(b.close().success(), "{}", b.stderr());
    let l = std::fs::read_to_string(d.join("camera.log")).unwrap();
    let pid = |k: &Kid, w: &str| format!("{} {w}", k.c.id());
    assert!(l.lines().any(|x| x == pid(&b, "in use")), "{l}");
    assert!(l.lines().any(|x| x == pid(&b, "connected")), "{l}");
}

/// One fake card for the `x5desk mcp --sim` processes on one `mcp-sim-dir=<dir>` (`mcp::sim::ALBUM`): a photo taken
/// and an item deleted through the first are what the second lists once it connects; the second's delete of that
/// photo and its own photo (the next number) are what a third lists.
#[test]
fn sim_album() {
    let t = Tmp::new("simalbum");
    let d = t.d.join("cam");
    let test = format!("mcp-sim-dir={}", d.display());
    let env = [
        ("X5DESK_TEST", test.as_str()),
        ("X5DESK_MCP_TIERS", "read,local,camera,delete"),
    ];
    let items = |k: &mut Kid| -> Vec<Value> {
        let l = k.ok("album_list", json!({ "limit": 500 }));
        l["items"].as_array().unwrap().clone()
    };
    let named = |v: &[Value], n: &str| -> Option<Value> {
        (v.iter())
            .find(|i| {
                i["files"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f.as_str() == Some(n))
            })
            .map(|i| i["key"].clone())
    };
    let photo = |k: &mut Kid| -> String {
        let p = k.ok("capture_photo", json!({ "self_timer": false }));
        let f = p["file"]
            .as_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap()
            .to_string();
        assert!(f.ends_with(".insp"), "{p}");
        f
    };
    let gone = "IMG_20260116_174103_00_620.jpg";
    let mut a = spawn(&t, &env);
    a.init();
    assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
    let p1 = photo(&mut a);
    let v = items(&mut a);
    let k = named(&v, gone).unwrap_or_else(|| panic!("no {gone}: {v:?}"));
    let r = a.ok("camera_delete", json!({ "keys": [k] }));
    println!("{r}");
    assert!(named(&items(&mut a), gone).is_none());
    assert!(a.close().success(), "{}", a.stderr());
    // the next process's camera: the first's card
    let mut b = spawn(&t, &env);
    b.init();
    assert_eq!(b.ok("camera_connect", json!({}))["connection"], "on");
    let v = items(&mut b);
    let k1 = named(&v, &p1).unwrap_or_else(|| panic!("the first's photo {p1}: {v:?}"));
    assert!(named(&v, gone).is_none(), "the first's delete: {v:?}");
    b.ok("camera_delete", json!({ "keys": [k1] }));
    let p2 = photo(&mut b);
    assert_ne!(p2, p1, "the next number");
    assert!(b.close().success(), "{}", b.stderr());
    let mut c = spawn(&t, &env);
    c.init();
    assert_eq!(c.ok("camera_connect", json!({}))["connection"], "on");
    let v = items(&mut c);
    assert!(
        named(&v, &p1).is_none() && named(&v, &p2).is_some(),
        "{v:?}"
    );
    assert!(c.close().success(), "{}", c.stderr());
    assert!(d.join(mcp::sim::ALBUM).is_file());
}

/// Signal `sig` ends a host cleanly: exit 0, the socket and the simulated camera's temp dir gone.
#[cfg(unix)]
fn ends_at(sig: i32, name: &str) {
    let t = Tmp::new(name);
    let mut k = spawn(&t, &[]);
    k.init();
    assert_eq!(k.ok("camera_connect", json!({}))["connection"], "on");
    // SAFETY: a signal to our own child, which has not been reaped (it is still running).
    assert_eq!(unsafe { libc::kill(k.c.id() as i32, sig) }, 0);
    assert!(k.wait().success(), "{}", k.stderr());
    assert!(k.stderr().contains("stopping"), "{}", k.stderr());
    assert!(!t.endpoint().exists());
    let left: Vec<_> = std::fs::read_dir(t.d.join("tmp")).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
}

/// SIGTERM ends a host cleanly.
#[cfg(unix)]
#[test]
fn sigterm() {
    ends_at(libc::SIGTERM, "term")
}

/// SIGHUP (the client's terminal closed) ends a host cleanly.
#[cfg(unix)]
#[test]
fn sighup() {
    ends_at(libc::SIGHUP, "hup")
}

/// Started with SIGHUP and SIGINT ignored (`nohup`, a shell's background job), a host keeps them so: it lives through
/// both, still answers, and ends cleanly at stdin's end.
#[cfg(unix)]
#[test]
fn nohup() {
    use std::os::unix::process::CommandExt;
    let t = Tmp::new("nohup");
    let mut c = x5desk(&t, &["mcp", "--sim"]);
    // SAFETY: signal(2) is async-signal-safe and touches nothing of the parent's; SIG_IGN stays across exec.
    unsafe {
        c.pre_exec(|| {
            for s in [libc::SIGHUP, libc::SIGINT] {
                if libc::signal(s, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut k = spawn_cmd(c);
    k.init();
    assert_eq!(k.ok("camera_connect", json!({}))["connection"], "on");
    for s in [libc::SIGHUP, libc::SIGINT] {
        // SAFETY: a signal to our own child, which has not been reaped (it is still running).
        assert_eq!(unsafe { libc::kill(k.c.id() as i32, s) }, 0);
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(k.c.try_wait().unwrap().is_none(), "{}", k.stderr());
    assert_eq!(k.ok("status", json!({}))["camera"]["connection"], "on");
    assert!(k.close().success(), "{}", k.stderr());
    assert!(!k.stderr().contains("stopping"), "{}", k.stderr());
    assert!(!t.endpoint().exists());
    let left: Vec<_> = std::fs::read_dir(t.d.join("tmp")).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A host started with `--tiers read` narrows its own client only: a proxy without `--tiers` gets the host's tiers
/// (here `X5DESK_MCP_TIERS`), and the narrowed client is not told to enable what is enabled.
#[test]
fn tiers_per_client() {
    let t = Tmp::new("narrow");
    let env = [("X5DESK_MCP_TIERS", "read,local")];
    let mut a = spawn_args(&t, &["mcp", "--sim", "--tiers", "read"], &env);
    a.init();
    let s = a.ok("status", json!({}));
    assert_eq!(
        (&s["client"], &s["tiers"]),
        (&json!("stdio"), &json!(["read"])),
        "{s}"
    );
    let first = s["host"]["id"].clone();
    let tools = |k: &mut Kid| -> Vec<String> {
        let id = k.request("tools/list", json!({}));
        let r = k.answer(id);
        let v = r["result"]["tools"].as_array().unwrap().iter();
        v.map(|t| t["name"].as_str().unwrap().to_string()).collect()
    };
    assert!(!tools(&mut a).contains(&"album_download".to_string()));
    let r = a.call("album_download", json!({ "keys": ["x"] }));
    let e = r["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        e.contains("--tiers leaves out") && !e.contains("enable"),
        "{e}"
    );
    let mut b = spawn(&t, &env);
    b.init();
    let s = b.ok("status", json!({}));
    assert_eq!(s["host"]["id"], first, "proxied: {s}");
    assert_eq!(s["tiers"], json!(["read", "local"]), "{s}");
    let n = tools(&mut b);
    assert!(
        n.contains(&"album_download".to_string()) && n.contains(&"job_cancel".to_string()),
        "{n:?}"
    );
    let r = b.call("album_download", json!({ "keys": ["x"] }));
    assert!(!r.to_string().contains("tier"), "a tier of the host's: {r}");
    assert!(b.close().success(), "{}", b.stderr());
    assert!(a.close().success(), "{}", a.stderr());
}

/// A client that writes its requests and closes stdin at once still gets every answer, from a host of its own
/// process and through a proxy, and the process exits 0.
#[test]
fn stdin_end_answers() {
    let t = Tmp::new("drain");
    let oneshot = |k: &mut Kid| -> Vec<Value> {
        let p = json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "x5desk-test", "version": "1" },
        });
        k.request("initialize", p);
        k.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        k.request("tools/list", json!({}));
        k.request("tools/call", json!({ "name": "status", "arguments": {} }));
        k.request(
            "tools/call",
            json!({ "name": "camera_connect", "arguments": {} }),
        );
        assert!(k.close().success(), "{}", k.stderr());
        std::thread::sleep(Duration::from_millis(200));
        let all = k.all.lock().unwrap().clone();
        let mut v: Vec<Value> = all
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        // answered as each is done
        v.retain(|x| x.get("id").is_some());
        v.sort_by_key(|x| x["id"].as_u64());
        assert_eq!(
            v.iter().map(|x| x["id"].clone()).collect::<Vec<_>>(),
            [json!(1), json!(2), json!(3), json!(4)],
            "stderr:\n{}",
            k.stderr()
        );
        assert_eq!(
            v[3]["result"]["structuredContent"]["connection"], "on",
            "{}",
            v[3]
        );
        v
    };
    let mut h = spawn(&t, &[]);
    h.init();
    let v = oneshot(&mut spawn(&t, &[]));
    let c = v[2]["result"]["structuredContent"]["client"]
        .as_str()
        .unwrap();
    assert!(c.starts_with("endpoint "), "proxied: {}", v[2]);
    assert!(h.close().success(), "{}", h.stderr());
    let v = oneshot(&mut spawn(&t, &[]));
    assert_eq!(
        v[2]["result"]["structuredContent"]["client"], "stdio",
        "{}",
        v[2]
    );
}

/// Usage errors exit 2, `enable` writes the tiers into the (test's) config dir, `--print-config` names this binary.
#[test]
fn command_line() {
    let t = Tmp::new("cli");
    let o = x5desk(&t, &["mcp", "--bogus"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(
        e.contains("unknown argument") && e.contains("usage: x5desk mcp"),
        "{e}"
    );
    assert!(o.stdout.is_empty());
    let o = x5desk(&t, &["mcp", "enable", "--tiers", "read,local"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("enabled: read,local"));
    let f = t.d.join("config").join("x5desk").join("mcp");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "tiers = read,local\n");
    let o = x5desk(&t, &["mcp", "disable"]).output().unwrap();
    assert!(o.status.success());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "tiers = \n");
    let o = x5desk(&t, &["mcp", "--print-config"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let s = String::from_utf8(o.stdout).unwrap();
    assert!(
        s.contains("claude mcp add --transport stdio x5desk -- "),
        "{s}"
    );
    let j: Value = serde_json::from_str(&s[s.find('{').unwrap()..]).unwrap();
    let exe = Path::new(env!("CARGO_BIN_EXE_x5desk"));
    let got = PathBuf::from(j["mcpServers"]["x5desk"]["command"].as_str().unwrap());
    assert_eq!(got.canonicalize().unwrap(), exe.canonicalize().unwrap());
    assert_eq!(j["mcpServers"]["x5desk"]["args"], json!(["mcp"]));
}

/// `file_info` says what a recording's sound is: 360° audio (audio mode 10, four channels, ambisonic), a stereo
/// recording's; a layout the decoder refuses has no channels and no kind; no mode in the trailer of one without sound.
#[test]
fn file_info_audio() {
    let t = Tmp::new("info");
    let src = t.d.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let mut k = spawn_args(
        &t,
        &["mcp", "--sim", "--allow-dir", src.to_str().unwrap()],
        &[],
    );
    k.init();
    let hz = [500.0, 700.0, 900.0, 1100.0];
    for (name, hz, mode, ch, kind) in [
        (
            "quad.insv",
            Some(&hz[..]),
            json!(10),
            json!(4),
            json!("ambisonic"),
        ),
        (
            "two.insv",
            Some(&hz[..2]),
            json!(9),
            json!(2),
            json!("stereo"),
        ),
        ("pce.insv", Some(&[]), json!(9), Value::Null, Value::Null),
        ("silent.insv", None, Value::Null, Value::Null, Value::Null),
    ] {
        let p = src.join(name);
        match hz {
            Some(hz) => export::synth::insv_aac(&p, 30, 64, &media::synth::aac(hz, 1)),
            None => export::synth::insv(&p, 30, 64),
        }
        .unwrap();
        let f = k.ok("file_info", json!({ "path": p }));
        assert_eq!(f["trailer"]["audio_mode"], mode, "{name}: {f}");
        let ts = f["mp4"]["tracks"].as_array().unwrap();
        assert_eq!(ts[0].get("channels"), None, "a video track: {f}");
        let a = ts.iter().find(|t| t["handler"] == "soun");
        assert_eq!(a.is_some(), hz.is_some(), "{name}: {f}");
        let Some(a) = a else { continue };
        assert_eq!((&a["channels"], &a["audio"]), (&ch, &kind), "{name}: {f}");
        assert_eq!(a["sample_rate"], 48000, "{name}: {f}");
    }
}

// The GPU tools on this machine's GPU: the binary's own engine (one per server process) on synth's recording and on
// `X5_SAMPLES`. The servers run `--sim` with `X5DESK_TEST=mcp-sim-dir`, so their agent folder, log and records stay in
// the test's temp dir after they end (`kept`).

/// The GPU tests one at a time: each server opens a device of its own, and some time what they do.
fn gpu() -> std::sync::MutexGuard<'static, ()> {
    static GPU: Mutex<()> = Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

/// The servers' `XDG_RUNTIME_DIR`: burn's cubecl cache in it (`x5desk-cubecl`) stays warm across the GPU tests and
/// runs; only `gpu_sigterm_compile` starts cold.
fn warm() -> PathBuf {
    let d = std::env::temp_dir().join("x5mcp-gpu-run");
    private(&d);
    d
}

/// Dir `d`, made owner-only (cubecl's base must be the user's alone).
fn private(d: &Path) {
    std::fs::create_dir_all(d).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

/// synth's recording, 300 frames of 256² a lens (no IMU), in `<t>/src`.
fn synth(t: &Tmp) -> PathBuf {
    let p = t.d.join("src").join("synth300.insv");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    export::synth::insv(&p, 300, 256).unwrap();
    p
}

/// `x5desk mcp --sim` with GPU tools, initialised: `allow` a read root, its dirs kept (`mcp-sim-dir`, then the tokens
/// in `more`), burn's cache under `run`.
fn gpu_kid(t: &Tmp, allow: &Path, more: &str, run: &Path) -> Kid {
    let test = format!("mcp-sim-dir{more}");
    let args = ["mcp", "--sim", "--allow-dir", allow.to_str().unwrap()];
    let env = [
        ("X5DESK_TEST", test.as_str()),
        ("XDG_RUNTIME_DIR", run.to_str().unwrap()),
    ];
    let mut k = spawn_args(t, &args, &env);
    k.init();
    k
}

/// `k`'s kept dir (`mcp-sim-dir`): the agent folder `agent`, `mcp.log`, `mcp-renders`.
fn kept(t: &Tmp, k: &Kid) -> PathBuf {
    t.d.join("tmp").join(format!("x5desk-mcp-{}", k.c.id()))
}

/// A tool result's JSON: its structured content, else (a done still) its first text block.
fn data(r: &Value) -> Value {
    match &r["result"]["structuredContent"] {
        Value::Null => {
            serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        }
        s => s.clone(),
    }
}

impl Kid {
    /// A GPU tool's call answered within `secs`, which must succeed: its JSON and the whole answer.
    fn render(&mut self, name: &str, args: Value, secs: u64) -> (Value, Value) {
        let id = self.request("tools/call", json!({ "name": name, "arguments": args }));
        let r = self.answer_in(id, secs).0;
        assert_eq!(r["result"]["isError"], false, "{name}: {r}");
        (data(&r), r)
    }

    /// `job_wait` on `job` up to `secs` with a progress token, called again while it runs (a call waits 50 s at
    /// most): its JSON, the job's progress notifications.
    fn wait_job(&mut self, job: &str, secs: u64) -> (Value, Vec<Value>) {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut all = vec![];
        loop {
            let w = end
                .saturating_duration_since(Instant::now())
                .as_secs()
                .clamp(1, 50);
            let a = json!({ "job": job, "wait_s": w });
            let p =
                json!({ "name": "job_wait", "arguments": a, "_meta": { "progressToken": job } });
            let id = self.request("tools/call", p);
            let (r, n) = self.answer_in(id, w + 20);
            assert_eq!(r["result"]["isError"], false, "{r}");
            all.extend(n.into_iter().filter(|v| {
                v["method"] == "notifications/progress" && v["params"]["progressToken"] == job
            }));
            let v = data(&r);
            if v["finished"] == true || Instant::now() >= end {
                return (v, all);
            }
        }
    }

    /// Job `job`'s state once `f` holds (looked at every 50 ms, up to `secs`); it must not finish before.
    fn until(&mut self, job: &str, secs: u64, f: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            let v = self.ok("job_status", json!({ "job": job }));
            if f(&v) {
                return v;
            }
            assert!(v["finished"] != true, "finished first: {v}");
            assert!(Instant::now() < end, "{v}; stderr:\n{}", self.stderr());
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// At least `n` frames done.
fn frames_at(n: u64) -> impl Fn(&Value) -> bool {
    move |v| v["frames_done"].as_u64().is_some_and(|d| d >= n)
}

/// A JPEG's width and height, from its frame header.
fn jpeg_size(b: &[u8]) -> [u32; 2] {
    let mut i = 2;
    while i + 9 < b.len() {
        assert_eq!(b[i], 0xff, "a marker at {i}");
        let (m, n) = (b[i + 1], u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize);
        if (0xc0..=0xcf).contains(&m) && ![0xc4, 0xc8, 0xcc].contains(&m) {
            let x = |j: usize| u16::from_be_bytes([b[i + j], b[i + j + 1]]) as u32;
            return [x(7), x(5)];
        }
        i += 2 + n;
    }
    panic!("no frame header")
}

/// Standard base64, decoded.
fn unb64(s: &str) -> Vec<u8> {
    let v = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => panic!("not base64: {c}"),
    } as u32;
    let mut o = vec![];
    for c in s.trim_end_matches('=').as_bytes().chunks(4) {
        let n = c.iter().fold(0, |a, &x| a << 6 | v(x)) << (6 * (4 - c.len()));
        o.extend_from_slice(&n.to_be_bytes()[1..c.len()]);
    }
    o
}

/// The video samples of MP4 `p`.
fn samples(p: &Path) -> usize {
    let m = media::mp4::Mp4::open(p).unwrap();
    (m.tracks.iter())
        .filter(|t| &t.handler == b"vide")
        .map(|t| t.samples.len())
        .sum()
}

/// Job `job`'s line in `<d>/mcp-renders`.
fn record(d: &Path, job: &str) -> Value {
    let s = std::fs::read_to_string(d.join("mcp-renders")).unwrap();
    (s.lines().filter(|l| !l.starts_with('#')))
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|v| v["job"] == job)
        .unwrap_or_else(|| panic!("{job} not in\n{s}"))
}

/// The names in dir `d` (none when it is missing), sorted.
fn names(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = (std::fs::read_dir(d).into_iter().flatten())
        .map(|e| e.unwrap().file_name().to_string_lossy().into())
        .collect();
    v.sort();
    v
}

/// The job of DTO `v` left nothing: neither its file nor its `.part`.
fn nothing(v: &Value) {
    let p = PathBuf::from(v["path"].as_str().unwrap());
    for f in [&p, &media::part::of(&p)] {
        assert!(f.symlink_metadata().is_err(), "{} is there", f.display());
    }
}

/// Neither an `.mp4` nor a `.part` in `d`'s agent folder.
fn no_video(d: &Path) {
    let v = names(&d.join("agent"));
    let left: Vec<_> = (v.iter())
        .filter(|n| n.ends_with(".mp4") || n.ends_with(".part"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A long export of `src`: 360 at 5760 × 2880 in H.265 (`pano57`) without RAFT, the whole clip; Main 10 where the GPU
/// encodes it ([`main10`]), else Main.
fn long(src: &Path) -> Value {
    let mut a = json!({ "path": src.to_str().unwrap(), "preset": "pano57", "raft": false, "stabilisation": "off" });
    if !main10() {
        a["ten_bit"] = json!(false);
    }
    a
}

/// Whether this machine's GPU encodes H.265 Main 10, as the self-test child (`x5desk mcp gpu-check`) reports it; asked
/// once a run. Where it doesn't, the tests' long exports are 8-bit, at the same size and length. Called under [`gpu`].
fn main10() -> bool {
    static MAIN10: OnceLock<bool> = OnceLock::new();
    *MAIN10.get_or_init(|| {
        let t = Tmp::new("main10");
        let mut k = spawn_args(&t, &["mcp", "gpu-check"], &[]);
        let s = k.wait();
        assert!(s.success(), "{s}; stderr:\n{}", k.stderr());
        // its stdout ended with it
        let last = k.out.iter().last().unwrap();
        let v: Value = serde_json::from_str(&last).unwrap();
        let yes = (v["info"]["encode"].as_array().unwrap().iter())
            .any(|c| c["codec"] == "h265" && c["ten_bit"] == true);
        if !yes {
            println!("this GPU encodes no H.265 Main 10: the long exports are 8-bit");
        }
        yes
    })
}

/// A string as it is, anything else as JSON (for what the tests print).
fn bare(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), String::from)
}

/// The job handle in DTO `v`.
fn job(v: &Value) -> String {
    v["job"].as_str().unwrap().to_string()
}

/// The adapters a `gpu-check` child's stdout lines `all` named before its last line (`"v":1,"trying"`), which it
/// must be: every line but the last one of those.
fn tried(all: &[String]) -> Vec<String> {
    let v: Vec<Value> = (all[..all.len() - 1].iter())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    (v.iter())
        .map(|v| match (&v["v"], v["trying"]["name"].as_str()) {
            (Value::Number(n), Some(a)) if n.as_u64() == Some(1) => a.to_string(),
            _ => panic!("not a trying line: {v}"),
        })
        .collect()
}

/// `x5desk mcp gpu-check`, the self-test child, on this machine's GPU (its stdin held open: it ends at its EOF): a
/// `"v":1,"trying"` line naming each adapter before it touches it, the last one the device's, then one
/// `"v":1,"ok":true` line with the device's caps, nothing else on stdout, exit 0.
#[test]
fn gpu_selftest() {
    let _g = gpu();
    let t = Tmp::new("selftest");
    let mut k = spawn_args(&t, &["mcp", "gpu-check"], &[]);
    let s = k.wait();
    assert!(s.success(), "{s}; stderr:\n{}", k.stderr());
    std::thread::sleep(Duration::from_millis(200));
    let all = k.all.lock().unwrap().clone();
    assert!(all.len() >= 2, "{all:?}");
    let v: Value = serde_json::from_str(all.last().unwrap()).unwrap();
    assert_eq!((&v["v"], &v["ok"]), (&json!(1), &json!(true)), "{v}");
    let i = &v["info"];
    assert!(!i["adapter"].as_str().unwrap().is_empty(), "{v}");
    assert_eq!(
        tried(&all).last().map(String::as_str),
        i["adapter"].as_str()
    );
    let has = |k: &str, c: &str| (i[k].as_array().unwrap().iter()).any(|x| x["codec"] == c);
    assert!(has("decode", "h265") && has("encode", "h264"), "{v}");
}

/// `--gpu`: `x5desk --gpu list` lists this machine's adapters, one the default, and exits; `x5desk mcp gpu-check
/// --gpu=<X5_GPU>` (unset: the default's index) passes on the adapter the list has at that index or with that in its
/// name, the only one it named, and one in no adapter's name fails at step 1 with the list, none named.
#[test]
fn gpu_flag() {
    let _g = gpu();
    let t = Tmp::new("gpuflag");
    let o = x5desk(&t, &["--gpu", "list"]).output().unwrap();
    let list = String::from_utf8_lossy(&o.stdout).into_owned();
    println!("{list}");
    assert!(o.status.success() && list.starts_with("GPUs"), "{o:?}");
    let names: Vec<String> = (list.lines().skip(1))
        .filter_map(|l| l.trim_start().split_once(": "))
        .map(|(_, r)| r[..r.find(", driver ").or(r.find("; decodes")).unwrap()].into())
        .collect();
    let def = (list.lines().skip(1)).position(|l| l.ends_with(" (the default)"));
    let w = std::env::var("X5_GPU").unwrap_or_else(|_| def.unwrap().to_string());
    let check = |w: &str| {
        let mut k = spawn_args(&t, &["mcp", "gpu-check", &format!("--gpu={w}")], &[]);
        let s = k.wait();
        std::thread::sleep(Duration::from_millis(200));
        let all = k.all.lock().unwrap().clone();
        assert!(!all.is_empty(), "stderr:\n{}", k.stderr());
        (
            s,
            serde_json::from_str::<Value>(all.last().unwrap()).unwrap(),
            tried(&all),
            k.stderr(),
        )
    };
    let (s, v, on, err) = check(&w);
    assert!(s.success() && v["ok"] == true, "{s}: {v}; stderr:\n{err}");
    let i = &v["info"];
    println!("--gpu={w}: {}; decode checks {}", i["adapter"], i["checks"]);
    assert_eq!(i["adapter"], names[video::pick(&names, &w).unwrap()]);
    assert_eq!(json!(on), json!([i["adapter"]]));
    let (s, v, on, _) = check("no-such-gpu");
    let why = v["why"].as_str().unwrap();
    assert!(
        !s.success() && v["step"] == 1 && on.is_empty(),
        "{s}: {v}; {on:?}"
    );
    assert!(why.contains("no GPU") && why.contains(&names[0]), "{why}");
}

/// `gpu-check --skip`: an adapter is skipped by name, vendor, device and driver, so the default one with another name
/// (Metal reports vendor 0, device 0 and no driver for every adapter: another Mac GPU) is still tried and passes, and
/// the default itself is passed over untouched (one GPU: none left, step 1, none named).
#[test]
fn gpu_skip() {
    let _g = gpu();
    let t = Tmp::new("gpuskip");
    let check = |skip: &Value| {
        let mut k = spawn_args(&t, &["mcp", "gpu-check", &format!("--skip={skip}")], &[]);
        let s = k.wait();
        std::thread::sleep(Duration::from_millis(200));
        let all = k.all.lock().unwrap().clone();
        assert!(!all.is_empty(), "stderr:\n{}", k.stderr());
        let v: Value = serde_json::from_str(all.last().unwrap()).unwrap();
        (s, v, tried(&all), all)
    };
    let mut k = spawn_args(&t, &["mcp", "gpu-check"], &[]);
    assert!(k.wait().success(), "stderr:\n{}", k.stderr());
    std::thread::sleep(Duration::from_millis(200));
    let all = k.all.lock().unwrap().clone();
    let first: Value = serde_json::from_str(&all[0]).unwrap();
    let mut a = first["trying"].clone();
    let name = a["name"].as_str().unwrap().to_string();
    a["name"] = format!("not {name}").into();
    let (s, v, on, _) = check(&a);
    assert!(s.success() && v["ok"] == true, "{s}: {v}");
    assert_eq!(on.first(), Some(&name), "{on:?}");
    let (s, v, on, all) = check(&first["trying"]);
    assert!(!on.contains(&name), "{all:?}");
    if on.is_empty() {
        assert!(!s.success() && v["step"] == 1, "{s}: {v}");
    }
}

/// A tool call's error text, which it must be.
fn refused(k: &mut Kid, name: &str, args: Value) -> String {
    let r = k.call(name, args);
    assert_eq!(r["result"]["isError"], true, "{r}");
    r["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string()
}

/// burn kept off the device (`mcp-noattach`, as a failed attach): the GPU starts without RAFT and a still (its
/// default seam the template then) renders; the catalog says why, and `raft: true` is refused with the reason; blur
/// is refused with it too, before the GPU starts (the backend's check) and once it is up.
#[test]
fn gpu_attach_fail() {
    let _g = gpu();
    let t = Tmp::new("noattach");
    let src = synth(&t);
    let mut k = gpu_kid(&t, src.parent().unwrap(), ",mcp-noattach", &warm());
    let mut a =
        json!({ "path": src.to_str().unwrap(), "output": "360", "width": 1024, "time_s": 1 });
    let why = "attach turned off (X5DESK_TEST=mcp-noattach)";
    let no = mcp::render::no_blur(why);
    let mut b = a.clone();
    b["blur"] = json!(["faces"]);
    assert_eq!(refused(&mut k, "render_still", b.clone()), no);
    assert_eq!(k.ok("catalog", json!({}))["gpu"]["state"], "off");
    let (v, _) = k.render("render_still", a.clone(), 60);
    assert_eq!(
        (&v["state"], &v["settings"]["raft"]),
        (&json!("done"), &json!(false)),
        "{v}"
    );
    let c = k.ok("catalog", json!({}));
    assert_eq!(c["gpu"]["state"], "ready", "{}", c["gpu"]);
    let off = json!({ "available": false, "why": why });
    assert_eq!((&c["gpu"]["raft"], &c["gpu"]["blur"]), (&off, &off));
    assert_eq!(
        (&c["blur"]["available"], &c["blur"]["why"]),
        (&json!(false), &json!(why)),
        "{}",
        c["blur"]
    );
    assert_eq!(
        (
            &c["raft"]["available"],
            &c["raft"]["default"],
            &c["raft"]["why"]
        ),
        (&json!(false), &json!(false), &json!(why)),
        "{}",
        c["raft"]
    );
    a["raft"] = true.into();
    let e = refused(&mut k, "render_still", a);
    assert!(e.contains(why) && e.contains("raft: false"), "{e}");
    // blur with the GPU up: still refused, `raft: false` no way out
    b["raft"] = false.into();
    assert_eq!(refused(&mut k, "render_still", b), no);
    let x = json!({ "path": src.to_str().unwrap(), "raft": false, "blur": true });
    assert_eq!(refused(&mut k, "export", x), no);
    no_video(&kept(&t, &k));
    assert!(k.close().success(), "{}", k.stderr());
}

/// synth's recording through the engine: a template 360 still at 3840 (the file 3840 × 1920 with GPano, a 1568 × 784
/// preview in the answer's second block); a flat H.264 export at QP 24, then a longer one (pano57 without RAFT), each
/// followed by job_wait to done with rising progress out of the frames + 1: 300 samples.
#[test]
fn gpu_synthetic() {
    let _g = gpu();
    let t = Tmp::new("synth");
    let src = synth(&t);
    let mut k = gpu_kid(&t, src.parent().unwrap(), "", &warm());
    let p = src.to_str().unwrap();
    let a = json!({ "path": p, "output": 360, "width": 3840, "raft": false, "time_s": 2 });
    let (v, r) = k.render("render_still", a, 60);
    assert_eq!(
        (&v["state"], &v["width"], &v["height"]),
        (&json!("done"), &json!(3840), &json!(1920)),
        "{v}"
    );
    let c = r["result"]["content"].as_array().unwrap();
    assert_eq!(
        (c.len(), &c[1]["type"], &c[1]["mimeType"]),
        (2, &json!("image"), &json!("image/jpeg"))
    );
    assert!(r["result"]["structuredContent"].is_null(), "{r}");
    let pv = unb64(c[1]["data"].as_str().unwrap());
    assert_eq!((jpeg_size(&pv), pv.len() < 1_000_000), ([1568, 784], true));
    let f = std::fs::read(v["path"].as_str().unwrap()).unwrap();
    assert_eq!(jpeg_size(&f), [3840, 1920]);
    assert!(f.windows(5).any(|w| w == b"GPano"), "no GPano");
    let a = json!({
        "path": p, "output": "flat", "width": 1280, "height": 720, "codec": "h264", "qp": 24, "raft": false,
        "stabilisation": "off",
    });
    // the flat export, then a long one (pano57 without RAFT) that job_wait follows for some seconds
    for (a, qp) in [(a, json!(24)), (long(&src), Value::Null)] {
        let (v, _) = k.render("export", a, 60);
        assert_eq!(v["frames_total"], 300, "{v}");
        let t0 = Instant::now();
        let (v, n) = k.wait_job(&job(&v), 120);
        let s = &v["settings"];
        println!(
            "synth {} {} × {} {}: {:.1} s, {} frames/s, {} notifications",
            bare(&s["output"]),
            s["width"],
            s["height"],
            bare(&s["codec"]),
            t0.elapsed().as_secs_f64(),
            v["fps"],
            n.len()
        );
        assert_eq!(
            (&v["state"], &v["frames_done"], &s["qp"]),
            (&json!("done"), &json!(300), &qp),
            "{v}"
        );
        assert_eq!(samples(Path::new(v["path"].as_str().unwrap())), 300);
        let x: Vec<f64> = (n.iter())
            .map(|n| n["params"]["progress"].as_f64().unwrap())
            .collect();
        assert!(n.iter().all(|n| n["params"]["total"] == 301.0), "{n:?}");
        assert!(x.windows(2).all(|w| w[0] < w[1]), "{x:?}");
        if qp.is_null() {
            assert_eq!(s["ten_bit"], json!(main10()), "{v}");
            assert!(x.len() >= 2, "{n:?}");
        }
    }
    assert!(k.close().success(), "{}", k.stderr());
}

/// A running export cancelled at ≥ 10 frames: `cancelled` within 3 s, neither its file nor its `.part`, the agent
/// folder as before, the record ended so.
#[test]
fn gpu_cancel_leaves_nothing() {
    let _g = gpu();
    let t = Tmp::new("gcancel");
    let src = synth(&t);
    let mut k = gpu_kid(&t, src.parent().unwrap(), "", &warm());
    let d = kept(&t, &k);
    let before = names(&d.join("agent"));
    let (v, _) = k.render("export", long(&src), 60);
    let h = job(&v);
    k.until(&h, 60, frames_at(10));
    let t0 = Instant::now();
    let v = k.ok("job_cancel", json!({ "job": h }));
    assert_eq!(v["state"], "cancelled", "{v}");
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    nothing(&v);
    assert_eq!(names(&d.join("agent")), before);
    assert!(k.close().success(), "{}", k.stderr());
    assert_eq!(record(&d, &h)["end"]["state"], "cancelled");
}

/// A still started at ≥ 10 frames of a RAFT export ends first: stills have a lane of their own.
#[test]
fn gpu_lanes() {
    let _g = gpu();
    let t = Tmp::new("lanes");
    let src = synth(&t);
    let mut k = gpu_kid(&t, src.parent().unwrap(), "", &warm());
    let p = src.to_str().unwrap();
    let (v, _) = k.render("export", json!({ "path": p, "preset": "pano4k" }), 60);
    assert_eq!(v["settings"]["raft"], true, "{v}");
    let h = job(&v);
    k.until(&h, 120, frames_at(10));
    let a = json!({ "path": p, "output": "flat", "width": 640, "height": 360, "raft": false });
    let (s, _) = k.render("render_still", a, 60);
    assert_eq!(s["state"], "done", "{s}");
    let v = k.ok("job_status", json!({ "job": h }));
    assert_eq!(v["finished"], false, "the export ended first: {v}");
    assert_eq!(
        k.ok("job_cancel", json!({ "job": h }))["state"],
        "cancelled"
    );
    assert!(k.close().success(), "{}", k.stderr());
}

/// stdin's end at ≥ 10 frames of an export: exit 0 within 15 s, neither the file nor its `.part`, and the job's
/// record (what the next host on that dir reads) ended cancelled with its host.
#[test]
fn gpu_end_mid_export() {
    let _g = gpu();
    let t = Tmp::new("gend");
    let src = synth(&t);
    let mut k = gpu_kid(&t, src.parent().unwrap(), "", &warm());
    let (v, _) = k.render("export", long(&src), 60);
    let h = job(&v);
    k.until(&h, 60, frames_at(10));
    let t0 = Instant::now();
    assert!(k.close().success(), "{}", k.stderr());
    assert!(t0.elapsed() < Duration::from_secs(15), "{:?}", t0.elapsed());
    nothing(&v);
    let r = record(&kept(&t, &k), &h);
    assert_eq!(r["end"]["state"], "cancelled", "{r}");
    assert!(
        r["end"]["err"]
            .as_str()
            .unwrap()
            .starts_with("its host ended"),
        "{r}"
    );
}

/// SIGTERM to `k` while its export `h` runs: exit 0 within 15 s, every stdout line JSON-RPC, neither an `.mp4` nor a
/// `.part` left, the job's record ended cancelled, the self-test child's pass in the log. Returns how long it took to
/// exit.
#[cfg(unix)]
fn term_export(t: &Tmp, k: &mut Kid, h: &str) -> Duration {
    // SAFETY: a signal to our own child, which has not been reaped (it is still running).
    assert_eq!(unsafe { libc::kill(k.c.id() as i32, libc::SIGTERM) }, 0);
    let t0 = Instant::now();
    assert!(k.wait().success(), "{}", k.stderr());
    let took = t0.elapsed();
    assert!(took < Duration::from_secs(15), "{took:?}");
    std::thread::sleep(Duration::from_millis(200));
    for l in k.all.lock().unwrap().iter() {
        let v: Value =
            serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON on stdout: {l:?}: {e}"));
        assert_eq!(v["jsonrpc"], "2.0", "{l}");
    }
    let d = kept(t, k);
    no_video(&d);
    assert_eq!(record(&d, h)["end"]["state"], "cancelled");
    let log = std::fs::read_to_string(d.join("mcp.log")).unwrap();
    assert!(log.contains("gpu-check: passed in"), "{log}");
    took
}

/// SIGTERM at ≥ 10 frames of an export.
#[cfg(unix)]
#[test]
fn gpu_sigterm() {
    let _g = gpu();
    let t = Tmp::new("gterm");
    let src = synth(&t);
    let mut k = gpu_kid(&t, src.parent().unwrap(), "", &warm());
    let (v, _) = k.render("export", long(&src), 60);
    let h = job(&v);
    k.until(&h, 60, frames_at(10));
    term_export(&t, &mut k, &h);
}

/// SIGTERM in the first RAFT compile (burn's cache cold), work the lane can't cancel (design §7.2): sent once cubecl's
/// database is there (its first kernel built; the compile then runs ≈ 12 s more here). The end waits `RENDERS` for
/// the run, settles it away (its log line: still compiling) and `_exit`s, the lane still in the driver; otherwise as
/// at a frame.
#[cfg(unix)]
#[test]
fn gpu_sigterm_compile() {
    let _g = gpu();
    let t = Tmp::new("gtermc");
    let src = synth(&t);
    let run = t.d.join("run");
    private(&run);
    let mut k = gpu_kid(&t, src.parent().unwrap(), "", &run);
    let a = json!({ "path": src.to_str().unwrap(), "preset": "pano4k" });
    let (v, _) = k.render("export", a, 60);
    let h = job(&v);
    // slots per GPU model: x5desk-cubecl/<vendor>-<device>/<n>
    let cc = run.join("x5desk-cubecl");
    let db = || {
        (names(&cc).iter()).any(|g| {
            (names(&cc.join(g)).iter()).any(|n| cc.join(g).join(n).join("default.db").exists())
        })
    };
    let v = k.until(&h, 60, |v| v["phase"] == "compiling" && db());
    assert_eq!(v["frames_done"], 0, "{v}");
    let took = term_export(&t, &mut k, &h);
    let log = std::fs::read_to_string(kept(&t, &k).join("mcp.log")).unwrap();
    let still = format!("export {h} still in compiling at the host's end");
    assert!(
        took >= mcp::host::RENDERS && log.contains(&still),
        "ended in {took:?}: not in the compile (over, or not begun)\n{log}"
    );
    assert!(
        k.stderr()
            .contains("ending with a GPU thread in the driver"),
        "{}",
        k.stderr()
    );
}

/// A proxied client's export on the hosting client's host: the hosting client's stdin ends at ≥ 10 frames, and the
/// export ends with its host, cancelled (no `.part`; the record in the host's dir). The proxied client then hosts
/// itself, with dirs of its own (`mcp-sim-dir`): its handle names a job of a host that has ended.
#[test]
fn gpu_proxied_end() {
    let _g = gpu();
    let t = Tmp::new("gproxy");
    let src = synth(&t);
    let run = warm();
    let mut a = gpu_kid(&t, src.parent().unwrap(), "", &run);
    let mut b = gpu_kid(&t, src.parent().unwrap(), "", &run);
    let s = b.ok("status", json!({}));
    assert!(
        s["client"].as_str().unwrap().starts_with("endpoint "),
        "proxied: {s}"
    );
    let (v, _) = b.render("export", long(&src), 60);
    let h = job(&v);
    b.until(&h, 60, frames_at(10));
    let t0 = Instant::now();
    assert!(a.close().success(), "{}", a.stderr());
    assert!(t0.elapsed() < Duration::from_secs(15), "{:?}", t0.elapsed());
    nothing(&v);
    let d = kept(&t, &a);
    no_video(&d);
    let r = record(&d, &h);
    assert_eq!(r["end"]["state"], "cancelled", "{r}");
    assert!(
        r["end"]["err"]
            .as_str()
            .unwrap()
            .starts_with("its host ended"),
        "{r}"
    );
    let end = Instant::now() + Duration::from_secs(20);
    let r = loop {
        let r = b.call("job_status", json!({ "job": h }));
        match r.get("error") {
            Some(e) if Instant::now() < end => assert_eq!(e["code"], -32603, "{r}"),
            _ => break r,
        }
    };
    let e = r["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(e.contains("its host has ended"), "{e}");
    assert!(b.close().success(), "{}", b.stderr());
}

/// synth's recording blurred, faces and plates (it has none): a 360 still at 3840 searches its one frame and finds
/// nothing, its preview in the answer's second block; a flat 1280 × 720 H.264 export of 0-2 s (RAFT by default, after
/// the pass) is seen detecting, then job_wait follows it to done with rising progress out of 81 (the 20 frames to
/// search, the 60 frames, 1): 60 samples, 20 frames searched of 60, nothing found or blurred; the record keeps its
/// search and what it found. Both names say blur.
#[test]
fn gpu_blur_synth() {
    let _g = gpu();
    let t = Tmp::new("bsynth");
    let src = synth(&t);
    let mut k = gpu_kid(&t, src.parent().unwrap(), "", &warm());
    let p = src.to_str().unwrap();
    let a = json!({
        "path": p, "output": 360, "width": 3840, "raft": false, "time_s": 2, "blur": ["faces", "plates"],
    });
    let t0 = Instant::now();
    let (mut v, mut r) = k.render("render_still", a, 120);
    // The API may return an unfinished job after 50 s on a cold GPU.
    // job_wait returns the same preview when the still is ready.
    while v["finished"] == false {
        let remaining = 120u64.saturating_sub(t0.elapsed().as_secs());
        assert!(remaining > 0, "blurred still did not finish: {v}");
        let wait = remaining.min(50);
        (v, r) = k.render(
            "job_wait",
            json!({ "job": job(&v), "wait_s": wait }),
            wait + 20,
        );
    }
    println!(
        "blurred still: {:.1} s, its pass {} s",
        t0.elapsed().as_secs_f64(),
        v["blur"]["found"]["pass_s"]
    );
    let none = json!({ "detections": 0, "tracks": 0 });
    let b = &v["blur"];
    assert_eq!(
        (
            &v["state"],
            &v["settings"]["blur"],
            &b["frames_searched"],
            &b["frames_to_search"]
        ),
        (
            &json!("done"),
            &json!(["faces", "plates"]),
            &json!(1),
            &json!(1)
        ),
        "{v}"
    );
    // at 29.97 fps 2 s falls in frame 59, the still's span reaching into 60
    assert_eq!(
        (
            &b["found"]["faces"],
            &b["found"]["plates"],
            &b["found"]["blurred_frames"],
            &b["found"]["frames"]
        ),
        (&none, &none, &json!(0), &json!(2)),
        "{v}"
    );
    assert_eq!(
        Path::new(v["path"].as_str().unwrap()).file_name(),
        Some("synth300_blur_2.00s_360_3840.jpg".as_ref()),
        "{v}"
    );
    let c = r["result"]["content"].as_array().unwrap();
    assert_eq!((c.len(), &c[1]["type"]), (2, &json!("image")));
    let pv = unb64(c[1]["data"].as_str().unwrap());
    assert_eq!(jpeg_size(&pv), [1568, 784]);
    let a = json!({
        "path": p, "output": "flat", "width": 1280, "height": 720, "codec": "h264", "end_s": 2, "blur": true,
    });
    let (v, _) = k.render("export", a, 60);
    let h = job(&v);
    assert_eq!(
        (
            &v["frames_total"],
            &v["blur"]["frames_to_search"],
            &v["settings"]["raft"]
        ),
        (&json!(60), &json!(20), &json!(true)),
        "{v}"
    );
    assert_eq!(
        Path::new(v["path"].as_str().unwrap()).file_name(),
        Some("synth300_blur_flat_1280x720.mp4".as_ref()),
        "{v}"
    );
    let s = k.until(&h, 120, |v| v["phase"] == "detecting");
    assert_eq!(
        (&s["frames_done"], &s["fps"], &s["eta_s"]),
        (&json!(0), &Value::Null, &Value::Null),
        "{s}"
    );
    let t0 = Instant::now();
    let (v, n) = k.wait_job(&h, 300);
    let x: Vec<f64> = (n.iter())
        .map(|n| n["params"]["progress"].as_f64().unwrap())
        .collect();
    let said: Vec<&str> = (n.iter())
        .filter_map(|n| n["params"]["message"].as_str())
        .collect();
    println!(
        "blurred export: {:.1} s after detecting, its pass {} s, {} frames/s; {said:?}",
        t0.elapsed().as_secs_f64(),
        v["blur"]["found"]["pass_s"],
        v["fps"]
    );
    let b = &v["blur"];
    assert_eq!(
        (
            &v["state"],
            &v["frames_done"],
            &b["frames_searched"],
            &b["found"]["faces"],
            &b["found"]["plates"],
            &b["found"]["blurred_frames"],
            &b["found"]["frames"]
        ),
        (
            &json!("done"),
            &json!(60),
            &json!(20),
            &none,
            &none,
            &json!(0),
            &json!(60)
        ),
        "{v}"
    );
    assert_eq!(samples(Path::new(v["path"].as_str().unwrap())), 60);
    assert!(n.iter().all(|n| n["params"]["total"] == 81.0), "{n:?}");
    assert!(
        x.len() >= 2 && x.windows(2).all(|w| w[0] < w[1]) && x.iter().all(|x| *x < 81.0),
        "{x:?}"
    );
    assert!(k.close().success(), "{}", k.stderr());
    let r = record(&kept(&t, &k), &h);
    assert_eq!(
        (
            &r["search"],
            &r["end"]["found"]["searched"],
            &r["end"]["found"]["frames"],
            &r["end"]["found"]["faces"]
        ),
        (&json!(20), &json!(20), &json!(60), &json!(0)),
        "{r}"
    );
}

/// A whole-clip blurred export (100 frames to search) cancelled at ≥ 10 searched, in its pass: `cancelled` within
/// 3 s, no frame made, the frames it searched, neither its file nor its `.part`, the agent folder as before, the record
/// ended so.
#[test]
fn gpu_blur_cancel() {
    let _g = gpu();
    let t = Tmp::new("bcancel");
    let src = synth(&t);
    let mut k = gpu_kid(&t, src.parent().unwrap(), "", &warm());
    let d = kept(&t, &k);
    let before = names(&d.join("agent"));
    let mut a = long(&src);
    a["blur"] = json!(["faces"]);
    let (v, _) = k.render("export", a, 60);
    let h = job(&v);
    assert_eq!(v["blur"]["frames_to_search"], 100, "{v}");
    let r = k.until(&h, 120, |v| {
        v["blur"]["frames_searched"].as_u64() >= Some(10)
    });
    assert_eq!(r["phase"], "detecting", "{r}");
    let t0 = Instant::now();
    let v = k.ok("job_cancel", json!({ "job": h }));
    println!(
        "cancelled at {} searched in {:.2} s",
        r["blur"]["frames_searched"],
        t0.elapsed().as_secs_f64()
    );
    assert_eq!(
        (&v["state"], &v["frames_done"]),
        (&json!("cancelled"), &json!(0)),
        "{v}"
    );
    let n = v["blur"]["frames_searched"].as_u64().unwrap();
    assert!((10..100).contains(&n), "{v}");
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    nothing(&v);
    assert_eq!(names(&d.join("agent")), before);
    assert!(k.close().success(), "{}", k.stderr());
    let r = record(&d, &h);
    assert_eq!(
        (
            &r["end"]["state"],
            &r["end"]["found"],
            &r["end"]["searched"],
            &r["search"]
        ),
        (&json!("cancelled"), &Value::Null, &json!(n), &json!(100)),
        "{r}"
    );
}

/// The models held per searched frame, not for the whole pass: a blurred still started at ≥ 5 frames searched of a
/// whole-clip blurred export (faces and plates: its pass stitches 7680 wide and runs YOLOX on 100 frames) ends while
/// the export is still detecting, both without RAFT (no first compile on the still's lane to take the margin).
#[test]
fn gpu_blur_lanes() {
    let _g = gpu();
    let t = Tmp::new("blanes");
    let src = synth(&t);
    let mut k = gpu_kid(&t, src.parent().unwrap(), "", &warm());
    let p = src.to_str().unwrap();
    let mut a = long(&src);
    a["blur"] = true.into();
    let (v, _) = k.render("export", a, 60);
    let h = job(&v);
    let t0 = Instant::now();
    let r = k.until(&h, 120, |v| {
        v["blur"]["frames_searched"].as_u64() >= Some(5)
    });
    let at = t0.elapsed().as_secs_f64();
    let a = json!({ "path": p, "output": "flat", "width": 640, "height": 360, "raft": false, "blur": true });
    let (s, _) = k.render("render_still", a, 60);
    let done = t0.elapsed().as_secs_f64();
    let x = k.ok("job_status", json!({ "job": h }));
    println!(
        "the export at {} searched at {at:.2} s; the still done at {done:.2} s (its pass {} s), the export then {} at \
         {} of {} searched",
        r["blur"]["frames_searched"],
        s["blur"]["found"]["pass_s"],
        x["phase"],
        x["blur"]["frames_searched"],
        x["blur"]["frames_to_search"]
    );
    assert_eq!(
        (
            &s["state"],
            &s["blur"]["frames_searched"],
            &s["settings"]["raft"]
        ),
        (&json!("done"), &json!(1), &json!(false)),
        "{s}"
    );
    let searched = x["blur"]["frames_searched"].as_u64().unwrap();
    assert!(
        x["phase"] == "detecting" && searched < 100 && x["settings"]["raft"] == false,
        "the export's pass was over first: {x}"
    );
    assert_eq!(
        k.ok("job_cancel", json!({ "job": h }))["state"],
        "cancelled"
    );
    assert!(k.close().success(), "{}", k.stderr());
}

/// The milestone on real footage, `X5_SAMPLES`: its v635.insv, else its first .insv, read in place (a link to it
/// works; its real folder is the read root). The catalog without a GPU, the file's info; a RAFT 360 still at 3840 and
/// a flat one at 1920 × 1080, each the size asked; 2-5 s exported flat 1280 × 720 H.264 without RAFT and 360 as
/// pano4k with it, followed by job_wait to done, their samples the job's frames; a whole-clip pano57 export (RAFT,
/// Main 10) cancelled at ≥ 30 frames: cancelled within 3 s, no file, no `.part`; stdin's end with an export running.
/// Timings on stdout (`--nocapture`); the files copied to `X5_EXPORT_OUT` when set.
#[test]
fn x5_samples() {
    let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) else {
        println!("X5_SAMPLES unset: skipped");
        return;
    };
    let v635 = d.join("v635.insv");
    let src = match v635.exists() {
        true => v635,
        false => (names(&d).iter())
            .find(|n| n.ends_with(".insv"))
            .map(|n| d.join(n))
            .expect("an .insv in X5_SAMPLES"),
    };
    let real = canonical(&src);
    let _g = gpu();
    let t = Tmp::new("x5");
    let mut k = gpu_kid(&t, real.parent().unwrap(), "", &warm());
    let p = src.to_str().unwrap();
    let out = std::env::var_os("X5_EXPORT_OUT").map(PathBuf::from);
    let keep = |v: &Value| {
        let (Some(o), Some(f)) = (&out, v["path"].as_str()) else {
            return;
        };
        std::fs::create_dir_all(o).unwrap();
        let f = Path::new(f);
        std::fs::copy(f, o.join(f.file_name().unwrap())).unwrap();
        println!("  copied to {}", o.join(f.file_name().unwrap()).display());
    };
    let c = k.ok("catalog", json!({}));
    assert_eq!(c["gpu"]["state"], "off", "the catalog starts no GPU");
    assert!(
        (c["presets"].as_array().unwrap().iter()).any(|x| x["id"] == "pano57"),
        "{c}"
    );
    let f = k.ok("file_info", json!({ "path": p }));
    assert_eq!(f["trailer"]["camera"], "Insta360 X5", "{f}");
    let vt = &f["mp4"]["tracks"][0];
    let rate = vt["samples"].as_f64().unwrap() / vt["duration_s"].as_f64().unwrap();
    println!(
        "{}: {:.2} s at {rate:.3} frames/s",
        real.display(),
        vt["duration_s"]
    );
    for (a, size) in [
        (
            json!({ "path": p, "output": 360, "width": 3840, "time_s": 2 }),
            [3840, 1920],
        ),
        (
            json!({ "path": p, "output": "flat", "width": 1920, "height": 1080, "time_s": 2 }),
            [1920, 1080],
        ),
    ] {
        let t0 = Instant::now();
        let (v, r) = k.render("render_still", a, 120);
        println!(
            "still {}: {:.2} s (the job {} s) → {}",
            bare(&v["settings"]["output"]),
            t0.elapsed().as_secs_f64(),
            v["elapsed_s"],
            bare(&v["path"])
        );
        assert_eq!(
            (&v["state"], &v["settings"]["raft"]),
            (&json!("done"), &json!(true)),
            "{v}"
        );
        assert_eq!(v["source"], json!([real.to_str().unwrap()]), "{v}");
        let b = std::fs::read(v["path"].as_str().unwrap()).unwrap();
        assert_eq!(jpeg_size(&b), size);
        assert_eq!(b.windows(5).any(|w| w == b"GPano"), size[0] == 2 * size[1]);
        let pv = unb64(r["result"]["content"][1]["data"].as_str().unwrap());
        let [w, h] = jpeg_size(&pv);
        assert!(
            w.max(h) == 1568 && pv.len() < 1_000_000,
            "{w} × {h}, {} bytes",
            pv.len()
        );
        keep(&v);
    }
    for a in [
        json!({
            "path": p, "output": "flat", "width": 1280, "height": 720, "codec": "h264", "raft": false,
            "start_s": 2, "end_s": 5,
        }),
        json!({ "path": p, "preset": "pano4k", "start_s": 2, "end_s": 5 }),
    ] {
        let (v, _) = k.render("export", a, 60);
        let n = v["frames_total"].as_u64().unwrap();
        assert!((n as f64 - 3.0 * rate).abs() <= 1.0, "{v}");
        let t0 = Instant::now();
        let (v, notes) = k.wait_job(&job(&v), 300);
        let s = &v["settings"];
        println!(
            "export {} {} × {} {} RAFT {}: {n} frames in {:.1} s ({} frames/s, {} bytes, {} notifications) → {}",
            bare(&s["output"]),
            s["width"],
            s["height"],
            bare(&s["codec"]),
            s["raft"],
            t0.elapsed().as_secs_f64(),
            v["fps"],
            v["bytes"],
            notes.len(),
            bare(&v["path"])
        );
        assert_eq!(
            (&v["state"], &v["frames_done"]),
            (&json!("done"), &json!(n)),
            "{v}"
        );
        assert_eq!(samples(Path::new(v["path"].as_str().unwrap())), n as usize);
        assert!(!notes.is_empty());
        keep(&v);
    }
    let (v, _) = k.render("export", json!({ "path": p, "preset": "pano57" }), 60);
    assert_eq!(
        (&v["settings"]["raft"], &v["settings"]["ten_bit"]),
        (&json!(true), &json!(true)),
        "{v}"
    );
    let h = job(&v);
    let r = k.until(&h, 120, frames_at(30));
    let t0 = Instant::now();
    let c = k.ok("job_cancel", json!({ "job": h }));
    println!(
        "pano57 cancelled at {} frames ({} frames/s) in {:.2} s",
        r["frames_done"],
        r["fps"],
        t0.elapsed().as_secs_f64()
    );
    assert_eq!(c["state"], "cancelled", "{c}");
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    nothing(&c);
    // the whole clip, as any range may lie past the end of a short one (v635: 5.8 s)
    let a = json!({ "path": p, "preset": "flat1080" });
    let (v, _) = k.render("export", a, 60);
    let h = job(&v);
    k.until(&h, 120, frames_at(10));
    let t0 = Instant::now();
    assert!(k.close().success(), "{}", k.stderr());
    println!(
        "the host's end mid-export: {:.2} s",
        t0.elapsed().as_secs_f64()
    );
    assert!(t0.elapsed() < Duration::from_secs(15), "{:?}", t0.elapsed());
    nothing(&v);
    let d = kept(&t, &k);
    assert_eq!(record(&d, &h)["end"]["state"], "cancelled");
    let log = std::fs::read_to_string(d.join("mcp.log")).unwrap();
    println!(
        "{}",
        log.lines()
            .filter(|l| !l.contains(" stdio "))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The app's lens presets through the server on real footage, `X5_SAMPLES`' v627 (read in place): the catalog lists the
/// four, a line about each; a flat 1280 × 720 still of Wide at yaw 40 (dewarp by default: Panini at 150°) is the still
/// asked as that projection and fov, byte for byte, and its results name the preset; Linear without dewarp comes to no
/// projection id; a projection that contradicts the preset is refused. (The agent's still of each preset against the
/// app's own grab of that view: the unit test `agent_lens_parity`.)
#[test]
fn x5_lens() {
    let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) else {
        println!("X5_SAMPLES unset: skipped");
        return;
    };
    let real = canonical(d.join("v627.insv"));
    let _g = gpu();
    let t = Tmp::new("lens");
    let mut k = gpu_kid(&t, real.parent().unwrap(), "", &warm());
    let p = real.to_str().unwrap();
    let c = k.ok("catalog", json!({}));
    let l = c["lenses"]["presets"].as_array().unwrap();
    let ids: Vec<&str> = l.iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["tiny_planet", "wide", "linear", "narrow"]);
    assert!(
        l.iter()
            .all(|x| x["about"].as_str().is_some_and(|a| a.contains('°')))
    );
    assert_eq!(
        l[1]["projection"],
        json!({ "dewarp": "panini", "no_dewarp": null })
    );
    let still = |k: &mut Kid, view: Value| {
        let a = json!({
            "path": p, "output": "flat", "width": 1280, "height": 720, "time_s": 1, "raft": false, "view": view,
        });
        let (v, _) = k.render("render_still", a, 120);
        assert_eq!(v["state"], "done", "{v}");
        let b = std::fs::read(v["path"].as_str().unwrap()).unwrap();
        assert_eq!(jpeg_size(&b), [1280, 720]);
        (b, v["settings"]["view"].clone())
    };
    let (wide, s) = still(&mut k, json!({ "lens": "wide", "yaw": 40 }));
    assert_eq!(
        (&s["lens"], &s["dewarp"], &s["projection"], &s["fov"]),
        (
            &json!("wide"),
            &json!(true),
            &json!("panini"),
            &json!(150.0)
        ),
        "{s}"
    );
    let (panini, s) = still(
        &mut k,
        json!({ "projection": "panini", "fov": 150, "yaw": 40 }),
    );
    assert!(s.get("lens").is_none() && s.get("dewarp").is_none(), "{s}");
    println!(
        "Wide with dewarp at yaw 40: {} bytes; panini at 150°: {} bytes; {}",
        wide.len(),
        panini.len(),
        if wide == panini {
            "the same"
        } else {
            "different"
        }
    );
    assert!(
        wide == panini,
        "the preset's still differs from its projection's"
    );
    let (_, s) = still(
        &mut k,
        json!({ "lens": "linear", "dewarp": false, "yaw": 40 }),
    );
    assert_eq!(
        (&s["projection"], &s["dewarp"], &s["fov"]),
        (&json!(null), &json!(false), &json!(100.0)),
        "{s}"
    );
    let v = json!({ "lens": "linear", "projection": "panini" });
    let e = refused(
        &mut k,
        "render_still",
        json!({ "path": p, "output": "flat", "view": v }),
    );
    assert_eq!(
        e,
        "projection \"panini\" contradicts lens \"linear\": Linear with dewarp true is \"perspective\"; give one of \
         them"
    );
    assert!(k.close().success(), "{}", k.stderr());
}

/// Frames of a video or picture as RGB24, scaled to a size, as FFmpeg (a test tool) decodes them.
struct Rgb {
    c: Child,
    len: usize,
}

impl Rgb {
    /// The first `n` frames of `p` at `w` × `h`.
    fn open(p: &Path, [w, h]: [u32; 2], n: usize) -> Rgb {
        let c = Command::new("ffmpeg")
            .stdio_only()
            .args(["-v", "error", "-i"])
            .arg(p)
            .args([
                "-vf",
                &format!("scale={w}:{h}"),
                "-frames:v",
                &n.to_string(),
            ])
            .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("ffmpeg");
        Rgb {
            c,
            len: (w * h * 3) as usize,
        }
    }
}

impl Iterator for Rgb {
    type Item = Vec<u8>;

    fn next(&mut self) -> Option<Vec<u8>> {
        let mut b = vec![0; self.len];
        let o = self.c.stdout.as_mut().unwrap();
        o.read_exact(&mut b).ok().map(|_| b)
    }
}

impl Drop for Rgb {
    fn drop(&mut self) {
        let _ = self.c.kill();
        let _ = self.c.wait();
    }
}

/// Where RGB24 `b` of `w` × `h` differs from `a` by more than 8 above the noise floor `|a - a2|` (a pixel's most
/// changed channel): the pixels, and per 16 px block whether 8 or more of its pixels did.
fn changed(a: &[u8], a2: &[u8], b: &[u8], [w, h]: [u32; 2]) -> (usize, Vec<bool>) {
    let (w, bw, bh) = (w as usize, w as usize / 16, h as usize / 16);
    let mut n = vec![0u16; bw * bh];
    for y in 0..bh * 16 {
        for x in 0..bw * 16 {
            let i = (y * w + x) * 3;
            let d = |p: &[u8]| (0..3).map(|c| u16::from(a[i + c].abs_diff(p[i + c]))).max();
            if d(b) > d(a2).map(|f| f + 8) {
                n[y / 16 * bw + x / 16] += 1
            }
        }
    }
    let all = n.iter().map(|&k| k as usize).sum();
    (all, n.iter().map(|&k| k >= 8).collect())
}

/// Blur on real footage, `X5_SAMPLES` (its v635.insv, else its first .insv, read in place as in `x5_samples`; it
/// asserts nothing of the content). Nine blurred 360 stills at 3840 without RAFT across the clip find something; at
/// the time with the most, the still rendered sharp twice (the noise floor) differs from the blurred one in some
/// pixels, under 5 % of the frame. 3 s from there exported 360 at 3840 (H.264 QP 18, no RAFT) sharp twice and
/// blurred: the blurred one detecting first, without a frame rate or a time left of its own; job_wait's progress
/// rising out of frames to search + frames + 1; every frame in the file; each searched frame (every 3rd from the
/// first) that changed keeps half of its changed blocks or more on the two after it (`Hide`'s bridge). A whole-clip
/// blurred export: a blurred still started at ≥ 3 searched ends while it is still detecting; cancelled at ≥ 10 searched
/// within 3 s, nothing left. Another one detecting at stdin's end: the host gone within 15 s, nothing left, its record
/// cancelled. Timings on stdout (`--nocapture`); the stills and exports copied to `X5_EXPORT_OUT` when set.
#[test]
fn x5_blur() {
    let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) else {
        println!("X5_SAMPLES unset: skipped");
        return;
    };
    let v635 = d.join("v635.insv");
    let src = match v635.exists() {
        true => v635,
        false => (names(&d).iter())
            .find(|n| n.ends_with(".insv"))
            .map(|n| d.join(n))
            .expect("an .insv in X5_SAMPLES"),
    };
    let real = canonical(&src);
    let _g = gpu();
    let t = Tmp::new("x5blur");
    let mut k = gpu_kid(&t, real.parent().unwrap(), "", &warm());
    let p = src.to_str().unwrap();
    let out = std::env::var_os("X5_EXPORT_OUT").map(PathBuf::from);
    let keep = |v: &Value| {
        let (Some(o), Some(f)) = (&out, v["path"].as_str()) else {
            return;
        };
        std::fs::create_dir_all(o).unwrap();
        let f = Path::new(f);
        std::fs::copy(f, o.join(f.file_name().unwrap())).unwrap();
    };
    let f = k.ok("file_info", json!({ "path": p }));
    let dur = f["mp4"]["tracks"][0]["duration_s"].as_f64().unwrap();
    println!("{}: {dur:.2} s", real.display());
    let still = |at: f64, blur: bool| json!({ "path": p, "output": 360, "width": 3840, "raft": false, "time_s": at, "blur": blur });
    let mut best = (0, 0.0, Value::Null);
    for i in 0..9 {
        let at = (dur * (2 * i + 1) as f64 / 18.0 * 100.0).round() / 100.0;
        let t0 = Instant::now();
        let (v, _) = k.render("render_still", still(at, true), 120);
        assert_eq!(v["state"], "done", "{v}");
        let f = &v["blur"]["found"];
        let [fa, pl] = ["faces", "plates"].map(|x| f[x]["detections"].as_u64().unwrap());
        println!(
            "blurred still at {at:.2} s: {fa} faces, {pl} plates in {:.2} s, its pass {} s",
            t0.elapsed().as_secs_f64(),
            f["pass_s"]
        );
        keep(&v);
        if fa + pl > best.0 {
            best = (fa + pl, at, v)
        }
    }
    let (n, at, blurred) = best;
    assert!(n > 0, "nothing found on nine stills");
    let sharp: Vec<Value> = (0..2)
        .map(|_| k.render("render_still", still(at, false), 120).0)
        .collect();
    keep(&sharp[0]);
    let file = |v: &Value| PathBuf::from(v["path"].as_str().unwrap());
    let px = |v: &Value| Rgb::open(&file(v), [3840, 1920], 1).next().unwrap();
    let (a, a2, b) = (px(&sharp[0]), px(&sharp[1]), px(&blurred));
    let floor = a.iter().zip(&a2).filter(|(x, y)| x != y).count();
    let (c, _) = changed(&a, &a2, &b, [3840, 1920]);
    let share = c as f64 / (3840.0 * 1920.0);
    println!(
        "at {at:.2} s ({n} detections): the sharp pair {} ({floor} bytes apart decoded); {c} pixels changed by the \
         blur, {:.2} % of the frame",
        match std::fs::read(file(&sharp[0])).unwrap() == std::fs::read(file(&sharp[1])).unwrap() {
            true => "byte-equal",
            false => "not byte-equal",
        },
        100.0 * share
    );
    assert!(c > 0 && share < 0.05, "{c} pixels changed");
    let s0 = at.min(dur - 3.5).max(0.0);
    let e = |blur: bool| {
        json!({
            "path": p, "preset": "pano4k264", "qp": 18, "raft": false, "start_s": s0, "end_s": s0 + 3.0,
            "blur": blur,
        })
    };
    let mut sharp = vec![];
    for _ in 0..2 {
        let (v, _) = k.render("export", e(false), 60);
        let (v, _) = k.wait_job(&job(&v), 300);
        assert_eq!(v["state"], "done", "{v}");
        sharp.push(v)
    }
    let (v, _) = k.render("export", e(true), 60);
    let h = job(&v);
    let [frames, search] =
        [&v["frames_total"], &v["blur"]["frames_to_search"]].map(|x| x.as_u64().unwrap());
    // the pass's span takes in the source frames the span's ends fall in: one more to search at most
    assert!(search.abs_diff(frames.div_ceil(3)) <= 1, "{v}");
    let s = k.until(&h, 120, |v| v["phase"] == "detecting");
    assert_eq!(
        (&s["fps"], &s["eta_s"]),
        (&Value::Null, &Value::Null),
        "{s}"
    );
    let t0 = Instant::now();
    let (v, n) = k.wait_job(&h, 600);
    let b = &v["blur"];
    let pass = b["found"]["pass_s"].as_f64().unwrap();
    println!(
        "blurred export of {s0:.2}-{:.2} s: {:.1} s after detecting; its pass {pass} s over {search} frames ({:.2} \
         searched/s), {} faces, {} plates; the sharp one {} s",
        s0 + 3.0,
        t0.elapsed().as_secs_f64(),
        search as f64 / pass,
        b["found"]["faces"]["detections"],
        b["found"]["plates"]["detections"],
        sharp[0]["secs"]
    );
    assert_eq!(
        (&v["state"], &v["frames_done"], &b["frames_searched"]),
        (&json!("done"), &json!(frames), &json!(search)),
        "{v}"
    );
    assert_eq!(samples(&file(&v)), frames as usize);
    let total = (search + frames + 1) as f64;
    let x: Vec<f64> = (n.iter())
        .map(|n| n["params"]["progress"].as_f64().unwrap())
        .collect();
    assert!(n.iter().all(|n| n["params"]["total"] == total), "{n:?}");
    assert!(
        x.len() >= 2 && x.windows(2).all(|w| w[0] < w[1]) && x.iter().all(|x| *x < total),
        "{x:?}"
    );
    keep(&v);
    keep(&sharp[0]);
    let (m, size) = ((frames as usize).min(33), [1920, 960]);
    let mut vids = [&sharp[0], &sharp[1], &v].map(|v| Rgb::open(&file(v), size, m));
    let blocks: Vec<Vec<bool>> = (0..m)
        .map(|_| {
            let [a, a2, b] = vids.each_mut().map(|v| v.next().expect("a frame"));
            changed(&a, &a2, &b, size).1
        })
        .collect();
    let mut seen = 0;
    for i in (0..m - 2).step_by(3) {
        let n = blocks[i].iter().filter(|x| **x).count();
        if n == 0 {
            continue;
        }
        seen += 1;
        for j in i + 1..i + 3 {
            let kept = (blocks[i].iter().zip(&blocks[j]))
                .filter(|(a, b)| **a && **b)
                .count();
            assert!(
                kept * 2 >= n,
                "frame {j} keeps {kept} of frame {i}'s {n} changed blocks"
            );
        }
    }
    println!("{seen} searched frames of the first {m} changed, each bridged to the two after it");
    assert!(seen > 0);
    // the biggest sample: its pass has to outlast the still and the cancel below (v635's ends 3 s after an idle
    // host's still)
    let big = (names(&d).iter())
        .filter(|n| n.ends_with(".insv"))
        .map(|n| d.join(n))
        .max_by_key(|f| std::fs::metadata(f).map_or(0, |m| m.len()))
        .unwrap();
    let mut a = long(&big);
    a["blur"] = true.into();
    let (v, _) = k.render("export", a, 60);
    let h = job(&v);
    println!(
        "{} blurred whole: {} frames to search of {}",
        big.display(),
        v["blur"]["frames_to_search"],
        v["frames_total"]
    );
    k.until(&h, 300, |v| {
        v["blur"]["frames_searched"].as_u64() >= Some(3)
    });
    let t0 = Instant::now();
    let (s, _) = k.render("render_still", still(at, true), 120);
    let x = k.ok("job_status", json!({ "job": h }));
    println!(
        "a blurred still during its pass: {:.2} s; the export then {} at {} searched, {} s left at {} searched/s",
        t0.elapsed().as_secs_f64(),
        x["phase"],
        x["blur"]["frames_searched"],
        x["blur"]["eta_s"],
        x["blur"]["fps"]
    );
    assert_eq!(s["state"], "done", "{s}");
    assert!(
        x["phase"] == "detecting"
            && x["eta_s"].is_null()
            && x["blur"]["eta_s"].as_f64() > Some(0.0),
        "{x}"
    );
    let r = k.until(&h, 300, |v| {
        v["blur"]["frames_searched"].as_u64() >= Some(10)
    });
    let t0 = Instant::now();
    let c = k.ok("job_cancel", json!({ "job": h }));
    println!(
        "cancelled at {} searched in {:.2} s",
        r["blur"]["frames_searched"],
        t0.elapsed().as_secs_f64()
    );
    assert_eq!(
        (&c["state"], &c["frames_done"]),
        (&json!("cancelled"), &json!(0)),
        "{c}"
    );
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    nothing(&c);
    let (v, _) = k.render(
        "export",
        json!({ "path": p, "preset": "flat1080", "blur": true }),
        60,
    );
    let h = job(&v);
    k.until(&h, 300, |v| {
        v["blur"]["frames_searched"].as_u64() >= Some(5)
    });
    let t0 = Instant::now();
    assert!(k.close().success(), "{}", k.stderr());
    println!(
        "the host's end mid-pass: {:.2} s",
        t0.elapsed().as_secs_f64()
    );
    assert!(t0.elapsed() < Duration::from_secs(15), "{:?}", t0.elapsed());
    nothing(&v);
    assert_eq!(record(&kept(&t, &k), &h)["end"]["state"], "cancelled");
}

// The render worker of a host of x5desk's window: the real `x5desk mcp render-worker` (this binary's engine, this
// machine's GPU) driven through `mcp::remote::Remote`, as the window's host drives it, the `.part`s reserved here.

/// A Remote over `x5desk mcp render-worker` with `t`'s dirs (its catalog is not read here) and a start whose log lines
/// `log` keeps, its self-test in the worker's own `gpu-check` child.
#[cfg(unix)]
fn worker(
    t: Arc<Tmp>,
) -> (
    mcp::remote::Remote,
    mcp::render::Start,
    Arc<Mutex<Vec<String>>>,
) {
    let r = mcp::remote::Remote::new(Default::default(), move || {
        x5desk(&t, &["mcp", "render-worker"])
    });
    let log = Arc::new(Mutex::new(vec![]));
    let l2 = log.clone();
    let s = mcp::render::Start {
        cubecl: None,
        child: Some(env!("CARGO_BIN_EXE_x5desk").into()),
        log: Arc::new(move |l| l2.lock().unwrap().push(l)),
        halt: Arc::default(),
    };
    (r, s, log)
}

/// `req` submitted on `lane` into `<dir>/<name>.<ext>`, its `.part` reserved here: the file and the run.
#[cfg(unix)]
fn submit(
    r: &mcp::remote::Remote,
    req: mcp::render::Req,
    plan: &mcp::render::Plan,
    dir: &Path,
    name: &str,
    lane: mcp::render::Lane,
) -> (PathBuf, media::part::Id, Arc<dyn mcp::render::Run>) {
    use mcp::render::Render;
    std::fs::create_dir_all(dir).unwrap();
    let dst = dir.join(format!("{name}.{}", plan.ext));
    let part = media::part::create(&dst).unwrap();
    let id = part.id;
    let run = r.submit(req, plan, &dst, part, lane).unwrap();
    (dst, id, run)
}

/// Run `run`'s state once `f` holds (looked at every 100 ms, up to `secs`).
#[cfg(unix)]
fn run_until(
    run: &Arc<dyn mcp::render::Run>,
    secs: u64,
    f: impl Fn(&mcp::render::RunSt) -> bool,
) -> mcp::render::RunSt {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let s = run.state();
        if f(&s) {
            return s;
        }
        assert!(Instant::now() < end, "{s:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A 360 still at 3840 without RAFT of `f` at `t` s.
#[cfg(unix)]
fn still_req(f: &Path, t: f64) -> mcp::render::Req {
    mcp::render::Req {
        kind: mcp::render::Kind::Still,
        files: vec![f.to_path_buf()],
        want: mcp::render::Want {
            output: Some(mcp::render::Output::Pano),
            width: Some(3840),
            time_s: Some(t),
            raft: Some(false),
            ..Default::default()
        },
    }
}

/// `x5desk mcp render-worker` through `Remote` on synth's recording: the check, the GPU's start (its log lines
/// passed on), a still published into the `.part` reserved here, the size asked; a whole-clip pano57 export killed with
/// its worker (SIGKILL) mid-way: the run fails with the worker's end, its `.part` settled by identity, and the next
/// call's new worker renders a still; that export again ended with the host (`Remote::end(host::WORKER)`): the worker
/// ends by itself at its stdin's end within the bound (time on stdout), the run cancelled, nothing published.
#[cfg(unix)]
#[test]
fn worker_synth() {
    use mcp::render::{Kind, Lane, Render, Req, RunSt, Want};
    let _g = gpu();
    let t = Arc::new(Tmp::new("wsynth"));
    let src = synth(&t);
    let (r, s, log) = worker(t.clone());
    let p = r.check(&still_req(&src, 1.0)).unwrap();
    assert_eq!(p.size, [3840, 1920]);
    let i = r.start(&s).unwrap();
    assert!(!i.adapter.is_empty(), "{i:?}");
    let (dst, _, run) = submit(
        &r,
        still_req(&src, 1.0),
        &p,
        &t.d.join("agent"),
        "s",
        Lane::Still,
    );
    let st = run_until(&run, 120, |s| {
        !matches!(s, RunSt::Queued | RunSt::Running { .. })
    });
    assert!(matches!(st, RunSt::Done { frames: 1, .. }), "{st:?}");
    assert_eq!(jpeg_size(&std::fs::read(&dst).unwrap()), [3840, 1920]);
    assert!(!media::part::of(&dst).exists());
    let l = log.lock().unwrap().join("\n");
    assert!(
        l.contains("the GPU is up in") && l.contains("gpu-check: passed"),
        "{l}"
    );
    let done = |s: &RunSt| !matches!(s, RunSt::Queued | RunSt::Running { .. });
    let long = || Req {
        kind: Kind::Export,
        files: vec![src.clone()],
        want: Want {
            preset: Some("pano57".into()),
            raft: Some(false),
            stabilisation: Some("off".into()),
            ten_bit: (!main10()).then_some(false),
            ..Default::default()
        },
    };
    let p = r.check(&long()).unwrap();
    let out = t.d.join("agent");
    let (dst, id, run) = submit(&r, long(), &p, &out, "long", Lane::Export);
    run_until(
        &run,
        120,
        |s| matches!(s, RunSt::Running { done, .. } if *done >= 5),
    );
    let pid = r.pid().unwrap();
    // SAFETY: kill(2) on the worker this Remote started
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
    let st = run_until(&run, 5, done);
    assert_eq!(st, RunSt::Failed(mcp::remote::ended("signal 9, SIGKILL")));
    assert_eq!(
        media::part::settle(&media::part::of(&dst), &dst, &id),
        media::part::Settled::Gone
    );
    assert!(!dst.exists() && !media::part::of(&dst).exists());
    let p = r.check(&still_req(&src, 2.0)).unwrap();
    assert!(r.pid().is_some_and(|x| x != pid), "a new worker");
    r.start(&s).unwrap();
    let (dst, _, run) = submit(&r, still_req(&src, 2.0), &p, &out, "again", Lane::Still);
    assert!(matches!(run_until(&run, 120, done), RunSt::Done { .. }));
    assert!(dst.is_file());
    let p = r.check(&long()).unwrap();
    let (dst, id, run) = submit(&r, long(), &p, &out, "ended", Lane::Export);
    run_until(
        &run,
        120,
        |s| matches!(s, RunSt::Running { done, .. } if *done >= 5),
    );
    let pid = r.pid().unwrap();
    let t0 = Instant::now();
    r.end(mcp::host::WORKER);
    let took = t0.elapsed();
    println!("Remote::end with an export running in the real worker: {took:?}");
    assert!(took < mcp::host::WORKER, "it ended by itself: {took:?}");
    // SAFETY: kill(2) with signal 0 only checks that the process exists
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1, "gone, reaped");
    assert_eq!(run.state(), RunSt::Cancelled);
    assert_eq!(
        media::part::settle(&media::part::of(&dst), &dst, &id),
        media::part::Settled::Gone
    );
    assert!(!dst.exists() && !media::part::of(&dst).exists());
    drop(r);
}

/// `x5desk mcp render-worker` through `Remote` on `X5_SAMPLES` (its v635.insv, else its first .insv, read in place):
/// a 360 still at 3840 and a 1 s flat 1280 × 720 H.264 export without RAFT rendered by the worker into the `.part`s
/// reserved here, the still the size asked and the export the frames planned; then a whole-clip pano57 export killed
/// with its worker (SIGKILL) mid-way: the run fails with the worker's end, its `.part` settled by identity, and the
/// next call's new worker renders a still. Timings on stdout (`--nocapture`).
#[cfg(unix)]
#[test]
fn x5_samples_worker() {
    use mcp::render::{Kind, Lane, Output, Render, Req, RunSt, Want};
    let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) else {
        println!("X5_SAMPLES unset: skipped");
        return;
    };
    let v635 = d.join("v635.insv");
    let src = match v635.exists() {
        true => v635,
        false => (names(&d).iter())
            .find(|n| n.ends_with(".insv"))
            .map(|n| d.join(n))
            .expect("an .insv in X5_SAMPLES"),
    };
    let real = canonical(&src);
    let _g = gpu();
    let t = Arc::new(Tmp::new("wx5"));
    let out = t.d.join("agent");
    let (r, s, log) = worker(t.clone());
    let done = |s: &RunSt| !matches!(s, RunSt::Queued | RunSt::Running { .. });
    let t0 = Instant::now();
    let p = r.check(&still_req(&real, 2.0)).unwrap();
    let i = r.start(&s).unwrap();
    println!(
        "worker up in {:.2} s on {}",
        t0.elapsed().as_secs_f64(),
        i.adapter
    );
    let t0 = Instant::now();
    let (dst, _, run) = submit(&r, still_req(&real, 2.0), &p, &out, "still", Lane::Still);
    let st = run_until(&run, 120, done);
    println!("still: {:.2} s", t0.elapsed().as_secs_f64());
    assert!(matches!(st, RunSt::Done { frames: 1, .. }), "{st:?}");
    assert_eq!(jpeg_size(&std::fs::read(&dst).unwrap()), [3840, 1920]);
    let flat = || Req {
        kind: Kind::Export,
        files: vec![real.clone()],
        want: Want {
            output: Some(Output::Flat),
            width: Some(1280),
            height: Some(720),
            codec: Some("h264".into()),
            raft: Some(false),
            stabilisation: Some("off".into()),
            start_s: Some(2.0),
            end_s: Some(3.0),
            ..Default::default()
        },
    };
    let p = r.check(&flat()).unwrap();
    let t0 = Instant::now();
    let (dst, _, run) = submit(&r, flat(), &p, &out, "flat", Lane::Export);
    let st = run_until(&run, 300, done);
    println!(
        "export of {} frames: {:.2} s",
        p.frames,
        t0.elapsed().as_secs_f64()
    );
    assert!(
        matches!(st, RunSt::Done { frames, .. } if frames == p.frames),
        "{st:?}"
    );
    assert_eq!(samples(&dst), p.frames as usize);
    let long = || Req {
        kind: Kind::Export,
        files: vec![real.clone()],
        want: Want {
            preset: Some("pano57".into()),
            raft: Some(false),
            stabilisation: Some("off".into()),
            ten_bit: (!main10()).then_some(false),
            ..Default::default()
        },
    };
    let p = r.check(&long()).unwrap();
    let (dst, id, run) = submit(&r, long(), &p, &out, "long", Lane::Export);
    run_until(
        &run,
        300,
        |s| matches!(s, RunSt::Running { done, .. } if *done >= 5),
    );
    let pid = r.pid().unwrap();
    let t0 = Instant::now();
    // SAFETY: kill(2) on the test's own grandchild's parent: the worker this Remote started
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
    let st = run_until(&run, 5, done);
    println!(
        "the run read its worker's end in {:.2} s",
        t0.elapsed().as_secs_f64()
    );
    assert_eq!(st, RunSt::Failed(mcp::remote::ended("signal 9, SIGKILL")));
    assert_eq!(
        media::part::settle(&media::part::of(&dst), &dst, &id),
        media::part::Settled::Gone
    );
    assert!(!dst.exists() && !media::part::of(&dst).exists());
    let t0 = Instant::now();
    let p = r.check(&still_req(&real, 1.0)).unwrap();
    assert!(r.pid().is_some_and(|x| x != pid), "a new worker");
    r.start(&s).unwrap();
    let (dst, _, run) = submit(&r, still_req(&real, 1.0), &p, &out, "again", Lane::Still);
    assert!(matches!(run_until(&run, 120, done), RunSt::Done { .. }));
    assert!(dst.is_file());
    println!("a new worker's still: {:.2} s", t0.elapsed().as_secs_f64());
    let l = log.lock().unwrap().join("\n");
    assert!(l.contains(&mcp::remote::ended("signal 9, SIGKILL")), "{l}");
}

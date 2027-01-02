//! The agents' jobs, as the MCP host keeps them: its files in `<config>/x5desk` (`mcp-jobs`, `mcp-renders` and its
//! queue `mcp-downloads`, read with mcp's own types whenever one changes), whether a host holds them (its lock,
//! `mcp-downloads.lock`, held from its start until its files are saved the last time) and, while Activity shows one
//! of them unfinished, the host's own reading of them: `job_list` once a second over a connection to it. Only then: the
//! files hold no progress, and a headless host logs every call and holds its camera while calls come (its idle
//! release). While this window has a host (`mcp::window`), the connection is the window's own ([`Own`]: client
//! `window`, whose job_list and job_cancel no tier turns off and whose job_list is not logged one by one); while
//! another process hosts, one to the endpoint, made as a proxying `x5desk mcp` makes one but never electing; while the
//! endpoint is the window's own socket and its host is not there yet, none (a Cancel waits); it changes over within a
//! second. Cancel is the host's `job_cancel` over that connection, once it answered (one written into the backlog of a
//! host that does not serve yet would run later, as the host's other client), so the host's rules decide what it stops
//! and how it settles. A thread does all of it; the UI reads its latest snapshot.
//! Jobs of a host whose files are elsewhere (`--sim`, `X5DESK_TEST`, one that keeps them in memory because another
//! holds the lock) are not seen.

use super::{AGENT, Act, Kind, Row, day, mmss, short};
use crate::{camera::mb, dl, l10n::t};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

/// The states a job can be in, as the host names them; `stopped`: a download its host left unfinished (the next
/// host goes on with it).
const STATES: [&str; 6] = [
    "queued",
    "running",
    "done",
    "failed",
    "cancelled",
    "stopped",
];

/// What an agent's job makes.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// downloads this many files
    Dl(usize),
    /// an export: its format, as the Export sheet names it
    Export(String),
    /// a still of a recording (its file name) at a time (s), so wide and high
    Still(String, f64, [u64; 2]),
}

/// One agent's job as the window shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    /// its handle, `<host id>-<n>`
    pub h: String,
    pub what: What,
    /// its file (a download's first)
    pub dst: PathBuf,
    /// when it was made
    pub at: SystemTime,
    /// one of [`STATES`]
    pub st: &'static str,
    /// bytes (downloads) or frames (renders) there, and in all
    pub done: u64,
    pub total: u64,
    /// why it failed, or why it was cancelled when not by a cancel
    pub err: String,
    /// how long a render ran; the file's bytes, done
    pub secs: f64,
    pub bytes: u64,
    /// the host's note (a download waiting for the camera), and the rate since the host's first reading of its
    /// progress here (bytes or frames a second)
    pub note: Option<String>,
    pub rate: Option<f64>,
}

impl Job {
    pub fn over(&self) -> bool {
        !matches!(self.st, "queued" | "running")
    }

    /// Downloads one at a time, stills and exports each in a lane of their own.
    fn lane(&self) -> u8 {
        match self.what {
            What::Dl(_) => 0,
            What::Still(..) => 1,
            What::Export(_) => 2,
        }
    }
}

/// `s` as one of [`STATES`].
fn state(s: &str) -> Option<&'static str> {
    STATES.iter().find(|x| **x == s).copied()
}

/// What an export's settings (`settings` of its record) make, as the Export sheet names it: the preset's name, else
/// its kind and size; the blur.
pub fn format(s: &Value) -> String {
    use crate::export::PRESETS;
    let p = (s["preset"].as_str()).and_then(|k| PRESETS.iter().find(|p| p.0 == k));
    let what = match p {
        Some(p) => t(p.1).to_string(),
        None => tr!(
            "{kind} {w} × {h}",
            kind = t(if s["output"] == "360" { "360" } else { "flat" }),
            w = s["width"].as_u64().unwrap_or(0),
            h = s["height"].as_u64().unwrap_or(0)
        ),
    };
    let b = |k: &str| (s["blur"].as_array()).is_some_and(|v| v.iter().any(|x| x == k));
    format!("{what}{}", crate::export::blurred(b("faces"), b("plates")))
}

/// The jobs kept in `dir` (the host's files), oldest first (one host's of one time as made, `job::seq`: a time kept
/// has only ms, and a host moves a render that ended to the end of its records; as `job_list` orders them), and how
/// many lines did not parse (left out). An error when a file is there but cannot be read.
pub fn read(dir: &Path) -> std::io::Result<(Vec<Job>, usize)> {
    use ::mcp::{job::Jobs, render::Kind as R, renders::Renders};
    let (jobs, a) = Jobs::load(String::new(), dir.join("mcp-jobs"))?;
    let (rs, b) = Renders::load(dir.join("mcp-renders"))?;
    // the host's queue, read and never saved
    let q = dl::Queue::load(Some(dir.join("mcp-downloads")));
    let mut v: Vec<Job> = (jobs.v.iter())
        .map(|j| {
            let p = j.prog(&q);
            let err = p.parts.iter().map(|x| &x.err).find(|e| !e.is_empty());
            Job {
                h: j.h.clone(),
                what: What::Dl(j.files.len()),
                dst: j.files.first().map(|f| f.dst.clone()).unwrap_or_default(),
                at: j.at,
                st: p.state,
                done: p.done,
                total: p.total,
                err: err.cloned().unwrap_or_default(),
                secs: 0.0,
                bytes: j.files.iter().filter_map(|f| f.size).sum(),
                note: None,
                rate: None,
            }
        })
        .collect();
    for (i, r) in rs.v.iter().enumerate() {
        let (p, s) = (rs.prog(i), &r.settings);
        let what = match r.kind {
            R::Export => What::Export(format(s)),
            R::Still => {
                let src = (r.src.first().and_then(|f| f.file_name()))
                    .map_or(String::new(), |n| n.to_string_lossy().into());
                let wh = ["width", "height"].map(|k| s[k].as_u64().unwrap_or(0));
                What::Still(src, s["time_s"].as_f64().unwrap_or(0.0), wh)
            }
        };
        v.push(Job {
            h: r.h.clone(),
            what,
            dst: r.dst.clone(),
            at: r.at,
            st: p.state,
            done: p.done,
            total: p.total,
            err: p.err,
            secs: p.secs.unwrap_or(0.0),
            bytes: p.bytes.unwrap_or(0),
            note: None,
            rate: None,
        })
    }
    v.sort_by(|a, b| (a.at, ::mcp::job::seq(&a.h)).cmp(&(b.at, ::mcp::job::seq(&b.h))));
    Ok((v, a + b))
}

/// The host's reading of a job: state, bytes or frames there and in all, its note.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub st: &'static str,
    pub done: u64,
    pub total: u64,
    pub note: Option<String>,
}

/// The host's `job_list` answer by handle; rows that don't parse are left out.
pub fn live(v: &Value) -> HashMap<String, Live> {
    let rows = v["jobs"].as_array().into_iter().flatten();
    rows.filter_map(|j| {
        let (d, n) = match j["kind"].as_str()? {
            "download" => ("done_bytes", "total_bytes"),
            _ => ("frames_done", "frames_total"),
        };
        let l = Live {
            st: state(j["state"].as_str()?)?,
            done: j[d].as_u64().unwrap_or(0),
            total: j[n].as_u64().unwrap_or(0),
            note: j["note"].as_str().map(Into::into),
        };
        Some((j["job"].as_str()?.into(), l))
    })
    .collect()
}

/// The files' jobs `v` as the window shows them. With the host's reading (`live`) a job takes its state and progress,
/// its rate from `seen` (its first reading with progress, at `now`). Without a host (`host` false) an unfinished one
/// ends as its host left it: a render cancelled (the next host settles it so), a download stopped (the next host goes
/// on with it).
pub fn merge(
    mut v: Vec<Job>,
    host: bool,
    live: Option<&HashMap<String, Live>>,
    seen: &mut HashMap<String, (Instant, u64)>,
    now: Instant,
) -> Vec<Job> {
    for j in &mut v {
        match live.and_then(|m| m.get(&j.h)) {
            Some(l) => {
                (j.st, j.done, j.total, j.note) = (l.st, l.done, l.total, l.note.clone());
                if j.st == "running" && j.done > 0 {
                    let e = seen.entry(j.h.clone()).or_insert((now, j.done));
                    if j.done < e.1 {
                        *e = (now, j.done)
                    }
                    let dt = now.duration_since(e.0).as_secs_f64();
                    j.rate = (dt >= 1.0 && j.done > e.1).then(|| (j.done - e.1) as f64 / dt);
                }
            }
            None if !host && !j.over() => match j.what {
                What::Dl(_) => j.st = "stopped",
                _ => (j.st, j.err) = ("cancelled", ::mcp::renders::GONE.into()),
            },
            None => {}
        }
    }
    seen.retain(|h, _| v.iter().any(|j| j.h == *h && j.st == "running"));
    v
}

/// Whether a host holds the files in `dir`: their lock is taken (tried without waiting, and let go at once).
fn held(dir: &Path) -> bool {
    let Ok(f) = std::fs::File::open(dir.join("mcp-downloads.lock")) else {
        return false;
    };
    matches!(f.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock))
}

/// The worker's latest reading.
#[derive(Clone, Debug, Default)]
pub struct Snap {
    pub jobs: Vec<Job>,
    /// the files were read (once at least), a host holds them, its reading came this time
    pub read: bool,
    pub host: bool,
    pub live: bool,
    /// this zone's offset from UTC, s (the finished jobs of today)
    pub off: i64,
    /// why the files or the host could not be read, or a cancel failed
    pub err: Option<String>,
}

/// A request's `_meta` on MCP 2026-07-28, which needs no handshake.
fn meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "x5desk window", "version": env!("CARGO_PKG_VERSION") },
    })
}

/// A `tools/call` answer: the result's structured content, or why it failed (a protocol error or the tool's).
pub fn answer(v: &Value) -> Result<Value, String> {
    if let Some(e) = v.get("error") {
        return Err(e["message"].as_str().unwrap_or("error").into());
    }
    let r = &v["result"];
    match r["isError"].as_bool() {
        Some(true) => Err(r["content"][0]["text"].as_str().unwrap_or("error").into()),
        _ => Ok(r["structuredContent"].clone()),
    }
}

/// This window's own hosting as the worker reaches it (`mcp::window::Local`): which way its host is reached now, and
/// then a connection to its host served as client `window`.
pub trait Own: Send {
    /// which way the host is reached now (`Local::way`)
    fn via(&self) -> Via;
    /// a connection to its host; none when it has none (its end began)
    #[cfg(unix)]
    fn conn(&self) -> Option<std::os::unix::net::UnixStream>;
}

#[cfg(unix)]
impl Own for ::mcp::window::Local {
    fn via(&self) -> Via {
        use ::mcp::window::Way;
        match self.way() {
            Way::Own => Via::Own,
            Way::Wait => Via::Wait,
            Way::Endpoint => Via::Endpoint,
        }
    }

    fn conn(&self) -> Option<std::os::unix::net::UnixStream> {
        ::mcp::window::Local::conn(self)
    }
}

/// Which way the worker reaches the host: this window's own connection while it has a host (serving, or about to);
/// none while the endpoint is this window's own socket and its host is not there yet; else the endpoint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Via {
    Own,
    Wait,
    Endpoint,
}

/// A connection to the host (`mcp::endpoint::client`, or this window's own): one request at a time, its answer read
/// back.
#[cfg(unix)]
struct Conn {
    w: std::os::unix::net::UnixStream,
    r: std::io::BufReader<std::os::unix::net::UnixStream>,
    /// requests sent (a connection kept has answered each: a failed link drops it)
    n: u64,
    via: Via,
}

#[cfg(unix)]
impl Conn {
    /// None when nobody hosts at `ep`.
    fn open(ep: &Path) -> Result<Option<Conn>, String> {
        let e = |e: std::io::Error| format!("{}: {e}", ep.display());
        let Some(s) = ::mcp::endpoint::client(ep).map_err(e)? else {
            return Ok(None);
        };
        Conn::on(s, Via::Endpoint).map(Some).map_err(e)
    }

    /// Over `o`'s connection; none when it gives none (its hosting ended meanwhile).
    fn own(o: &dyn Own) -> Result<Option<Conn>, String> {
        let Some(s) = o.conn() else { return Ok(None) };
        Conn::on(s, Via::Own)
            .map(Some)
            .map_err(|e| format!("{}: {e}", t("this window's agents' host")))
    }

    fn on(s: std::os::unix::net::UnixStream, via: Via) -> std::io::Result<Conn> {
        // a cancel waits up to 3 s for its download
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        let r = std::io::BufReader::new(s.try_clone()?);
        Ok(Conn { w: s, r, n: 0, via })
    }

    /// Tool `name`'s answer ([`answer`]); Err with the link's failure in the second place too.
    fn call(&mut self, name: &str, args: Value) -> Result<Value, (String, bool)> {
        use std::io::{BufRead, Write};
        self.n += 1;
        let p = json!({ "name": name, "arguments": args, "_meta": meta() });
        let m = json!({ "jsonrpc": "2.0", "id": self.n, "method": "tools/call", "params": p });
        let gone = |e: String| (e, true);
        writeln!(self.w, "{m}").map_err(|e| gone(e.to_string()))?;
        let mut l = String::new();
        loop {
            l.clear();
            match self.r.read_line(&mut l) {
                Ok(0) => return Err(gone(t("x5desk mcp ended").into())),
                Ok(_) => {}
                Err(e) => return Err(gone(e.to_string())),
            }
            // notifications, and anything that is no answer to this
            match serde_json::from_str::<Value>(&l) {
                Ok(v) if v["id"] == self.n => return answer(&v).map_err(|e| (e, false)),
                _ => {}
            }
        }
    }
}

/// Not on Windows yet: the files only, no host's reading or cancel.
#[cfg(not(unix))]
struct Conn {
    n: u64,
    via: Via,
}

#[cfg(not(unix))]
impl Conn {
    fn open(_: &Path) -> Result<Option<Conn>, String> {
        Err(t("x5desk mcp's reading and Cancel: not on Windows yet").into())
    }

    fn own(_: &dyn Own) -> Result<Option<Conn>, String> {
        Conn::open(Path::new(""))
    }

    fn call(&mut self, _: &str, _: Value) -> Result<Value, (String, bool)> {
        unreachable!()
    }
}

/// The host's `job_list` over `conn` into `live`, or why not into `lerr` (the connection let go of when the link
/// failed).
fn list(
    conn: &mut Option<Conn>,
    live: &mut Option<HashMap<String, Live>>,
    lerr: &mut Option<String>,
) {
    if let Some(c) = conn {
        match c.call("job_list", json!({ "limit": 500 })) {
            Ok(v) => (*live, *lerr) = (Some(self::live(&v)), None),
            Err((e, gone)) => {
                if gone {
                    *conn = None
                }
                *lerr = Some(e)
            }
        }
    }
}

/// The worker: the files in `dir` read whenever they change, the host's reading (over this window's own connection
/// while `own` says so, none while it says to wait, else at endpoint `ep`) while `look` and a job is unfinished, the
/// cancels `rx` brings; every second, or at once for a cancel.
fn work(
    dir: PathBuf,
    ep: Result<Option<PathBuf>, String>,
    own: Option<Box<dyn Own>>,
    snap: Arc<Mutex<Snap>>,
    look: Arc<AtomicBool>,
    rx: mpsc::Receiver<String>,
    ctx: egui::Context,
) {
    let files = ["mcp-jobs", "mcp-renders", "mcp-downloads"].map(|f| dir.join(f));
    let stat = |f: &PathBuf| {
        std::fs::metadata(f)
            .ok()
            .map(|m| (m.len(), m.modified().ok()))
    };
    let (mut stamp, mut jobs, mut ferr) = (None, vec![], None);
    let (mut conn, mut seen, mut asked): (Option<Conn>, _, Vec<String>) =
        (None, HashMap::new(), vec![]);
    // why the last cancel failed (until the next), why the host's reading did not come
    let (mut kerr, mut lerr): (Option<String>, Option<String>) = (None, None);
    loop {
        let s = files.each_ref().map(stat);
        if stamp.as_ref() != Some(&s) {
            match read(&dir) {
                Ok((v, bad)) => {
                    if bad > 0 {
                        eprintln!(
                            "x5desk: {}: {bad} lines of agents' jobs that do not parse",
                            dir.display()
                        );
                    }
                    (jobs, ferr) = (v, None)
                }
                Err(e) => ferr = Some(format!("{}: {e}", dir.display())),
            }
            stamp = Some(s);
        }
        // the way before the lock: the window stores its host after its attach took the kept files' lock (or found it
        // another's), so once the way is the window's own the lock shows a host; read the other way round, a round
        // between the two failed a Cancel kept for that host
        let via = own.as_ref().map_or(Via::Endpoint, |o| o.via());
        let host = held(&dir);
        let open = host && jobs.iter().any(|j| !j.over());
        let mut live = None;
        if via == Via::Wait {
            // the endpoint is this window's own socket, which nobody reads before its host serves: nothing is written
            // there, a cancel waits for the window's own connection
            (conn, lerr) = (None, None)
        } else if host && (open && look.load(Relaxed) || !asked.is_empty()) {
            // the window's hosting began or ended: the host is reached the other way
            if conn.as_ref().is_some_and(|c| c.via != via) {
                (conn, lerr) = (None, None)
            }
            if conn.is_none() {
                let c = match (via, &own) {
                    (Via::Own, Some(o)) => Conn::own(o.as_ref()),
                    _ => (ep.clone()).and_then(|p| p.map_or(Ok(None), |p| Conn::open(&p))),
                };
                match c {
                    Ok(c) => conn = c,
                    Err(e) => lerr = Some(e),
                }
            }
            // a cancel goes over a connection that answered: one into the backlog of a host that does not serve yet (a
            // headless one waiting for the kept files) would fail here and still run once it serves
            if !asked.is_empty() && conn.as_ref().is_some_and(|c| c.n == 0) {
                list(&mut conn, &mut live, &mut lerr)
            }
            for h in asked.drain(..) {
                let r = conn
                    .as_mut()
                    .map(|c| c.call("job_cancel", json!({ "job": h })));
                kerr = match r {
                    Some(Ok(_)) => None,
                    Some(Err((e, gone))) => {
                        if gone {
                            conn = None
                        }
                        Some(tr!("Cancel {job}: {e}", job = h, e))
                    }
                    None => Some(tr!("Cancel {job}: x5desk mcp does not answer", job = h)),
                };
            }
            list(&mut conn, &mut live, &mut lerr)
        } else {
            // let go of the host while nothing of it is shown
            (conn, lerr) = (None, None);
            if let Some(h) = asked.drain(..).next_back() {
                kerr = Some(tr!("Cancel {job}: x5desk mcp does not run", job = h))
            }
        }
        let v = merge(jobs.clone(), host, live.as_ref(), &mut seen, Instant::now());
        let n = Snap {
            jobs: v,
            read: true,
            host,
            live: live.is_some(),
            off: cam::camera::clock().2 as i64,
            err: ferr.clone().or(kerr.clone()).or(lerr.clone()),
        };
        let mut g = snap.lock().unwrap();
        if (&g.jobs, g.read, g.host, g.live, &g.err) != (&n.jobs, n.read, n.host, n.live, &n.err) {
            *g = n;
            ctx.request_repaint();
        }
        drop(g);
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(h) => asked.push(h),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// The agents' jobs for Activity: the worker's snapshot, what the window asked of it.
pub struct Agents {
    pub(super) snap: Arc<Mutex<Snap>>,
    /// the handles to cancel, to the worker; none: no agents' jobs are read
    tx: Option<mpsc::Sender<String>>,
    /// Activity shows: the host's reading is wanted
    pub look: Arc<AtomicBool>,
    /// where they write (the side panel)
    pub folder: Option<PathBuf>,
    /// the finished jobs Clear finished took off the list (the files are the host's: they stay there)
    hidden: HashSet<String>,
    /// this frame's rows: handle and file
    shown: Vec<(String, PathBuf)>,
    /// cancelled from here (the test hook waits for them to end)
    asked: Vec<String>,
    /// test hook: cancel each job running once the host's reading shows it, only while the file `gate` exists
    pub hook: bool,
    pub gate: Option<PathBuf>,
    /// test hook: the jobs as the worker read them last on stderr whenever they change (`arows`), as said last
    pub say: bool,
    said: String,
}

impl Agents {
    /// [`Agents::with`] as when this window hosts none.
    #[cfg(test)]
    pub fn new(
        ctx: &egui::Context,
        at: Option<(PathBuf, Option<PathBuf>)>,
        ep: Result<Option<PathBuf>, String>,
    ) -> Agents {
        Agents::with(ctx, at, ep, None)
    }

    /// The host's files in `dir` (with its agent folder `folder`; none: no agents' jobs), its endpoint `ep` (none:
    /// no host is reached; Err: why) and this window's own hosting `own` (none: it hosts none), over which its host is
    /// reached while it hosts.
    pub fn with(
        ctx: &egui::Context,
        at: Option<(PathBuf, Option<PathBuf>)>,
        ep: Result<Option<PathBuf>, String>,
        own: Option<Box<dyn Own>>,
    ) -> Agents {
        let (snap, look) = (
            Arc::new(Mutex::new(Snap::default())),
            Arc::new(AtomicBool::new(false)),
        );
        let folder = at.as_ref().and_then(|a| a.1.clone());
        let tx = at.map(|(dir, _)| {
            let (tx, rx) = mpsc::channel();
            let (s, l, c) = (snap.clone(), look.clone(), ctx.clone());
            thread::Builder::new()
                .name("agents".into())
                .spawn(move || work(dir, ep, own, s, l, rx, c))
                .expect("agents thread");
            tx
        });
        Agents {
            snap,
            tx,
            look,
            folder,
            hidden: HashSet::new(),
            shown: vec![],
            asked: vec![],
            hook: false,
            gate: None,
            say: false,
            said: String::new(),
        }
    }

    fn snap(&self) -> std::sync::MutexGuard<'_, Snap> {
        self.snap.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Their jobs running or waiting.
    pub fn busy(&self) -> usize {
        self.snap().jobs.iter().filter(|j| !j.over()).count()
    }

    pub fn err(&self) -> Option<String> {
        self.snap().err.clone()
    }

    /// Clear finished: the finished ones off the list, here only.
    pub fn clear(&mut self) {
        let s = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        self.hidden
            .extend(s.jobs.iter().filter(|j| j.over()).map(|j| j.h.clone()));
    }

    /// Asks the host to cancel job `h`.
    fn cancel(&mut self, h: &str) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(h.into());
            self.asked.push(h.into());
        }
    }

    /// Every frame: the test hooks: the jobs on stderr when they changed (whether a host holds its files, whether its
    /// reading came; each one's handle, state and progress), the cancel of each job that runs (while its file exists).
    pub fn tick(&mut self) {
        if self.say {
            let l = {
                let s = self.snap();
                let v: Vec<String> = (s.jobs.iter())
                    .map(|j| format!("{} {} {}/{}", j.h, j.st, j.done, j.total))
                    .collect();
                format!("host {} live {}: {}", s.host, s.live, v.join("; "))
            };
            if l != self.said {
                eprintln!("x5desk: activity: agents: {l}");
                self.said = l
            }
        }
        if !self.hook || self.gate.as_ref().is_some_and(|f| !f.exists()) {
            return;
        }
        let h = {
            let s = self.snap();
            let r =
                (s.jobs.iter()).find(|j| j.st == "running" && s.live && !self.asked.contains(&j.h));
            r.map(|j| j.h.clone())
        };
        if let Some(h) = h {
            eprintln!("x5desk: pressing Cancel on the agent's job {h}");
            self.cancel(&h)
        }
    }

    /// Nothing pending (test hook): the files read, the host's reading there while it is wanted, the hook's cancel
    /// asked and its job ended.
    pub fn idle(&self) -> bool {
        let s = self.snap();
        let open = s.host && s.jobs.iter().any(|j| !j.over());
        let ended = |h: &String| s.jobs.iter().any(|j| j.h == *h && j.over());
        self.tx.is_none()
            || s.read
                && (!open || !self.look.load(Relaxed) || s.live)
                && (!self.hook || !self.asked.is_empty() && self.asked.iter().all(ended))
    }

    /// The jobs as Activity's rows, oldest first: the unfinished ones and those finished today (the host keeps the
    /// older ones), not those Clear finished took off.
    pub fn rows(&mut self) -> Vec<Row> {
        let s = self.snap.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let today = day(SystemTime::now(), s.off);
        let end = |j: &Job| j.at + Duration::from_secs_f64(j.secs.max(0.0));
        let mut v = vec![];
        self.shown.clear();
        // per lane, the job before the next waiting one
        let mut last: [Option<&Job>; 3] = [None; 3];
        for j in &s.jobs {
            if j.over() && (self.hidden.contains(&j.h) || day(end(j), s.off) < today) {
                continue;
            }
            let before = last[j.lane() as usize].filter(|_| j.st == "queued");
            if !j.over() {
                last[j.lane() as usize] = Some(j)
            }
            v.push(agent(j, self.shown.len(), before, s.host, s.err.as_deref()));
            self.shown.push((j.h.clone(), j.dst.clone()));
        }
        v
    }

    /// Does `a` to the row `i` of this frame's: returns a file to open in the Library.
    pub fn act(&mut self, i: usize, a: Act) -> Result<Option<PathBuf>, String> {
        let Some((h, p)) = self.shown.get(i).cloned() else {
            return Ok(None);
        };
        match a {
            Act::Cancel | Act::Stop => self.cancel(&h),
            Act::Show => crate::export::reveal(&p)?,
            Act::Open => return Ok(Some(p)),
            _ => {}
        }
        Ok(None)
    }
}

/// Job `j`'s row (`i`: its place in this frame's list); `before`: the one it waits for in its lane; `host`: its host
/// runs (Cancel reaches it); `err`: why the host has no reading.
pub fn agent(j: &Job, i: usize, before: Option<&Job>, host: bool, err: Option<&str>) -> Row {
    let name = j
        .dst
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into());
    let folder = (j.dst.parent().and_then(|d| d.file_name()))
        .map_or(String::new(), |n| n.to_string_lossy().into());
    let folder = tr!("{name} folder", name = folder);
    let (name, sub) = match &j.what {
        What::Dl(n) => {
            let files = trn!(*n, "{n} file", "{n} files", n = *n);
            let name = name.rsplit_once('.').map_or(name.clone(), |s| s.0.into());
            (
                name,
                tr!("Download for an agent · {files} → {folder}", files, folder),
            )
        }
        What::Export(f) => (
            name,
            tr!(
                "Export for an agent · {format} → {folder}",
                format = f,
                folder
            ),
        ),
        What::Still(src, at, _) => {
            let at = format!(
                "{}.{:02}",
                mmss(*at),
                ((at.fract() * 100.0).round() as u64).min(99)
            );
            (
                name,
                tr!(
                    "Still for an agent · {src} at {at} → {folder}",
                    src = short(src),
                    at,
                    folder
                ),
            )
        }
    };
    let dl = matches!(j.what, What::Dl(_));
    let f = (j.total > 0).then(|| j.done as f32 / j.total as f32);
    let (mut bar, mut bad, mut acts) = (None, false, vec![]);
    let (s1, s2) = match j.st {
        "running" => {
            (bar, acts) = (f.or(Some(0.0)), vec![Act::Cancel]);
            let s1 = match (dl, j.done) {
                (_, 0) => t("Starting").into(),
                (true, _) => tr!("{done} of {total}", done = mb(j.done), total = mb(j.total)),
                (false, _) => tr!("{k} of {n} frames", k = j.done, n = j.total),
            };
            let left = |r: f64| mmss(j.total.saturating_sub(j.done) as f64 / r);
            let s2 = match (j.rate, dl) {
                (Some(r), true) => tr!(
                    "{rate} MB/s · about {eta} left",
                    rate = format_args!("{:.1}", r / 1e6),
                    eta = left(r)
                ),
                (Some(r), false) => tr!(
                    "{fps} frames/s · {eta} left",
                    fps = format_args!("{r:.1}"),
                    eta = left(r)
                ),
                _ => String::new(),
            };
            (s1, s2)
        }
        "queued" => {
            if host {
                acts = vec![Act::Cancel]
            }
            let s2 = match (&j.note, before) {
                (Some(n), _) if n.contains("camera_connect") => t("waiting for the camera").into(),
                (Some(n), _) if n.contains("records") => t("held while the camera records").into(),
                (_, Some(b)) => tr!(
                    "after {b}",
                    b = short(&b.dst.file_name().unwrap_or_default().to_string_lossy())
                ),
                _ => err.map_or(t("next").into(), str::to_string),
            };
            (t("Queued").into(), s2)
        }
        "done" => {
            acts = match j.what {
                What::Still(..) => vec![Act::Show],
                _ => vec![Act::Show, Act::Open],
            };
            let s1 = match j.secs {
                s if s > 0.0 => tr!("Done in {t}", t = mmss(s)),
                _ => t("Done").into(),
            };
            let s2 = match &j.what {
                What::Still(_, _, [w, h]) => tr!("{w} × {h} JPEG", w, h),
                _ if j.bytes > 0 => mb(j.bytes),
                _ => String::new(),
            };
            (s1, s2)
        }
        "failed" => {
            bad = true;
            bar = f.filter(|_| dl);
            (t("Failed").into(), j.err.clone())
        }
        "stopped" => (
            t("Stopped").into(),
            t("its server ended; the next one goes on with it").into(),
        ),
        _ => (t("Canceled").into(), j.err.clone()),
    };
    let why = (!j.err.is_empty()).then(|| j.err.clone());
    Row {
        kind: Kind::Agent,
        i,
        grp: match j.st {
            "running" => 0,
            "queued" => 1,
            _ => 2,
        },
        icon: AGENT,
        name,
        tip: j.dst.display().to_string(),
        sub,
        bar,
        s1,
        s2,
        why,
        bad,
        acts,
    }
}

//! The per-user endpoint between x5desk processes: the first `x5desk mcp` binds it and hosts, later ones connect to
//! it and proxy (`front`). Unix: a socket in an owner-only dir (Linux `$XDG_RUNTIME_DIR/x5desk/mcp.sock`, without it
//! `<cache>/x5desk/mcp.sock`; macOS `<config>/x5desk/mcp.sock`; a path too long for `sun_path`
//! `/tmp/x5desk-<uid>/mcp.sock`). The election is serialised by an `flock` on `<socket>.lock`: connect, else remove a
//! stale socket and bind. A client connects only to a socket file of its own user and checks the peer too; a host
//! closes connections of other users. The window connects without electing (`client`, unix), and takes the endpoint
//! over from a headless host (`take`, unix: the host asked to yield under the lock). A host's socket goes when it does,
//! under the lock and only if it is still its.
//! Windows: `\\.\pipe\x5desk-mcp-<user SID>`, the first instance made exclusively (`first_pipe_instance`, so the
//! election needs no lock), local clients only, a DACL of the current user alone, and the client checking that the
//! server process runs as its user. `X5DESK_MCP_ENDPOINT` names another endpoint (tests); `--sim` and `X5DESK_TEST`
//! use none without it.

use std::{io, path::PathBuf};
use tokio::io::{AsyncRead, AsyncWrite};

/// The method x5desk's window asks a host to yield the endpoint with (`take`, unix): a host's own connections
/// only, never a client's through a front (it answers -32601 itself).
pub const YIELD: &str = "x5desk/yield";

/// The method x5desk's window asks a host what it is with (`seen`, unix): its kind and whether it holds the camera,
/// nothing yielded; a host's own connections only, as [`YIELD`].
pub const LOOK: &str = "x5desk/look";

/// What a host attached to x5desk's window answers a yield ([`YIELD`]): it refuses.
pub const WINDOW: &str = "x5desk's window already hosts";

/// What another window's yield gets while a host waits for one window (or yields to it).
pub const ANOTHER: &str = "another window is taking over";

/// A connection's read half.
pub type Read = Box<dyn AsyncRead + Send + Unpin>;

/// A connection's write half.
pub type Write = Box<dyn AsyncWrite + Send + Unpin>;

/// What an election made of this process.
pub enum Role {
    /// it bound the endpoint: it hosts and serves the connections the listener accepts
    Host(Listener),
    /// another process hosts: a connection to it
    Proxy(Read, Write),
}

/// The endpoint to use: `X5DESK_MCP_ENDPOINT` if set, else none for tests (`--sim`, `X5DESK_TEST`), else the
/// user's (its dir made owner-only). An error when there is no home to put it in or its dir is not the user's.
pub fn path(test: bool) -> io::Result<Option<PathBuf>> {
    if let Some(p) = std::env::var_os("X5DESK_MCP_ENDPOINT").filter(|p| !p.is_empty()) {
        return Ok(Some(p.into()));
    }
    if test {
        return Ok(None);
    }
    default().map(Some)
}

#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use win::*;

#[cfg(unix)]
mod unix {
    use super::{Read, Role, Write};
    use std::{
        fs::{File, OpenOptions, TryLockError},
        io,
        os::unix::{
            fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net,
        },
        path::{Path, PathBuf},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering::Relaxed},
        },
        time::{Duration, Instant},
    };
    use tokio::net::{UnixListener, UnixStream};

    /// `sun_path`'s size: a socket path has fewer bytes (std wants room for the NUL).
    #[cfg(target_os = "linux")]
    pub const SUN: usize = 108;
    /// `sun_path`'s size: a socket path has fewer bytes (std wants room for the NUL).
    #[cfg(not(target_os = "linux"))]
    pub const SUN: usize = 104;

    fn euid() -> u32 {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() }
    }

    fn denied(s: String) -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, s)
    }

    /// `p` if it fits `sun_path`, else `/tmp/x5desk-<uid>/mcp.sock`.
    pub fn fit(p: PathBuf, uid: u32) -> PathBuf {
        match p.as_os_str().len() < SUN {
            true => p,
            false => PathBuf::from(format!("/tmp/x5desk-{uid}/mcp.sock")),
        }
    }

    /// The user's socket, its dir made: owner-only (`cam::dirs::private`), or in `/tmp` one of the user's that no
    /// other can write to (`cam::dirs::mine`).
    pub(super) fn default() -> io::Result<PathBuf> {
        let base = match cfg!(target_os = "macos") {
            true => cam::dirs::xdg("XDG_CONFIG_HOME", ".config"),
            false => (std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))
                .filter(|d| d.is_absolute())
                .or_else(|| cam::dirs::xdg("XDG_CACHE_HOME", ".cache")),
        };
        let d = base
            .ok_or_else(|| io::Error::other("no home for the endpoint (HOME not set)"))?
            .join("x5desk");
        let p = fit(d.join("mcp.sock"), euid());
        match p.starts_with(&d) {
            true => cam::dirs::private(&d)?,
            false => {
                let t = p.parent().unwrap().to_path_buf();
                cam::dirs::mine(t.clone()).ok_or_else(|| {
                    denied(format!("{}: not a dir of this user's alone", t.display()))
                })?;
            }
        }
        Ok(p)
    }

    /// The election's lock, `<socket>.lock`, held while the file lives.
    fn lock(sock: &Path, wait: bool) -> io::Result<Option<File>> {
        let mut p = sock.as_os_str().to_owned();
        p.push(".lock");
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&p)?;
        if !wait {
            return match f.try_lock() {
                Ok(()) => Ok(Some(f)),
                Err(TryLockError::WouldBlock) => Ok(None),
                Err(TryLockError::Error(e)) => Err(e),
            };
        }
        loop {
            match f.lock() {
                Ok(()) => return Ok(Some(f)),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    enum Got {
        Host(net::UnixListener, (u64, u64)),
        Proxy(net::UnixStream),
    }

    /// What is at the socket's path, looked at under the lock: a host (a connection to it), or nobody.
    enum At {
        Live(net::UnixStream),
        Free,
    }

    /// Under the lock: a socket of this user's connected to, else a stale one (nobody listens) removed.
    fn look(p: &Path) -> io::Result<At> {
        match std::fs::symlink_metadata(p) {
            Ok(m) if !m.file_type().is_socket() || m.uid() != euid() => Err(denied(format!(
                "{}: not a socket of this user's (owner uid {})",
                p.display(),
                m.uid()
            ))),
            Ok(_) => match net::UnixStream::connect(p) {
                Ok(s) => Ok(At::Live(s)),
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(p)?;
                    Ok(At::Free)
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(At::Free),
                Err(e) => Err(e),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(At::Free),
            Err(e) => Err(e),
        }
    }

    /// Under the lock, nobody at `p`: bound (0600), with the socket file's device and inode.
    fn bind(p: &Path) -> io::Result<(net::UnixListener, (u64, u64))> {
        let l = net::UnixListener::bind(p)?;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600))?;
        let m = std::fs::symlink_metadata(p)?;
        Ok((l, (m.dev(), m.ino())))
    }

    /// Under the lock: connect to a socket of this user's, else remove a stale one (nobody listens) and bind.
    fn elect_now(p: &Path) -> io::Result<Got> {
        let _l = lock(p, true)?;
        match look(p)? {
            At::Live(s) => Ok(Got::Proxy(s)),
            At::Free => bind(p).map(|(l, id)| Got::Host(l, id)),
        }
    }

    /// A bound socket as the host's listener (inside a tokio runtime: it registers there).
    fn listener(l: net::UnixListener, p: &Path, id: (u64, u64)) -> io::Result<Listener> {
        l.set_nonblocking(true)?;
        Ok(Listener {
            l: Some(UnixListener::from_std(l)?),
            path: p.to_path_buf(),
            id,
        })
    }

    /// Hosts at `p` or connects to its host (the flock blocks: off the runtime's threads).
    pub async fn elect(p: &Path) -> io::Result<Role> {
        let q = p.to_path_buf();
        let g = tokio::task::spawn_blocking(move || elect_now(&q))
            .await
            .map_err(io::Error::other)??;
        match g {
            Got::Proxy(s) => {
                s.set_nonblocking(true)?;
                let s = UnixStream::from_std(s)?;
                let u = s.peer_cred()?.uid();
                if u != euid() {
                    return Err(denied(format!("{}: its host runs as uid {u}", p.display())));
                }
                let (r, w) = s.into_split();
                Ok(Role::Proxy(Box::new(r), Box::new(w)))
            }
            Got::Host(l, id) => Ok(Role::Host(listener(l, p, id)?)),
        }
    }

    /// How long x5desk's window holds the election's lock while it waits for a host's answer to its yield: then it lets
    /// go (fronts and new `x5desk mcp` starts elect meanwhile, not stalled toward their clients' startup timeouts) and
    /// takes it again for what follows, the socket looked at again before it binds.
    #[cfg(not(test))]
    pub const HOLD: Duration = Duration::from_secs(5);
    #[cfg(test)]
    pub const HOLD: Duration = Duration::from_secs(1);

    /// How long a host has to answer a yield: more than a host that starts needs for the kept files (`HANDOVER`).
    #[cfg(not(test))]
    pub const ANSWER: Duration = Duration::from_secs(20);
    #[cfg(test)]
    pub const ANSWER: Duration = Duration::from_secs(3);

    /// How long a host that yields has to close its listener (its camera writes waited for, 10 s at most, and with
    /// `force` its recording stopped, 5.5 s at most), the window holding the lock meanwhile: its proxies elect again
    /// at once, and must find the window.
    #[cfg(not(test))]
    pub const POLL: Duration = Duration::from_secs(20);
    #[cfg(test)]
    pub const POLL: Duration = Duration::from_secs(3);

    /// Hosts a takeover asks before it gives up ([`Take::Dropped`]): one that closes the connection without an answer
    /// while its socket still takes connections, one elected in its place while the lock was let go.
    const TRIES: usize = 3;

    /// How long a host's socket may still take connections once its connection to the window ended (its listener goes
    /// with its connections): one still there then is another host, or one that does not answer.
    const SETTLE: Duration = Duration::from_secs(1);

    /// How long the window waits before it takes the election's lock again once it let go of it at [`HOLD`]: an
    /// elector that waited for it gets it first.
    const GAP: Duration = Duration::from_millis(50);

    /// What x5desk's window asks a host in its yield ([`take`]).
    #[derive(Clone, Debug)]
    pub struct Ask {
        /// take over now: the host's renders cancelled ("x5desk's window took over"), its recording stopped
        pub force: bool,
        /// the window wants the camera (its auto-connect on, the camera plugged in for the app): a busy host lends it
        pub want_camera: bool,
        /// the window's own: a busy host's wait (its lease) belongs to the first asker's
        pub token: String,
        /// set: the takeover is given up (the window ends), waits for the lock and for an answer too
        pub stop: Arc<AtomicBool>,
        /// set just before the bind (whether it fails or not): nobody reads the window's socket before its host
        /// serves, so its other threads write nothing there from then on (`window::Local::way`)
        pub bound: Option<Arc<AtomicBool>>,
    }

    /// What a busy host answered ([`Take::Busy`]).
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Busy {
        /// its unfinished renders: handle, kind (`still`, `export`), the share of frames made (0 to 1)
        pub renders: Vec<(String, String, f64)>,
        /// a recording it started: seconds since its start was asked, and until its timed stop
        pub recording: Option<(f64, Option<f64>)>,
        /// a delete of its runs on the camera; a timed recording's start is under way
        pub deleting: bool,
        pub timed: bool,
        /// it lent the window the camera (its session closed, camera calls refused until it yields or its wait
        /// lapses); else it keeps it
        pub lent: bool,
        /// ask again after this, or the host's wait lapses
        pub retry: Duration,
    }

    /// What came of a takeover ([`take`]).
    pub enum Take {
        /// the endpoint is the window's: nobody hosted (a stale socket removed), or the host yielded; whether a host
        /// was there (one that yielded or dropped, or a stale socket): its USB claim may outlast it a moment
        Bound(Listener, bool),
        /// the host stays: x5desk's window hosts, or another window is taking over
        Refused { why: String },
        /// the host finishes its jobs first; the window asks again after `retry`
        Busy(Busy),
        /// an older x5desk mcp hosts, without the yield (METHOD_NOT_FOUND)
        Old,
        /// the host did not answer within [`ANSWER`], or (`yielded`) did not end within [`POLL`] once it answered that
        /// it yields
        Silent { yielded: bool },
        /// hosts closed the connection without an answer while their socket still took connections (or another was
        /// found in a yielding one's place), [`TRIES`] times
        Dropped,
        /// the takeover failed (the socket, a host of another user, the bind) or was given up ([`Ask::stop`])
        Failed(io::Error),
    }

    impl std::fmt::Debug for Take {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Take::Bound(l, after) => write!(f, "Bound({}, after: {after})", l.path.display()),
                Take::Refused { why } => write!(f, "Refused({why})"),
                Take::Busy(b) => write!(f, "{b:?}"),
                Take::Old => write!(f, "Old"),
                Take::Silent { yielded } => write!(f, "Silent(yielded: {yielded})"),
                Take::Dropped => write!(f, "Dropped"),
                Take::Failed(e) => write!(f, "Failed({e})"),
            }
        }
    }

    /// The election's lock as [`take`] holds it: let go once held for [`HOLD`] while a host's answer is waited for,
    /// whichever host it asks, and taken again no sooner than [`GAP`] after; a wait for it ends once `stop` is set.
    struct Lock<'a> {
        p: &'a Path,
        stop: &'a AtomicBool,
        /// [`Ask::bound`]
        bound: Option<&'a AtomicBool>,
        /// held, since then
        f: Option<(File, Instant)>,
        /// let go of at `HOLD` then
        gone: Option<Instant>,
    }

    impl Lock<'_> {
        /// Held (waited for every 20 ms): false once `stop` is set.
        fn get(&mut self) -> io::Result<bool> {
            if self.f.is_some() {
                return Ok(true);
            }
            let after = self.gone.map_or(Instant::now(), |t| t + GAP);
            loop {
                if self.stop.load(Relaxed) {
                    return Ok(false);
                }
                if Instant::now() >= after
                    && let Some(f) = lock(self.p, false)?
                {
                    self.f = Some((f, Instant::now()));
                    return Ok(true);
                }
                std::thread::sleep(Duration::from_millis(20))
            }
        }

        /// Let go of once held for [`HOLD`].
        fn hold(&mut self) {
            if self.f.as_ref().is_some_and(|(_, t)| t.elapsed() >= HOLD) {
                self.f = None;
                self.gone = Some(Instant::now());
            }
        }
    }

    /// The yield ([`request`]).
    fn yield_line(a: &Ask) -> Vec<u8> {
        let p =
            serde_json::json!({ "force": a.force, "want_camera": a.want_camera, "token": a.token });
        request(super::YIELD, p)
    }

    /// Request `method` with `params` (an object): a 2026-07-28 request, id 1, its `_meta` as the window's Activity
    /// sends one (no handshake).
    fn request(method: &str, mut params: serde_json::Value) -> Vec<u8> {
        params["_meta"] = serde_json::json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": {
                "name": "x5desk window", "version": env!("CARGO_PKG_VERSION"),
            },
        });
        let m =
            serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let mut b = serde_json::to_vec(&m).unwrap_or_default();
        b.push(b'\n');
        b
    }

    /// What a host did with the yield.
    enum Heard {
        /// its answer's `result`, or its error's code and message
        Answer(serde_json::Value),
        Error(i64, String),
        /// the connection ended (closed, reset)
        Eof,
        /// nothing within the wait
        Silent,
        Stopped,
        Io(io::Error),
    }

    /// Reads `s` until the answer to the yield (id 1), the connection's end, `wait` from now, or the stop; the lock
    /// `l`, if given, let go of once held for [`HOLD`].
    fn hear(
        s: &net::UnixStream,
        wait: Duration,
        mut l: Option<&mut Lock>,
        stop: &AtomicBool,
    ) -> Heard {
        use std::io::Read;
        let (mut ls, mut b) = (crate::front::Lines::default(), [0u8; 4096]);
        if let Err(e) = s.set_read_timeout(Some(Duration::from_millis(100))) {
            return Heard::Io(e);
        }
        let sent = Instant::now();
        loop {
            if stop.load(Relaxed) {
                return Heard::Stopped;
            }
            if let Some(l) = &mut l {
                l.hold()
            }
            if sent.elapsed() >= wait {
                return Heard::Silent;
            }
            match (&*s).read(&mut b) {
                Ok(0) => return Heard::Eof,
                Ok(n) => {
                    for x in ls.push(&b[..n]) {
                        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&x) else {
                            continue;
                        };
                        if v["id"] != 1 {
                            continue;
                        }
                        return match v.get("error") {
                            Some(e) => Heard::Error(
                                e["code"].as_i64().unwrap_or(0),
                                e["message"].as_str().unwrap_or("").into(),
                            ),
                            None => Heard::Answer(v["result"].clone()),
                        };
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
                    ) =>
                {
                    return Heard::Eof;
                }
                Err(e) => return Heard::Io(e),
            }
        }
    }

    /// A busy answer read.
    fn busy(v: &serde_json::Value) -> Busy {
        let text = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
        let renders = (v["renders"].as_array().into_iter().flatten())
            .map(|r| {
                let p = r["progress"].as_f64().unwrap_or(0.0);
                (text(&r["job"]), text(&r["kind"]), p)
            })
            .collect();
        let rec = &v["recording"];
        Busy {
            renders,
            recording: rec.is_object().then(|| {
                (
                    rec["since_s"].as_f64().unwrap_or(0.0),
                    rec["until_s"].as_f64(),
                )
            }),
            deleting: v["deleting"] == true,
            timed: v["timed"] == true,
            lent: v["camera"] == "lent",
            retry: Duration::from_secs_f64(v["retry_s"].as_f64().unwrap_or(5.0).clamp(0.1, 60.0)),
        }
    }

    /// Under the lock `l`, nobody at `p`: bound as the host's listener (said first, [`Ask::bound`]), then `l` let go
    /// of; `after` a host there.
    fn bound(p: &Path, l: &mut Lock, after: bool) -> Take {
        let r = match tokio::runtime::Handle::try_current() {
            Ok(_) => {
                if let Some(b) = l.bound {
                    b.store(true, Relaxed)
                }
                bind(p).and_then(|(s, id)| listener(s, p, id))
            }
            Err(_) => Err(io::Error::other(
                "endpoint::take needs a tokio runtime's thread",
            )),
        };
        l.f = None;
        match r {
            Ok(x) => Take::Bound(x, after),
            Err(e) => Take::Failed(e),
        }
    }

    fn stopped() -> Take {
        Take::Failed(io::Error::new(
            io::ErrorKind::Interrupted,
            "the takeover was given up",
        ))
    }

    /// A host's connection to the window ended: under the lock, its socket looked at every 50 ms until `by`, bound
    /// once nobody listens; none while it still takes connections then (another host, or one that does not answer:
    /// asked in turn, the lock kept).
    fn settle(p: &Path, l: &mut Lock, by: Instant) -> Option<Take> {
        match l.get() {
            Ok(true) => {}
            Ok(false) => return Some(stopped()),
            Err(e) => return Some(Take::Failed(e)),
        }
        loop {
            if l.stop.load(Relaxed) {
                return Some(stopped());
            }
            match look(p) {
                Ok(At::Free) => return Some(bound(p, l, true)),
                Ok(At::Live(_)) if Instant::now() < by => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                Ok(At::Live(_)) => return None,
                Err(e) => return Some(Take::Failed(e)),
            }
        }
    }

    /// x5desk's window takes the endpoint at `p` over (blocking: on a runtime's blocking thread, which the listener
    /// registers with). Under the election's lock: nobody there (a stale socket removed), it binds as `elect` does;
    /// a host of this user's is asked to yield (`x5desk/yield`, [`Ask`]), its answer read within [`ANSWER`], the lock
    /// let go once held for [`HOLD`] and taken again for what follows. The host refuses (the window hosts, another
    /// window waits), is busy (its jobs first, perhaps the camera lent), is older (METHOD_NOT_FOUND), or yields: then,
    /// under the lock, its connection's end is waited for (within [`POLL`]). Once a host's connection ended, with an
    /// answer or without (a stale host), its socket is polled every 50 ms until it refuses connections (within
    /// [`SETTLE`]) and the endpoint bound; one that still takes them then (another host, elected while the lock was
    /// let go, or one that drops the yield) is asked in turn, [`TRIES`] hosts at most.
    pub fn take(p: &Path, ask: &Ask) -> Take {
        let mut l = Lock {
            p,
            stop: &ask.stop,
            bound: ask.bound.as_deref(),
            f: None,
            gone: None,
        };
        // a host met, or a stale socket's file found
        let mut met = false;
        for _ in 0..TRIES {
            match l.get() {
                Ok(true) => {}
                Ok(false) => return stopped(),
                Err(e) => return Take::Failed(e),
            }
            met |= std::fs::symlink_metadata(p).is_ok();
            let s = match look(p) {
                Ok(At::Free) => return bound(p, &mut l, met),
                Ok(At::Live(s)) => s,
                Err(e) => return Take::Failed(e),
            };
            match peer(&s) {
                Ok(u) if u == euid() => {}
                Ok(u) => {
                    return Take::Failed(denied(format!(
                        "{}: its host runs as uid {u}",
                        p.display()
                    )));
                }
                Err(e) => return Take::Failed(e),
            }
            let w = s.set_write_timeout(Some(Duration::from_secs(2)));
            if let Err(e) = w.and_then(|_| std::io::Write::write_all(&mut &s, &yield_line(ask))) {
                if !matches!(
                    e.kind(),
                    io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                ) {
                    return Take::Failed(e);
                }
                // gone meanwhile: its socket looked at again
                drop(s);
                match settle(p, &mut l, Instant::now() + SETTLE) {
                    Some(t) => return t,
                    None => continue,
                }
            }
            let v = match hear(&s, ANSWER, Some(&mut l), &ask.stop) {
                Heard::Answer(v) => v,
                Heard::Error(-32601, _) => return Take::Old,
                Heard::Error(c, m) => {
                    return Take::Failed(io::Error::other(format!(
                        "{}: its host refused the yield ({c}): {m}",
                        p.display()
                    )));
                }
                // no answer and the connection closed (a host whose start failed after it bound): stale once its
                // socket refuses connections
                Heard::Eof => {
                    drop(s);
                    match settle(p, &mut l, Instant::now() + SETTLE) {
                        Some(t) => return t,
                        None => continue,
                    }
                }
                Heard::Silent => return Take::Silent { yielded: false },
                Heard::Stopped => return stopped(),
                Heard::Io(e) => return Take::Failed(e),
            };
            match v["state"].as_str() {
                Some("refused") => {
                    let why = v["why"].as_str().unwrap_or("refused").to_string();
                    return Take::Refused { why };
                }
                Some("busy") => return Take::Busy(busy(&v)),
                Some("yielding") => {}
                _ => {
                    return Take::Failed(io::Error::other(format!(
                        "{}: its host answered the yield with {v}",
                        p.display()
                    )));
                }
            }
            // the host ends once its camera writes are done: under the lock until the endpoint is bound, so its
            // proxies, electing again at once, find this window
            match l.get() {
                Ok(true) => {}
                Ok(false) => return stopped(),
                Err(e) => return Take::Failed(e),
            }
            let end = Instant::now() + POLL;
            match hear(&s, POLL, None, &ask.stop) {
                Heard::Silent => return Take::Silent { yielded: true },
                Heard::Stopped => return stopped(),
                _ => {}
            }
            drop(s);
            if let Some(t) = settle(p, &mut l, end.min(Instant::now() + SETTLE)) {
                return t;
            }
        }
        Take::Dropped
    }

    /// A connection to the host at `p` that never elects (the window reads and cancels agents' jobs through it): none
    /// when nobody hosts there; the socket file and the peer must be this user's, as for a proxy.
    pub fn client(p: &Path) -> io::Result<Option<net::UnixStream>> {
        match std::fs::symlink_metadata(p) {
            Ok(m) if !m.file_type().is_socket() || m.uid() != euid() => {
                return Err(denied(format!(
                    "{}: not a socket of this user's",
                    p.display()
                )));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
        let s = match net::UnixStream::connect(p) {
            Ok(s) => s,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                ) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        match peer(&s)? {
            u if u == euid() => Ok(Some(s)),
            u => Err(denied(format!("{}: its host runs as uid {u}", p.display()))),
        }
    }

    /// What hosts at an endpoint ([`seen`]).
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Seen {
        /// nobody: no socket, or nobody listens
        Nobody,
        /// a host: x5desk's window's, or a headless one; whether it holds the camera (a session, or one opening)
        Host { window: bool, camera: bool },
        /// a host that does not say: an older x5desk mcp (METHOD_NOT_FOUND), one that closes the connection
        Unknown,
        /// a host that did not answer within [`SEEN`]: a slow one (a busy machine) says later; not one that cannot
        /// say, which a yield would make let go of a camera it may not hold
        Silent,
    }

    /// How long [`seen`] waits for a host's answer.
    pub const SEEN: Duration = Duration::from_secs(2);

    /// What hosts at `p` (blocking; no election, as [`client`]): asked with [`super::LOOK`], which yields nothing.
    pub fn seen(p: &Path, stop: &AtomicBool) -> io::Result<Seen> {
        let Some(s) = client(p)? else {
            return Ok(Seen::Nobody);
        };
        let w = s.set_write_timeout(Some(Duration::from_secs(2)));
        let l = request(super::LOOK, serde_json::json!({}));
        if w.and_then(|_| std::io::Write::write_all(&mut &s, &l))
            .is_err()
        {
            return Ok(Seen::Unknown);
        }
        Ok(match hear(&s, SEEN, None, stop) {
            Heard::Answer(v) => Seen::Host {
                window: v["kind"] == "window",
                camera: v["camera"] == true,
            },
            Heard::Silent => Seen::Silent,
            _ => Seen::Unknown,
        })
    }

    /// The uid at the other end of `s` (Linux `SO_PEERCRED`, elsewhere `getpeereid`).
    fn peer(s: &net::UnixStream) -> io::Result<u32> {
        use std::os::fd::AsRawFd;
        #[cfg(target_os = "linux")]
        {
            // SAFETY: a zeroed ucred is a valid value; getsockopt writes at most `n` bytes into it, its size.
            let mut c: libc::ucred = unsafe { std::mem::zeroed() };
            let mut n = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            let r = unsafe {
                libc::getsockopt(
                    s.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_PEERCRED,
                    (&raw mut c).cast(),
                    &mut n,
                )
            };
            match r {
                0 => Ok(c.uid),
                _ => Err(io::Error::last_os_error()),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let (mut u, mut g) = (0, 0);
            // SAFETY: getpeereid only writes the two ids it is given.
            match unsafe { libc::getpeereid(s.as_raw_fd(), &mut u, &mut g) } {
                0 => Ok(u),
                _ => Err(io::Error::last_os_error()),
            }
        }
    }

    /// The bound endpoint.
    pub struct Listener {
        l: Option<UnixListener>,
        path: PathBuf,
        /// the socket file's device and inode
        id: (u64, u64),
    }

    impl Listener {
        /// The next connection; one of another user's is closed and an error.
        pub async fn accept(&mut self) -> io::Result<(Read, Write)> {
            let (s, _) = self.l.as_ref().unwrap().accept().await?;
            let u = s.peer_cred()?.uid();
            if u != euid() {
                return Err(denied(format!("refused a client of uid {u}")));
            }
            let (r, w) = s.into_split();
            Ok((Box::new(r), Box::new(w)))
        }

        /// Where it listens.
        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for Listener {
        /// Closes the socket, then removes its file if it is still this one: under the lock, not waiting for it (an
        /// election under way finds the socket stale and replaces it).
        fn drop(&mut self) {
            // in this crate's tests no child of another test's is between its fork and its exec meanwhile: it would
            // hold a copy of the listener, and of the election's lock if one was held then (`remote::FORKS`), and
            // leave the file behind where a test checks that it is gone
            #[cfg(test)]
            let _f = crate::remote::no_forks();
            drop(self.l.take());
            if let Ok(Some(_l)) = lock(&self.path, false)
                && std::fs::symlink_metadata(&self.path)
                    .is_ok_and(|m| (m.dev(), m.ino()) == self.id)
            {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A dir of a test's, removed when it drops (also when the test fails): in the temp dir, or `/tmp` when a
        /// socket there would not fit `sun_path`.
        struct Rm(PathBuf);

        impl Rm {
            fn new(name: &str) -> Rm {
                let n = format!("x5mcp-{name}-{}", std::process::id());
                let mut d = std::env::temp_dir().join(&n);
                if d.join("mcp.sock").as_os_str().len() >= SUN {
                    d = Path::new("/tmp").join(n)
                }
                let _ = std::fs::remove_dir_all(&d);
                std::fs::create_dir_all(&d).unwrap();
                Rm(d)
            }
        }

        impl Drop for Rm {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn fallback() {
            let short = PathBuf::from("/Users/a/Library/Application Support/x5desk/mcp.sock");
            assert_eq!(fit(short.clone(), 501), short);
            let at = |n: usize| PathBuf::from(format!("/{}", "d".repeat(n - 1)));
            assert_eq!(fit(at(SUN - 1), 501), at(SUN - 1), "fits with its NUL");
            for n in [SUN, 300] {
                assert_eq!(
                    fit(at(n), 501),
                    Path::new("/tmp/x5desk-501/mcp.sock"),
                    "{n}"
                );
            }
            assert!(fit(at(SUN), u32::MAX).as_os_str().len() < SUN);
        }

        /// The election on a temp path: host, then a proxy of it, the stale socket of a host gone replaced, a file
        /// that is not a socket refused, the socket removed when its host ends.
        #[tokio::test(flavor = "multi_thread")]
        async fn election() {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let d = Rm::new("ep");
            let p = d.0.join("mcp.sock");
            let Role::Host(mut l) = elect(&p).await.unwrap() else {
                panic!("first: host")
            };
            let m = std::fs::metadata(&p).unwrap();
            assert_eq!(m.permissions().mode() & 0o777, 0o600);
            let Role::Proxy(mut r, mut w) = elect(&p).await.unwrap() else {
                panic!("second: proxy")
            };
            let (mut hr, mut hw) = l.accept().await.unwrap();
            w.write_all(b"ping\n").await.unwrap();
            let mut b = [0; 5];
            hr.read_exact(&mut b).await.unwrap();
            assert_eq!(&b, b"ping\n");
            hw.write_all(b"pong\n").await.unwrap();
            r.read_exact(&mut b).await.unwrap();
            assert_eq!(&b, b"pong\n");
            // a host that died: its socket closed, the file left (closed with no child of another test's being
            // started, which would hold a copy for that moment: `remote::FORKS`)
            {
                let _f = crate::remote::no_forks();
                drop(l.l.take());
            }
            std::mem::forget(l);
            assert!(p.exists(), "a stale socket");
            let Role::Host(l) = elect(&p).await.unwrap() else {
                panic!("stale: host")
            };
            // with no child being started (its drop waits for those: `remote::FORKS`)
            drop(l);
            assert!(!p.exists(), "removed with its host");
            std::fs::write(&p, b"").unwrap();
            let e = elect(&p).await.err().unwrap();
            assert!(e.to_string().contains("not a socket"), "{e}");
        }

        /// A client that never elects: none without a socket or with a stale one (which it leaves), a connection to a
        /// host, a file that is not a socket refused.
        #[tokio::test(flavor = "multi_thread")]
        async fn client_only() {
            use std::io::Read;
            use tokio::io::AsyncWriteExt;
            let d = Rm::new("epc");
            let p = d.0.join("mcp.sock");
            assert!(client(&p).unwrap().is_none());
            let Role::Host(mut l) = elect(&p).await.unwrap() else {
                panic!("host")
            };
            let mut c = client(&p).unwrap().expect("a connection");
            let (_, mut hw) = l.accept().await.unwrap();
            hw.write_all(b"pong\n").await.unwrap();
            let mut b = [0; 5];
            c.read_exact(&mut b).unwrap();
            assert_eq!(&b, b"pong\n");
            // closed with no child being started (`remote::FORKS`)
            {
                let _f = crate::remote::no_forks();
                drop(l.l.take());
            }
            std::mem::forget(l);
            assert!(client(&p).unwrap().is_none(), "a stale socket");
            assert!(p.exists(), "left for the next election");
            std::fs::remove_file(&p).unwrap();
            std::fs::write(&p, b"").unwrap();
            let e = client(&p).err().unwrap();
            assert!(e.to_string().contains("not a socket"), "{e}");
        }

        /// In this crate's tests a listener's drop waits for the children being started (`remote::FORKS`): one between
        /// its fork and its exec holds a copy of the election's lock, taken then, and the drop would leave the file.
        #[tokio::test(flavor = "multi_thread")]
        async fn drop_waits_forks() {
            let d = Rm::new("epf");
            let p = d.0.join("mcp.sock");
            let Role::Host(l) = elect(&p).await.unwrap() else {
                panic!("host")
            };
            // a child being started: the hold of a spawn, and its copy of the lock
            let f = crate::remote::FORKS.read().unwrap();
            let copy = lock(&p, false).unwrap().expect("the lock free");
            let t = std::thread::spawn(move || drop(l));
            std::thread::sleep(Duration::from_millis(200));
            assert!(!t.is_finished(), "the drop waits for the child's exec");
            // its exec: the copy closed, the spawn returns
            drop(copy);
            drop(f);
            t.join().unwrap();
            assert!(!p.exists(), "removed with its host");
        }
    }
}

#[cfg(windows)]
mod win {
    //! Every unsafe call's contract is noted at the call. Handles from the system are wrapped in `OwnedHandle` (closed
    //! once) right away; buffers the system fills are sized by its first answer and aligned for the struct read.
    use super::{Read, Role, Write};
    use std::{
        ffi::{OsStr, OsString, c_void},
        io,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        path::{Path, PathBuf},
        time::Duration,
    };
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, HANDLE, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            EqualSid, GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
            TOKEN_USER, TokenUser,
        },
        System::{
            Pipes::GetNamedPipeServerProcessId,
            Threading::{
                GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };

    fn denied(s: String) -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, s)
    }

    /// A process's `TOKEN_USER`, in a buffer aligned for it (the SID it points to is in the same buffer).
    fn token_user(process: HANDLE) -> io::Result<Vec<u64>> {
        let mut t: HANDLE = std::ptr::null_mut();
        // SAFETY: `process` is a valid process handle (the pseudo handle or one opened with query rights); `t` is a
        // valid out pointer that receives a token handle we own.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut t) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `t` was just returned to us open and is closed only by this OwnedHandle.
        let t = unsafe { OwnedHandle::from_raw_handle(t) };
        let mut n = 0u32;
        // SAFETY: a size query: a null buffer of length 0, `n` a valid out pointer; it fails with the size in `n`.
        unsafe {
            GetTokenInformation(
                t.as_raw_handle(),
                TokenUser,
                std::ptr::null_mut(),
                0,
                &mut n,
            )
        };
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut b = vec![0u64; (n as usize).div_ceil(8)];
        // SAFETY: `b` has at least `n` writable bytes, aligned for TOKEN_USER (8); `n` a valid out pointer.
        if unsafe {
            GetTokenInformation(
                t.as_raw_handle(),
                TokenUser,
                b.as_mut_ptr().cast(),
                n,
                &mut n,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(b)
    }

    /// The SID inside a [`token_user`] buffer.
    fn sid(b: &[u64]) -> *mut c_void {
        // SAFETY: `b` holds a TOKEN_USER that GetTokenInformation wrote at its start, aligned for it.
        unsafe { (*(b.as_ptr() as *const TOKEN_USER)).User.Sid }
    }

    /// This process's user.
    fn me() -> io::Result<Vec<u64>> {
        // SAFETY: GetCurrentProcess returns a pseudo handle that needs no closing and is always valid.
        token_user(unsafe { GetCurrentProcess() })
    }

    /// This process's user's SID as text (`S-1-5-21-…`).
    fn sid_text() -> io::Result<String> {
        let u = me()?;
        let mut s: *mut u16 = std::ptr::null_mut();
        // SAFETY: the SID points into `u`, alive for the call; `s` receives a LocalAlloc'd string we free below.
        if unsafe { ConvertSidToStringSidW(sid(&u), &mut s) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `s` is a NUL-terminated UTF-16 string the call allocated; read up to the NUL, then freed once.
        let t = unsafe {
            let n = (0..).take_while(|&i| *s.add(i) != 0).count();
            let t = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
            LocalFree(s.cast());
            t
        };
        Ok(t)
    }

    /// `\\.\pipe\x5desk-mcp-<user SID>`.
    pub(super) fn default() -> io::Result<PathBuf> {
        Ok(PathBuf::from(format!(
            r"\\.\pipe\x5desk-mcp-{}",
            sid_text()?
        )))
    }

    /// A pipe instance at `name` that only this user may open, local clients only; `first`: fails if one exists.
    fn create(name: &OsStr, first: bool) -> io::Result<NamedPipeServer> {
        let sddl: Vec<u16> = OsString::from(format!("D:P(A;;GA;;;{})", sid_text()?))
            .encode_wide()
            .chain([0])
            .collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `sddl` is NUL-terminated UTF-16 alive for the call; `sd` receives a LocalAlloc'd descriptor freed
        // below; the size out pointer may be null.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        // SAFETY: `sa` is a valid SECURITY_ATTRIBUTES whose descriptor stays alive until after the call.
        let r = unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    name,
                    (&mut sa as *mut SECURITY_ATTRIBUTES).cast(),
                )
        };
        // SAFETY: `sd` was allocated by the conversion above and is not used after this.
        unsafe { LocalFree(sd) };
        r
    }

    /// Whether the process serving `c` runs as this user.
    fn ours(c: &NamedPipeClient) -> io::Result<bool> {
        let mut pid = 0u32;
        // SAFETY: `c` holds a connected pipe client handle for the call; `pid` is a valid out pointer.
        if unsafe { GetNamedPipeServerProcessId(c.as_raw_handle(), &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: no pointers; the handle returned, if any, is ours to close.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `h` was just opened for us and is closed only by this OwnedHandle.
        let h = unsafe { OwnedHandle::from_raw_handle(h) };
        let (them, us) = (token_user(h.as_raw_handle())?, me()?);
        // SAFETY: both SIDs point into buffers alive for the call.
        Ok(unsafe { EqualSid(sid(&them), sid(&us)) } != 0)
    }

    fn halves<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static>(
        s: S,
    ) -> (Read, Write) {
        let (r, w) = tokio::io::split(s);
        (Box::new(r), Box::new(w))
    }

    /// Hosts at `name` or connects to its host. The first instance is made exclusively, so of two starters one
    /// hosts and the other connects.
    pub async fn elect(name: &Path) -> io::Result<Role> {
        let n = name.as_os_str();
        for _ in 0..100 {
            match ClientOptions::new().open(n) {
                Ok(c) => {
                    if !ours(&c)? {
                        return Err(denied(format!(
                            "{}: its host runs as another user",
                            name.display()
                        )));
                    }
                    let (r, w) = halves(c);
                    return Ok(Role::Proxy(r, w));
                }
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => match create(n, true) {
                    Ok(s) => {
                        return Ok(Role::Host(Listener {
                            name: name.to_path_buf(),
                            next: s,
                        }));
                    }
                    // another starter made the first instance: connect to it
                    Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {}
                    Err(e) => return Err(e),
                },
                Err(e) => return Err(e),
            }
            tokio::time::sleep(Duration::from_millis(50)).await
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("{}: busy", name.display()),
        ))
    }

    /// The bound endpoint: the instance the next client connects to.
    pub struct Listener {
        name: PathBuf,
        next: NamedPipeServer,
    }

    impl Listener {
        /// The next connection (the pipe's DACL admits this user only).
        pub async fn accept(&mut self) -> io::Result<(Read, Write)> {
            self.next.connect().await?;
            // the next instance before this one is handed off, so a client always finds one
            let n = create(self.name.as_os_str(), false)?;
            Ok(halves(std::mem::replace(&mut self.next, n)))
        }

        /// Its pipe name.
        pub fn path(&self) -> &Path {
            &self.name
        }
    }
}

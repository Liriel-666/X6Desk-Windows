//! `--sim`: the host on cam's simulated X5 (`cam::sim`: link's simulated camera on a fake card, its real session,
//! framing and tunnel) instead of USB, and a fake mounted card, all under a temp dir of its own (agent folder, card,
//! log, the kept queue and jobs) that goes when the host does; tests across hosts give a dir that stays. Nothing of the
//! user's config, cache, videos or USB is touched. The scrub tests look for two secrets in everything a client receives
//! and in the log: [`MARKER`], which the host knows from its start (they pass it in arguments before a connect), and
//! the camera's access-point password [`AP`], which it learns only from the camera, as a real host does.
//!
//! Processes on one dir share one camera as on USB: a session takes an `flock` on `<dir>/usb.lock` ([`LOCK`]) and
//! holds it while it lives (the sessions of one [`Sim`] share it); a connect while another holds it is refused as a
//! claim another process holds is ("in use": `link::Error::in_use`). Each session opened, each refusal, each clock
//! the camera is given and each HTTP GET is a line in `<dir>/camera.log` ([`CAMLOG`]: `<pid> connected`, `<pid> in
//! use`, `<pid> clock`, `<pid> get <uri> <range start>`), which process tests read. With [`Opts::share`] (the
//! processes on one `mcp-sim-dir=<dir>`, x5desk's window's `msim=`) they share one fake card too: what sessions change
//! on it (files captured or deleted and their bytes, favourite flags, an AEB shot's groups, the capture state, modes,
//! settings and file numbers, the camera's clock) is kept in the dir ([`ALBUM`], each file's bytes under `album/` at
//! its camera path), read again at each connect once the session holds `usb.lock` and written after each request that
//! changed it, so only the session's holder writes (a late change of a capture state a lag sends, `Capt::lag`, waits
//! for the next request). Not shared: what tests set on the card (requests refused, muted or slow, troubled files,
//! thumbnails, the access point, the battery) and what it counts (its request log, HTTP opens). Without it the card is
//! the process's own, in memory, as before.

use cam::{
    camera::Connect,
    sim::{self, Card, Fake},
};
use link::{Camera, pb};
use prost::Message;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{File, OpenOptions, TryLockError},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

/// A secret a `--sim` host knows from its start (as if learnt): it must never reach a client or the log.
pub const MARKER: &str = "x5sim-AP-pw-4f7c1e9a";

/// The simulated camera's access-point password: a secret the host learns only from the camera's options, which must
/// never reach a client or the log either.
pub const AP: &str = "x5sim-camera-only-pw-b2d9e5a7";

/// The Wi-Fi client id under `--sim` (a secret as the real one is).
pub const ID: &str = "00000000-0000-4000-8000-00000000c11d";

/// The lock a session of the simulated camera holds in its dir, as a USB claim: another process's connect is refused.
pub const LOCK: &str = "usb.lock";

/// What the simulated camera did, a line each, in its dir (module doc).
pub const CAMLOG: &str = "camera.log";

/// The shared fake card ([`Opts::share`]) in its dir: what sessions changed on it ([`Kept`] as JSON), the files' bytes
/// under `album/` at their camera paths.
pub const ALBUM: &str = "album.json";

/// What a connect gets while another process holds the simulated camera (or [`Sim::held`] says so): nusb's text for
/// macOS's refused claim, as an error that reads as one (`link::Error::in_use`).
pub fn in_use() -> link::Error {
    link::Error::Io(io::Error::new(
        io::ErrorKind::ResourceBusy,
        "could not open interface for exclusive access (0xe00002c5)",
    ))
}

/// The fake card's files, under `DCIM/Camera01`.
pub const CARD: [&str; 3] = [
    "VID_20260201_101010_00_700.insv",
    "LRV_20260201_101010_01_700.lrv",
    "IMG_20260201_111111_00_701.jpg",
];

/// How the simulated camera serves its files.
#[derive(Clone, Debug)]
pub struct Opts {
    /// bytes/s per tunnel connection (a download uses 4)
    pub rate: u64,
    /// bytes of each video and proxy file
    pub size: usize,
    /// the dir to use instead of a temp dir of its own: kept as it is, at the start and at the end, so a later host
    /// finds the agent folder, the queue and the jobs there (tests across hosts)
    pub dir: Option<PathBuf>,
    /// the fake card shared with the other `Sim`s on `dir` that share it, in other processes too (module doc)
    pub share: bool,
}

impl Default for Opts {
    fn default() -> Opts {
        Opts {
            rate: 8_000_000,
            size: 1_000_000,
            dir: None,
            share: false,
        }
    }
}

/// The simulated camera and the temp dirs of a `--sim` host.
pub struct Sim {
    /// cam's fake card behind the simulated camera: its files, bytes, requests
    pub fake: Fake,
    /// bytes/s per tunnel connection
    pub rate: u64,
    /// the temp dir everything below is in
    pub dir: PathBuf,
    /// the fake card's mount point (a `DCIM` inside)
    pub card: PathBuf,
    /// the agent folder
    pub agent: PathBuf,
    /// the call log
    pub log: PathBuf,
    /// another process holds the camera's USB interface: a connect fails as nusb's does on macOS ([`in_use`]), also
    /// without `usb.lock`
    pub held: Arc<AtomicBool>,
    /// the next this many connects fail as [`Sim::held`]'s: a claim let go of at a moment of the sim's, not the test's
    pub refuse: Arc<AtomicU32>,
    /// the dir is the caller's ([`Opts::dir`]): it stays
    keep: bool,
    /// `usb.lock` while a session of this one holds it
    lock: Arc<Mutex<Weak<File>>>,
    /// the card shared in the dir ([`Opts::share`]): as this one read or wrote it last
    shared: Option<Arc<Mutex<Saved>>>,
}

/// Bytes of a file that tell files and offsets apart.
pub fn bytes(name: &str, n: usize) -> Vec<u8> {
    let s = name
        .bytes()
        .fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    (0..n as u32)
        .map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(s) >> 13) as u8)
        .collect()
}

impl Sim {
    /// Makes the temp dirs, the fake card and the simulated camera's files.
    pub fn new(o: &Opts) -> std::io::Result<Sim> {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = o.dir.clone().unwrap_or_else(|| {
            std::env::temp_dir().join(format!(
                "x5desk-mcp-sim-{}-{}",
                std::process::id(),
                N.fetch_add(1, Relaxed)
            ))
        });
        if o.dir.is_none() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        let (card, agent) = (dir.join("card"), dir.join("agent"));
        let dcim = card.join("DCIM").join("Camera01");
        std::fs::create_dir_all(&dcim)?;
        for n in CARD {
            std::fs::write(dcim.join(n), bytes(n, 50_000))?;
        }
        let fake = sim::card(&sim::NAMES);
        {
            let mut c = fake.lock().unwrap();
            c.ap = Some(("X5 SIM001.OSC".into(), AP.into()));
            sim::capture(&mut c);
            for u in c.uris.clone() {
                let n = cam::album::name(&u);
                let k = match n.rsplit_once('.').map(|e| e.1) {
                    Some("insv" | "lrv") => o.size,
                    _ => 60_000,
                };
                c.data.insert(u.clone(), Arc::new(bytes(n, k)));
            }
        }
        Ok(Sim {
            fake,
            rate: o.rate,
            log: dir.join("mcp.log"),
            dir,
            card,
            agent,
            held: Arc::default(),
            refuse: Arc::default(),
            keep: o.dir.is_some(),
            lock: Arc::default(),
            shared: o.share.then(Arc::default),
        })
    }

    /// The worker's connections: to the fake card at the rate, each session holding `usb.lock` (module doc); a shared
    /// card read once it holds it, written after each request that changed it.
    pub fn connect(&self) -> Connect {
        let (f, rate, held) = (self.fake.clone(), self.rate, self.held.clone());
        let (dir, lock, shared) = (self.dir.clone(), self.lock.clone(), self.shared.clone());
        let refuse = self.refuse.clone();
        Box::new(move || {
            let refused = held.load(Relaxed)
                || refuse
                    .try_update(Relaxed, Relaxed, |n| n.checked_sub(1))
                    .is_ok();
            let claim = match refused {
                true => Err(in_use()),
                false => claim(&dir, &lock),
            };
            let claim = match claim {
                Ok(l) => l,
                Err(e) => {
                    said(&dir, "in use");
                    return Err(e).into();
                }
            };
            if let Some(s) = &shared {
                load(&dir, &f, &mut s.lock().unwrap());
            }
            let (ff, d3) = (f.clone(), dir.clone());
            let files = move |u: &str, a: usize| {
                said(&d3, &format!("get {u} {a}"));
                let mut c = ff.lock().unwrap();
                *c.opens.entry(u.into()).or_default() += 1;
                c.data.get(u).cloned()
            };
            // the claim goes with the session's I/O thread, which owns the handler; each clock the camera is given said
            let (mut h, f2, d2, s2) = (
                sim::handler(f.clone()),
                f.clone(),
                dir.clone(),
                shared.clone(),
            );
            let req = move |code: u16, b: &[u8]| {
                let _ = &claim;
                let clk = f2.lock().unwrap().clk;
                let r = h(code, b);
                if code == link::code::WRITE_SETTINGS && f2.lock().unwrap().clk != clk {
                    said(&d2, "clock")
                }
                if let Some(s) = &s2 {
                    save(&d2, &f2, &mut s.lock().unwrap());
                }
                r
            };
            // the session's control kept: capture's notifications go through it
            Camera::sim_ranged(req, files, rate)
                .map(|(c, ev, s)| {
                    f.lock().unwrap().link = Some(s);
                    said(&dir, "connected");
                    (c, ev)
                })
                .into()
        })
    }
}

/// What sessions change on the fake card, as kept in [`ALBUM`]: protobuf messages as hex.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
struct Kept {
    uris: Vec<String>,
    /// the files with bytes (`/CONF` too), each under `album/` at its path
    files: Vec<String>,
    favs: Vec<(String, bool)>,
    groups: BTreeMap<String, String>,
    capture: Option<KeptCapt>,
    cap: i32,
    /// when the capture began (Unix ms; `Card::cap_at`)
    #[serde(default)]
    cap_at: Option<u64>,
    /// the camera's clock: the seconds it was set to, when (Unix ms)
    clk: Option<(u64, u64)>,
}

/// The card's capture as kept: sub-modes, lens, params per profile, the next file number.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct KeptCapt {
    video: i32,
    photo: i32,
    focus: i32,
    po: BTreeMap<i32, String>,
    n: u32,
}

/// The shared card as a `Sim` read or wrote it last ([`ALBUM`]'s text, the files under `album/`), and the clock's
/// time as kept for the `Instant` it was set at (so an unchanged clock is the same text).
#[derive(Default)]
pub struct Saved {
    json: String,
    files: HashSet<String>,
    clk: Option<(Instant, u64)>,
    /// files [`ALBUM`] lists whose bytes did not read at the last connect: listed on, never removed by this `Sim`
    unread: HashSet<String>,
}

fn hex(m: &impl Message) -> String {
    m.encode_to_vec()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn unhex<M: Message + Default>(s: &str) -> Option<M> {
    let b: Option<Vec<u8>> = (0..s.len() / 2)
        .map(|i| u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok())
        .collect();
    M::decode(&b?[..]).ok()
}

fn ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Where file `uri` of the card keeps its bytes in `dir`; none for a path that would leave `album/`.
fn path(dir: &Path, uri: &str) -> Option<PathBuf> {
    let r = Path::new(uri.trim_start_matches('/'));
    let ok = r.components().all(|c| matches!(c, Component::Normal(_)));
    (ok && !uri.trim_start_matches('/').is_empty()).then(|| dir.join("album").join(r))
}

/// What sessions changed on card `c`, as kept ([`Kept`]); the clock's set time from `s` when it is the same.
fn kept(c: &Card, s: &Saved) -> Kept {
    let clk = c.clk.map(|(t, at)| match s.clk {
        Some((i, m)) if i == at => (t, m),
        _ => (
            t,
            ms(SystemTime::now()).saturating_sub(at.elapsed().as_millis() as u64),
        ),
    });
    let mut files: Vec<String> = (c.data.keys().chain(&s.unread)).cloned().collect();
    files.sort();
    files.dedup();
    Kept {
        uris: c.uris.clone(),
        files,
        favs: c.favs.clone(),
        groups: c.groups.iter().map(|(u, g)| (u.clone(), hex(g))).collect(),
        capture: c.capture.as_ref().map(|k| KeptCapt {
            video: k.video,
            photo: k.photo,
            focus: k.focus,
            po: k.po.iter().map(|(p, o)| (*p, hex(o))).collect(),
            n: k.n,
        }),
        cap: c.cap,
        cap_at: c.cap_at.map(ms),
        clk,
    }
}

/// Writes `b` to `p` whole (a temp file renamed over it).
fn put(p: &Path, b: &[u8]) -> io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?
    }
    let mut t = p.as_os_str().to_owned();
    t.push(".new");
    std::fs::write(&t, b)?;
    std::fs::rename(&t, p)
}

/// After a request of the session (which holds `usb.lock`): what it changed on the shared card written to `dir`, new
/// files' bytes first, [`ALBUM`] then, the bytes of files gone last; nothing when nothing changed.
fn save(dir: &Path, f: &Fake, s: &mut Saved) {
    let (k, new) = {
        let c = f.lock().unwrap();
        let k = kept(&c, s);
        let new: Vec<(String, Arc<Vec<u8>>)> = (c.data.iter())
            .filter(|(u, _)| !s.files.contains(*u))
            .map(|(u, b)| (u.clone(), b.clone()))
            .collect();
        (k, new)
    };
    let Ok(j) = serde_json::to_string(&k) else {
        return;
    };
    if j == s.json && new.is_empty() {
        return;
    }
    let r = (|| {
        for (u, b) in &new {
            if let Some(p) = path(dir, u) {
                put(&p, b)?
            }
        }
        put(&dir.join(ALBUM), j.as_bytes())?;
        let now: HashSet<String> = k.files.iter().cloned().collect();
        for u in s.files.difference(&now) {
            if let Some(p) = path(dir, u) {
                let _ = std::fs::remove_file(p);
            }
        }
        Ok::<_, io::Error>(now)
    })();
    match r {
        Ok(now) => {
            (s.json, s.files) = (j, now);
            s.clk = f
                .lock()
                .unwrap()
                .clk
                .map(|(_, at)| at)
                .zip(k.clk.map(|c| c.1));
        }
        Err(e) => eprintln!(
            "x5desk mcp: the simulated camera's card in {}: {e}",
            dir.display()
        ),
    }
}

/// At a connect, once the session holds `usb.lock`: the shared card as kept in `dir` onto `f` (a file's bytes read
/// unless `f` has as many already: a file's bytes never change; one that does not read said, and left as it is: listed
/// on, its bytes never removed here); the card as `f` has it written when the dir has none yet (or one that does not
/// read).
fn load(dir: &Path, f: &Fake, s: &mut Saved) {
    let j = match std::fs::read_to_string(dir.join(ALBUM)) {
        Ok(j) => j,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return save(dir, f, s),
        Err(e) => {
            eprintln!(
                "x5desk mcp: the simulated camera's card in {}: {e}",
                dir.display()
            );
            return;
        }
    };
    let k: Kept = match serde_json::from_str(&j) {
        Ok(k) => k,
        Err(e) => {
            eprintln!(
                "x5desk mcp: {}: {e}; the card as this process has it",
                dir.join(ALBUM).display()
            );
            *s = Saved::default();
            return save(dir, f, s);
        }
    };
    let mut c = f.lock().unwrap();
    let (mut data, mut unread) = (HashMap::new(), HashSet::new());
    for u in &k.files {
        let Some(p) = path(dir, u) else { continue };
        let len = std::fs::metadata(&p).map(|m| m.len());
        let b = match (c.data.get(u), len) {
            (Some(b), Ok(n)) if b.len() as u64 == n => Ok(b.clone()),
            (_, Ok(_)) => std::fs::read(&p).map(Arc::new),
            (_, Err(e)) => Err(e),
        };
        match b {
            Ok(b) => {
                data.insert(u.clone(), b);
            }
            Err(e) => {
                eprintln!("x5desk mcp: {}: {e}; left as it is", p.display());
                unread.insert(u.clone());
            }
        }
    }
    let now = (SystemTime::now(), Instant::now());
    let clk = k.clk.map(|(t, at)| {
        let ago = std::time::Duration::from_millis(ms(now.0).saturating_sub(at));
        (t, now.1.checked_sub(ago).unwrap_or(now.1))
    });
    c.uris = k.uris.clone();
    c.data = data;
    c.favs = k.favs.clone();
    c.groups = (k.groups.iter())
        .filter_map(|(u, g)| Some((u.clone(), unhex::<pb::metadata::Group>(g)?)))
        .collect();
    if let Some(x) = &k.capture {
        let p = c.capture.get_or_insert_with(sim::Capt::new);
        (p.video, p.photo, p.focus, p.n) = (x.video, x.photo, x.focus, x.n);
        p.po = (x.po.iter())
            .filter_map(|(f, o)| Some((*f, unhex::<pb::Params>(o)?)))
            .collect();
    }
    c.cap = k.cap;
    c.cap_at = (k.cap_at).map(|m| UNIX_EPOCH + std::time::Duration::from_millis(m));
    c.clk = clk;
    s.files = k.files.iter().cloned().collect();
    s.unread = unread;
    s.clk = clk.map(|c| c.1).zip(k.clk.map(|c| c.1));
    // as `save` would write it, so an unchanged card is not written again
    s.json = serde_json::to_string(&kept(&c, s)).unwrap_or(j);
}

/// `<dir>/usb.lock` for a session: the one a session of this [`Sim`] holds, else taken now; refused ([`in_use`]) while
/// another process (or another `Sim` on the dir) holds it.
fn claim(dir: &Path, held: &Mutex<Weak<File>>) -> link::Result<Arc<File>> {
    let mut g = held.lock().unwrap();
    if let Some(f) = g.upgrade() {
        return Ok(f);
    }
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK))?;
    match f.try_lock() {
        Ok(()) => {
            let f = Arc::new(f);
            *g = Arc::downgrade(&f);
            Ok(f)
        }
        Err(TryLockError::WouldBlock) => Err(in_use()),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

/// A line of [`CAMLOG`]: this process's id and `what`, in one append (`writeln!` writes each piece on its own, which
/// other processes' lines could come between).
fn said(dir: &Path, what: &str) {
    let f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(CAMLOG));
    if let Ok(mut f) = f {
        let _ = f.write_all(format!("{} {what}\n", std::process::id()).as_bytes());
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// The lines of `<dir>/camera.log` naming this process.
    fn said(d: &Path) -> Vec<String> {
        let me = format!("{} ", std::process::id());
        (std::fs::read_to_string(d.join(CAMLOG))
            .unwrap_or_default()
            .lines())
        .filter_map(|l| l.strip_prefix(&me).map(String::from))
        .collect()
    }

    /// Each line of `camera.log` is one append: writers at once (other processes', here threads each with a file of
    /// its own, as they are) never cut into each other's lines.
    #[test]
    fn said_whole() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-said-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let line = |n: u32, i: u32| format!("get /DCIM/Camera0{n}/VID_{i}.insv {}", i * 131072);
        let t: Vec<_> = (0..8)
            .map(|n| {
                let d = d.clone();
                std::thread::spawn(move || (0..500).for_each(|i| super::said(&d, &line(n, i))))
            })
            .collect();
        t.into_iter().for_each(|t| t.join().unwrap());
        let mut want: Vec<_> = (0..8)
            .flat_map(|n| (0..500).map(move |i| line(n, i)))
            .collect();
        let mut got = said(&d);
        let n = std::fs::read_to_string(d.join(CAMLOG))
            .unwrap()
            .lines()
            .count();
        std::fs::remove_dir_all(&d).unwrap();
        want.sort();
        got.sort();
        let cut = got
            .iter()
            .filter(|l| want.binary_search(l).is_err())
            .count();
        assert_eq!((n, cut), (4000, 0), "lines, and lines cut into");
        assert_eq!(got, want);
    }

    /// Two simulated cameras on one dir are one camera: while a session of the first lives, the second's connect is
    /// refused as a claim another process holds (in use), and goes through once that session closed; the first's own
    /// sessions follow each other at once; each session, refusal and clock is a line of `camera.log`.
    #[test]
    fn usb_lock() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-usblock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let o = Opts {
            dir: Some(d.clone()),
            ..Default::default()
        };
        let (a, b) = (Sim::new(&o).unwrap(), Sim::new(&o).unwrap());
        let (mut ca, mut cb) = (a.connect(), b.connect());
        let (c, _ev) = ca().wait().unwrap();
        let e = cb().wait().err().expect("refused while the first holds it");
        assert!(e.in_use(), "{e}");
        assert!(e.to_string().contains("exclusive access"), "{e}");
        c.close().wait().unwrap();
        drop((c, _ev));
        // the session's I/O thread lets go of the claim as it ends
        let end = Instant::now() + Duration::from_secs(5);
        let (c, ev) = loop {
            match cb().wait() {
                Ok(x) => break x,
                Err(e) if e.in_use() && Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) => panic!("{e}"),
            }
        };
        // the second's sessions follow each other at once, and the first is refused meanwhile
        let (c2, ev2) = cb().wait().expect("a session of the same camera");
        assert!(ca().wait().err().is_some_and(|e| e.in_use()));
        drop((c, ev, c2, ev2));
        let s = said(&d);
        assert!(s.iter().filter(|l| *l == "connected").count() >= 3, "{s:?}");
        assert!(s.iter().filter(|l| *l == "in use").count() >= 2, "{s:?}");
        drop((a, b));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A session of `c`'s camera once the claim another session held is let go of (its I/O thread ends a moment
    /// after its close).
    fn session(c: &mut Connect) -> (Camera, std::sync::mpsc::Receiver<link::Event>) {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            match c().wait() {
                Ok(x) => return x,
                Err(e) if e.in_use() && Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) => panic!("{e}"),
            }
        }
    }

    /// The card's files, photos and videos then raw ones, as the camera lists them.
    fn files(c: &Camera) -> Vec<String> {
        use pb::{Media as M, Volume::Camera as L};
        let mut v = c.files(M::VideoPhoto, L).wait().unwrap();
        v.extend(c.files(M::Raw, L).wait().unwrap());
        v
    }

    /// One fake card for the `Sim`s sharing a dir (two processes' as two here): a photo, a recording, a delete, a
    /// favourite flag and the clock through a session of the first are what the second's next session finds (the new
    /// files' bytes too, and the next file number), its own changes the first's next one; a `Sim` that does not share
    /// keeps its card to itself (no `album.json`).
    #[test]
    fn shared_card() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let o = Opts {
            dir: Some(d.clone()),
            share: true,
            ..Default::default()
        };
        let (a, b) = (Sim::new(&o).unwrap(), Sim::new(&o).unwrap());
        let (mut ca, mut cb) = (a.connect(), b.connect());
        let (c, ev) = session(&mut ca);
        let first = files(&c);
        let photo = (c.take_photo(pb::TakePhoto::default()).wait().unwrap().photo)
            .unwrap()
            .uri;
        c.start_capture(pb::RecordMode::Normal).wait().unwrap();
        let clip = c.stop_capture(pb::RecordMode::Normal).wait().unwrap().uri;
        let gone = format!("/DCIM/Camera01/{}", sim::NAMES[2]);
        c.delete(vec![gone.clone()]).wait().unwrap();
        let f = pb::FavoriteFlag {
            on: 1,
            path: clip.clone(),
            modified: 1,
        };
        c.set_favorites(vec![f]).wait().unwrap();
        for p in c.set_time(1_900_000_000, 3600, "Europe/Vienna") {
            p.wait().unwrap();
        }
        let mine = files(&c);
        assert!(
            mine.contains(&photo) && mine.contains(&clip) && !mine.contains(&gone),
            "{mine:?}"
        );
        let bytes = c.get(&clip).wait().unwrap();
        c.close().wait().unwrap();
        drop((c, ev));
        assert!(d.join(ALBUM).is_file());
        // the second's session: the first's card
        let (c, ev) = session(&mut cb);
        assert_eq!(files(&c), mine, "the first's files, in its order");
        assert_eq!(c.get(&clip).wait().unwrap(), bytes, "a new file's bytes");
        let marks = c.favorites().wait().unwrap().marks;
        assert!(
            marks
                .iter()
                .any(|m| m.path == clip && m.favorite.is_some_and(|f| f.on)),
            "{marks:?}"
        );
        let clock = c.settings(&[pb::Setting::Clock]).wait().unwrap().clock;
        assert!((1_900_000_000..1_900_000_060).contains(&clock), "{clock}");
        // its own photo takes the next number; its delete is the first's next session's
        let p2 = (c.take_photo(pb::TakePhoto::default()).wait().unwrap().photo)
            .unwrap()
            .uri;
        assert!(!mine.contains(&p2), "{p2}");
        c.delete(vec![photo.clone()]).wait().unwrap();
        let theirs = files(&c);
        c.close().wait().unwrap();
        drop((c, ev));
        let (c, ev) = session(&mut ca);
        assert_eq!(files(&c), theirs);
        assert!(
            !theirs.contains(&photo) && theirs.contains(&p2),
            "{theirs:?}"
        );
        drop((c, ev));
        // a Sim that does not share: its card alone, nothing kept
        let d2 = d.join("own");
        let x = Sim::new(&Opts {
            dir: Some(d2.clone()),
            ..Default::default()
        })
        .unwrap();
        let (c, ev) = session(&mut x.connect());
        assert_eq!(files(&c), first);
        c.take_photo(pb::TakePhoto::default()).wait().unwrap();
        drop((c, ev));
        assert!(!d2.join(ALBUM).exists() && !d2.join("album").exists());
        drop((a, b, x));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A file of the shared card whose bytes do not read at a connect (no permission here) is left as it is: listed on
    /// and its bytes kept through that session's own changes, so a later connect reads it again.
    #[cfg(unix)]
    #[test]
    fn unread_kept() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("x5desk-mcp-unread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let o = Opts {
            dir: Some(d.clone()),
            share: true,
            ..Default::default()
        };
        let (a, b) = (Sim::new(&o).unwrap(), Sim::new(&o).unwrap());
        let (c, ev) = session(&mut a.connect());
        let photo = (c.take_photo(pb::TakePhoto::default()).wait().unwrap().photo)
            .unwrap()
            .uri;
        c.close().wait().unwrap();
        drop((c, ev));
        let p = path(&d, &photo).unwrap();
        let bytes = std::fs::read(&p).unwrap();
        let mode = |m| std::fs::set_permissions(&p, std::fs::Permissions::from_mode(m));
        mode(0o000).unwrap();
        // the second's session: the photo's bytes do not read; a change of its own written
        let (c, ev) = session(&mut b.connect());
        c.take_photo(pb::TakePhoto::default()).wait().unwrap();
        c.close().wait().unwrap();
        drop((c, ev));
        let kept = mode(0o600);
        let k: Kept =
            serde_json::from_str(&std::fs::read_to_string(d.join(ALBUM)).unwrap()).unwrap();
        assert!(kept.is_ok(), "its bytes removed");
        assert_eq!(std::fs::read(&p).unwrap(), bytes);
        assert!(k.files.contains(&photo) && k.uris.contains(&photo), "{k:?}");
        // a later connect (a `Sim` without its bytes in memory) reads it
        let x = Sim::new(&o).unwrap();
        let (c, ev) = session(&mut x.connect());
        assert!(files(&c).contains(&photo));
        assert_eq!(c.get(&photo).wait().unwrap(), bytes);
        drop((c, ev));
        drop((a, b, x));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// When the shared card's recording began is kept with it: a recording begun through one `Sim` (one process's) 7 s
    /// ago (no sleep) answers CAPTURE_STATUS's capture time from then through another's next session, so its host's
    /// `capturing_for_s` counts from the start; stopped there, the first's next session reads it stopped, time 0.
    #[test]
    fn shared_capture_time() {
        use pb::CaptureState as C;
        let d = std::env::temp_dir().join(format!("x5desk-mcp-captime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let o = Opts {
            dir: Some(d.clone()),
            share: true,
            ..Default::default()
        };
        let (a, b) = (Sim::new(&o).unwrap(), Sim::new(&o).unwrap());
        let (c, ev) = session(&mut a.connect());
        c.start_capture(pb::RecordMode::Normal).wait().unwrap();
        // begun 7 s ago: written with the session's next request
        a.fake.lock().unwrap().cap_at = Some(SystemTime::now() - Duration::from_secs(7));
        let s = c.capture_status().wait().unwrap();
        assert!(s.elapsed >= 7, "{s:?}");
        c.close().wait().unwrap();
        drop((c, ev));
        let (c, ev) = session(&mut b.connect());
        let s = c.capture_status().wait().unwrap();
        assert_eq!(s.state, C::Recording as i32);
        assert!((7..60).contains(&s.elapsed), "{s:?}");
        c.stop_capture(pb::RecordMode::Normal).wait().unwrap();
        c.close().wait().unwrap();
        drop((c, ev));
        let (c, ev) = session(&mut a.connect());
        let s = c.capture_status().wait().unwrap();
        assert_eq!((s.state, s.elapsed), (C::Idle as i32, 0));
        drop((c, ev));
        drop((a, b));
        let _ = std::fs::remove_dir_all(&d);
    }
}

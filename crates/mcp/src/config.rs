//! What agents may do: the tiers the user enabled, in `<config>/x5desk/mcp` (0600 on unix, its dir owner-only through
//! `cam::dirs::private`). One line `tiers = read,local,camera`; other keys and lines are kept and ignored, a missing
//! or unreadable file enables nothing, as does a line with a tier name this x5desk does not know, but a host skips
//! only that name, with a warning ([`Watch::host`], [`Tiers::lax`]). Command-line flags only narrow the set
//! ([`Tiers::and`]), and `delete`, `untested` and `player` are only ever enabled by naming them (there is no "all"). A
//! host re-reads the file at most every 2 s ([`Watch`]). Writers ([`set`]: `enable`, `disable`; [`get_or_set`]: a
//! host's Wi-Fi id, looked up or made) take turns under a lock on `<config>/x5desk/mcp.lock`.

use std::{
    fmt,
    fs::{File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// A group of tools enabled as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// state, listings, thumbnails, file metadata, jobs, the capture state, what renders accept
    Read,
    /// writes into the agent folder: downloads, stills and exports
    Local,
    /// the camera session (connect and release) and capture: mode, settings, photos, recordings, highlight marks
    Camera,
    /// deleting files on the camera
    Delete,
    /// no tools of its own: the camera tier's modes, settings and shutters x5desk has not run on an X5 (`cam::conf`'s
    /// lists), and favourites (refused by the X5 so far)
    Untested,
    /// x5desk's window's Viewer: a recording opened there, seeking, playing, its view turned, its picture seen (M4b;
    /// every host lists the tools, only the window's runs them). Last: an older x5desk knows the tiers before it
    Player,
}

impl Tier {
    /// Every tier, in the order they build on each other.
    pub const ALL: [Tier; 6] = [
        Tier::Read,
        Tier::Local,
        Tier::Camera,
        Tier::Delete,
        Tier::Untested,
        Tier::Player,
    ];

    /// The tier's name in the config file and on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Tier::Read => "read",
            Tier::Local => "local",
            Tier::Camera => "camera",
            Tier::Delete => "delete",
            Tier::Untested => "untested",
            Tier::Player => "player",
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// A set of tiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tiers(u8);

impl Tiers {
    /// Nothing enabled.
    pub const NONE: Tiers = Tiers(0);

    /// What `--sim` enables without `X5DESK_MCP_TIERS`: all but `delete`, `untested` and `player`.
    pub const SIM: Tiers = Tiers(0b0111);

    /// Every tier: no narrowing.
    pub const EVERY: Tiers = Tiers(0b111111);

    /// `read,local`: the most the environment gives a host on a real camera that reads no config (`Opts::dir`).
    pub const FILES: Tiers = Tiers(0b0011);

    /// Whether `t` is in the set.
    pub fn has(self, t: Tier) -> bool {
        self.0 & t.bit() != 0
    }

    /// The set and `t`.
    pub fn with(self, t: Tier) -> Tiers {
        Tiers(self.0 | t.bit())
    }

    /// Both sets: a narrowing never adds.
    pub fn and(self, o: Tiers) -> Tiers {
        Tiers(self.0 & o.0)
    }

    /// Nothing enabled.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The tiers in the set, in [`Tier::ALL`]'s order.
    pub fn iter(self) -> impl Iterator<Item = Tier> {
        Tier::ALL.into_iter().filter(move |t| self.has(*t))
    }

    /// A comma list of tier names (spaces around them allowed, empty parts ignored). There is no "all": `delete`,
    /// `untested` and `player` are only enabled by their names. An unknown name fails (the command line, the
    /// environment).
    pub fn parse(s: &str) -> Result<Tiers, String> {
        match Tiers::lax(s) {
            (t, u) if u.is_empty() => Ok(t),
            (_, u) => Err(format!(
                "unknown tier {:?}: name them, from read, local, camera, delete, untested, player",
                u[0]
            )),
        }
    }

    /// [`Tiers::parse`] that skips the names it does not know, and returns them: what a tiers file or a front's
    /// `_meta` names, which a later x5desk may have written with a tier this one lacks (that tier only is off).
    pub fn lax(s: &str) -> (Tiers, Vec<String>) {
        lax_of(s, &Tier::ALL)
    }
}

/// [`Tiers::lax`] knowing only the tiers `known`: an older x5desk's reading (M4a's knew [`Tier::ALL`] but `player`).
fn lax_of(s: &str, known: &[Tier]) -> (Tiers, Vec<String>) {
    let (mut t, mut unknown) = (Tiers::NONE, vec![]);
    for p in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match (known.iter()).find(|x| x.name().eq_ignore_ascii_case(p)) {
            Some(x) => t = t.with(*x),
            None => unknown.push(p.to_string()),
        }
    }
    (t, unknown)
}

impl fmt::Display for Tiers {
    /// `read,local`, or `none`.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("none");
        }
        let v: Vec<&str> = self.iter().map(Tier::name).collect();
        f.write_str(&v.join(","))
    }
}

/// `<config>/x5desk/mcp`; none without a home.
pub fn file() -> Option<PathBuf> {
    cam::dirs::xdg("XDG_CONFIG_HOME", ".config").map(|d| d.join("x5desk").join("mcp"))
}

/// The value of `key` in a config text: the last `key = value` line.
pub fn get<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim())
        .next_back()
}

/// The tiers a config text enables: none unless its `tiers` line parses (the strict reading: [`load`], which
/// `x5desk mcp enable` reads its write back with; hosts and the Settings card read with [`parse_lax`]).
pub fn parse(text: &str) -> Tiers {
    get(text, "tiers")
        .and_then(|v| Tiers::parse(v).ok())
        .unwrap_or_default()
}

/// The tiers the file at `p` enables; none when it is missing or unreadable.
pub fn load(p: &Path) -> Tiers {
    std::fs::read_to_string(p).map_or(Tiers::NONE, |s| parse(&s))
}

/// What a host enables of a config text: its `tiers` line with the names this x5desk does not know skipped
/// ([`Tiers::lax`]: a later one's tier is off, the others count), and those names.
pub fn parse_lax(text: &str) -> (Tiers, Vec<String>) {
    get(text, "tiers").map_or((Tiers::NONE, vec![]), Tiers::lax)
}

/// [`parse_lax`] of the file at `p`; none when it is missing or unreadable.
fn load_lax(p: &Path) -> (Tiers, Vec<String>) {
    std::fs::read_to_string(p).map_or((Tiers::NONE, vec![]), |s| parse_lax(&s))
}

/// The lock file `l` opened, made if missing (0600 and not through a symlink on unix); not locked yet.
pub fn lock_file(l: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW);
    o.open(l)
}

/// `<p>.lock` taken: held until the file drops ([`lock_file`]).
fn lock(p: &Path) -> io::Result<File> {
    let mut l = p.as_os_str().to_owned();
    l.push(".lock");
    let f = lock_file(Path::new(&l))?;
    loop {
        match f.lock() {
            Ok(()) => return Ok(f),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// Sets `key` in the file at `p` (keeping its other lines), written whole: owner-only dir, the file 0600 on unix.
/// Read, rewritten and renamed into place under `<p>.lock`, through a temp name of this call's own, so concurrent
/// writers (in any process) lose nothing of each other's.
pub fn set(p: &Path, key: &str, value: &str) -> io::Result<()> {
    let _l = locked(p)?;
    let old = std::fs::read_to_string(p).unwrap_or_default();
    put(p, &old, key, value)
}

/// The value of `key` in the file at `p` if it has a non-empty one, else `make()`'s, stored as [`set`] stores it:
/// looked up and written under the one lock, so of callers at the same moment (in any process) one makes the value
/// and the others get it.
pub fn get_or_set(p: &Path, key: &str, make: impl FnOnce() -> String) -> io::Result<String> {
    let _l = locked(p)?;
    let old = std::fs::read_to_string(p).unwrap_or_default();
    if let Some(v) = get(&old, key).filter(|v| !v.is_empty()) {
        return Ok(v.into());
    }
    let v = make();
    put(p, &old, key, &v)?;
    Ok(v)
}

/// The file's dir made owner-only, then its lock taken.
fn locked(p: &Path) -> io::Result<File> {
    if let Some(d) = p.parent() {
        cam::dirs::private(d)?
    }
    lock(p)
}

/// Writes the file at `p` as its text `old` with `key` set to `value` (under its lock).
fn put(p: &Path, old: &str, key: &str, value: &str) -> io::Result<()> {
    let mut s = format!("{key} = {value}\n");
    for l in old.lines() {
        if l.split_once('=').is_none_or(|(k, _)| k.trim() != key) {
            s += l;
            s += "\n";
        }
    }
    let mut t = p.as_os_str().to_owned();
    t.push(format!(
        ".{}-{:016x}.new",
        std::process::id(),
        crate::job::random()
    ));
    let t = PathBuf::from(t);
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let r = (o.open(&t))
        .and_then(|mut f| io::Write::write_all(&mut f, s.as_bytes()))
        .and_then(|_| std::fs::rename(&t, p));
    if r.is_err() {
        let _ = std::fs::remove_file(&t);
    }
    r
}

/// Enables exactly `t` in the file at `p` (`x5desk mcp enable --tiers …` replaces the set); returns what it now
/// enables.
pub fn enable_at(p: &Path, t: Tiers) -> io::Result<Tiers> {
    let v: Vec<&str> = t.iter().map(Tier::name).collect();
    set(p, "tiers", &v.join(","))?;
    Ok(load(p))
}

/// [`enable_at`] the user's file; returns it and what it now enables.
pub fn enable(t: Tiers) -> io::Result<(PathBuf, Tiers)> {
    let p = file().ok_or_else(|| io::Error::other("no config dir (HOME not set)"))?;
    let t = enable_at(&p, t)?;
    Ok((p, t))
}

/// Turns every tier off in the user's file.
pub fn disable() -> io::Result<PathBuf> {
    enable(Tiers::NONE).map(|r| r.0)
}

/// Where a host's tiers come from.
#[derive(Clone, Debug)]
pub enum Source {
    /// a config file, re-read when it changes
    File(PathBuf),
    /// a set that never changes (`--sim`, tests)
    Fixed(Tiers),
}

/// The file's modification time and length, `None` when it is missing.
type Stamp = Option<(Option<SystemTime>, u64)>;

/// The enabled set of a [`Source`] narrowed by the command line, re-read from a file when it changed.
pub struct Watch {
    src: Source,
    narrow: Option<Tiers>,
    /// the file's stamp when last read
    seen: Option<Stamp>,
    now: Tiers,
    /// a host's reading: names this x5desk does not know skipped ([`parse_lax`]), else a line with one enables nothing
    lax: bool,
    /// tier names the last read skipped, not yet taken ([`Watch::skipped`]); the same, kept ([`Watch::unknown`])
    skip: Vec<String>,
    names: Vec<String>,
}

impl Watch {
    /// Reads the source once; `narrow`: the command line's `--tiers`. A line naming a tier this x5desk does not know
    /// enables nothing (the strict reading, [`parse`]'s; hosts and the Settings card read with [`Watch::host`]).
    pub fn new(src: Source, narrow: Option<Tiers>) -> Watch {
        Watch::with(src, narrow, false)
    }

    /// [`Watch::new`] for a host: a tier name this x5desk does not know (a later one's) is skipped, the others count,
    /// and [`Watch::skipped`] says which.
    pub fn host(src: Source, narrow: Option<Tiers>) -> Watch {
        Watch::with(src, narrow, true)
    }

    fn with(src: Source, narrow: Option<Tiers>, lax: bool) -> Watch {
        let mut w = Watch {
            src,
            narrow,
            seen: None,
            now: Tiers::NONE,
            lax,
            skip: vec![],
            names: vec![],
        };
        w.poll();
        w
    }

    /// The enabled set as last read.
    pub fn tiers(&self) -> Tiers {
        self.now
    }

    /// The tier names the file's last read skipped ([`Watch::host`]'s reading), as long as it holds them: what the
    /// Settings card says and keeps in the file when it switches a tier.
    pub fn unknown(&self) -> &[String] {
        &self.names
    }

    /// The tier names the file's last read skipped (a later x5desk's), once: a warning for the log.
    pub fn skipped(&mut self) -> Option<String> {
        let v = std::mem::take(&mut self.skip);
        let Source::File(p) = &self.src else {
            return None;
        };
        (!v.is_empty()).then(|| {
            format!(
                "{}: unknown tiers {v:?} skipped (written by a later x5desk?); the others count",
                p.display()
            )
        })
    }

    /// Reads the file again if its time or length changed; returns the enabled set when that changed.
    pub fn poll(&mut self) -> Option<Tiers> {
        let base = match &self.src {
            Source::Fixed(t) => *t,
            Source::File(p) => {
                let m = std::fs::metadata(p)
                    .ok()
                    .map(|m| (m.modified().ok(), m.len()));
                if self.seen == Some(m) {
                    return None;
                }
                self.seen = Some(m);
                match self.lax {
                    true => {
                        let (t, skip) = load_lax(p);
                        self.names.clone_from(&skip);
                        self.skip = skip;
                        t
                    }
                    false => load(p),
                }
            }
        };
        let t = self.narrow.map_or(base, |n| base.and(n));
        (std::mem::replace(&mut self.now, t) != t).then_some(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers() {
        let t = Tiers::parse(" read, Local ,,camera").unwrap();
        assert!(
            t.has(Tier::Read) && t.has(Tier::Local) && t.has(Tier::Camera) && !t.has(Tier::Delete)
        );
        assert_eq!(t.to_string(), "read,local,camera");
        assert_eq!(Tiers::NONE.to_string(), "none");
        assert_eq!(Tiers::parse("").unwrap(), Tiers::NONE);
        // no wildcard: delete is named or off
        for s in ["all", "*", "read,everything"] {
            assert!(Tiers::parse(s).unwrap_err().contains("unknown tier"), "{s}");
        }
        assert_eq!(Tiers::SIM.to_string(), "read,local,camera");
        // narrowing never adds
        let n = Tiers::parse("read,delete").unwrap();
        assert_eq!(t.and(n).to_string(), "read");
        assert_eq!(parse("x = 1\ntiers = read\nid = abc\n").to_string(), "read");
        assert_eq!(
            parse("tiers = read\ntiers=camera,local\n").to_string(),
            "local,camera"
        );
        // a line that does not parse enables nothing
        assert_eq!(parse("tiers = read,all\n"), Tiers::NONE);
        assert_eq!(parse("garbage\n"), Tiers::NONE);
    }

    /// The player tier (M4b): named or off, in no default set, written and read back by name, last in the order; a
    /// narrowing keeps it only when it names it too.
    #[test]
    fn player() {
        let t = Tiers::parse("Player, read").unwrap();
        assert!(t.has(Tier::Player) && t.has(Tier::Read) && !t.has(Tier::Local));
        assert_eq!(t.to_string(), "read,player");
        assert_eq!(Tier::ALL.last(), Some(&Tier::Player));
        assert_eq!(Tier::Player.name(), "player");
        for d in [Tiers::SIM, Tiers::FILES] {
            assert!(!d.has(Tier::Player), "{d}");
        }
        assert!(Tier::ALL.iter().all(|x| Tiers::EVERY.has(*x)));
        assert_eq!(
            Tiers::EVERY.to_string(),
            "read,local,camera,delete,untested,player"
        );
        assert_eq!(t.and(Tiers::parse("read").unwrap()).to_string(), "read");
        assert_eq!(t.and(Tiers::EVERY), t, "no narrowing");
        assert_eq!(
            parse("tiers = camera,player\n").to_string(),
            "camera,player"
        );
        assert!(Tiers::parse("read,later").unwrap_err().contains("player"));
    }

    /// A host's reading skips the names this x5desk does not know (a later one's tier, "all"), and says which; the
    /// command line's still refuses them. "later" stands in for a later x5desk's tier (such as M4b's player).
    #[test]
    fn lax() {
        assert_eq!(
            parse_lax("tiers = read, later ,local\n"),
            (
                Tiers::parse("read,local").unwrap(),
                vec!["later".to_string()]
            )
        );
        assert_eq!(parse_lax("tiers = read,all\n").0.to_string(), "read");
        assert_eq!(parse_lax("garbage\n"), (Tiers::NONE, vec![]));
        assert_eq!(Tiers::lax("later"), (Tiers::NONE, vec!["later".into()]));
        assert_eq!(
            Tiers::lax(" Read,,delete"),
            (Tiers::parse("read,delete").unwrap(), vec![])
        );
        assert!(
            Tiers::parse("read,later")
                .unwrap_err()
                .contains("\"later\"")
        );
        // an older x5desk (M4a: the tiers but player, read so) skips this one's player and keeps the rest
        let old = &Tier::ALL[..5];
        assert!(!old.contains(&Tier::Player));
        assert_eq!(
            lax_of(" read,player , local", old),
            (
                Tiers::parse("read,local").unwrap(),
                vec!["player".to_string()]
            )
        );
        assert_eq!(lax_of("player", old), (Tiers::NONE, vec!["player".into()]));
        assert_eq!(Tiers::lax("read,player").1, Vec::<String>::new());
    }

    /// M4a's host reading (bc748a6's `parse_lax`, `Tiers::lax` and `get`, copied as they were there and kept so: what
    /// an x5desk of then makes of a file this one writes): the names it knows that the `tiers` line enables, in its
    /// order, and those it skipped.
    fn m4a(text: &str) -> (String, Vec<String>) {
        const ALL: [&str; 5] = ["read", "local", "camera", "delete", "untested"];
        let get = |key: &str| {
            text.lines()
                .filter_map(|l| l.split_once('='))
                .filter(|(k, _)| k.trim() == key)
                .map(|(_, v)| v.trim())
                .next_back()
        };
        let Some(s) = get("tiers") else {
            return ("none".into(), vec![]);
        };
        let (mut t, mut unknown) = (0u8, vec![]);
        for p in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match (0..ALL.len()).find(|&i| ALL[i].eq_ignore_ascii_case(p)) {
                Some(i) => t |= 1 << i,
                None => unknown.push(p.to_string()),
            }
        }
        let v: Vec<&str> = (0..ALL.len())
            .filter(|i| t & 1 << i != 0)
            .map(|i| ALL[i])
            .collect();
        match v.is_empty() {
            true => ("none".into(), unknown),
            false => (v.join(","), unknown),
        }
    }

    /// What this x5desk writes with the player tier, as each reading takes it: this one's strict and host readings in
    /// full, an older host's ([`m4a`]) without player, said once, the others on.
    #[test]
    fn older() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-older-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("x5desk").join("mcp");
        let t = enable_at(&p, Tiers::parse("read,camera,player").unwrap()).unwrap();
        assert_eq!(t.to_string(), "read,camera,player");
        let s = std::fs::read_to_string(&p).unwrap();
        assert_eq!(get(&s, "tiers"), Some("read,camera,player"));
        assert_eq!(parse(&s), t);
        let mut h = Watch::host(Source::File(p.clone()), None);
        assert_eq!((h.tiers(), h.skipped(), h.unknown().len()), (t, None, 0));
        assert_eq!(m4a(&s), ("read,camera".into(), vec!["player".into()]));
        assert_eq!(
            m4a("tiers = player\n"),
            ("none".into(), vec!["player".into()])
        );
        // the copy reads as M4a's did what M4a knew
        let e = enable_at(&p, Tiers::parse("local,untested,delete").unwrap()).unwrap();
        let s = std::fs::read_to_string(&p).unwrap();
        assert_eq!(m4a(&s), (e.to_string(), vec![]));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn file() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("x5desk").join("mcp");
        assert_eq!(load(&p), Tiers::NONE);
        let mut w = Watch::new(
            Source::File(p.clone()),
            Some(Tiers::parse("read,camera").unwrap()),
        );
        assert_eq!(w.tiers(), Tiers::NONE);
        assert_eq!(w.poll(), None);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "id = keep me\n").unwrap();
        assert_eq!(w.poll(), None, "no tiers line: still none");
        let t = enable_at(&p, Tiers::parse("read,local").unwrap()).unwrap();
        assert_eq!(t.to_string(), "read,local");
        let s = std::fs::read_to_string(&p).unwrap();
        assert_eq!(s, "tiers = read,local\nid = keep me\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((m(&p), m(p.parent().unwrap())), (0o600, 0o700));
        }
        // the file intersected with the command line
        assert_eq!(w.poll().map(|t| t.to_string()).as_deref(), Some("read"));
        assert_eq!(w.poll(), None);
        enable_at(&p, Tiers::NONE).unwrap();
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "tiers = \nid = keep me\n"
        );
        assert_eq!(w.poll(), Some(Tiers::NONE));
        std::fs::remove_file(&p).unwrap();
        assert_eq!(w.poll(), None, "gone: none, as before");
        let mut f = Watch::new(Source::Fixed(Tiers::SIM), None);
        assert_eq!((f.tiers(), f.poll()), (Tiers::SIM, None));
        // a later x5desk's tier: nothing for the strict reading, the others for a host's, said once
        std::fs::write(&p, "tiers = read,later\n").unwrap();
        let mut strict = Watch::new(Source::File(p.clone()), None);
        assert_eq!((strict.tiers(), strict.skipped()), (Tiers::NONE, None));
        let mut host = Watch::host(Source::File(p.clone()), None);
        assert_eq!(host.tiers().to_string(), "read");
        assert!(
            host.skipped()
                .is_some_and(|w| w.contains("[\"later\"] skipped"))
        );
        assert_eq!(host.skipped(), None);
        std::fs::remove_file(&p).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A host's reading keeps the names it skipped for as long as the file holds them (the Settings card's note and
    /// its writes), also once they were said; none for the strict reading.
    #[test]
    fn unknown() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-unknown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("mcp");
        std::fs::write(&p, "tiers = read,later,local\n").unwrap();
        let mut w = Watch::host(Source::File(p.clone()), None);
        assert_eq!(w.unknown(), ["later"]);
        assert!(w.skipped().is_some());
        assert_eq!((w.poll(), w.unknown()), (None, &["later".to_string()][..]));
        assert!(
            Watch::new(Source::File(p.clone()), None)
                .unknown()
                .is_empty()
        );
        // the set unchanged, the name gone: read again (another length)
        std::fs::write(&p, "tiers = read,local\n").unwrap();
        assert_eq!(w.poll(), None);
        assert!(w.unknown().is_empty(), "{:?}", w.unknown());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// `enable` and a host keeping its Wi-Fi id at the same moment, many times over: both land, neither fails, no
    /// temp file stays.
    #[test]
    fn concurrent() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-config-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("x5desk").join("mcp");
        set(&p, "other", "kept").unwrap();
        for i in 0..200 {
            let t = Tiers::parse(["read,local", "camera"][i % 2]).unwrap();
            let id = format!("id-{i}");
            let b = std::sync::Barrier::new(2);
            let (e, k) = std::thread::scope(|s| {
                let e = s.spawn(|| {
                    b.wait();
                    enable_at(&p, t)
                });
                let k = s.spawn(|| {
                    b.wait();
                    set(&p, "id", &id)
                });
                (e.join().unwrap(), k.join().unwrap())
            });
            assert_eq!(e.unwrap(), t, "round {i}");
            k.unwrap_or_else(|e| panic!("round {i}: {e}"));
            let s = std::fs::read_to_string(&p).unwrap();
            assert_eq!(
                (parse(&s), get(&s, "id"), get(&s, "other")),
                (t, Some(id.as_str()), Some("kept")),
                "round {i}: {s}"
            );
        }
        let mut left: Vec<_> = (std::fs::read_dir(p.parent().unwrap()).unwrap())
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["mcp", "mcp.lock"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(d.join("x5desk").join("mcp.lock")).unwrap();
            assert_eq!(m.permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Hosts looking up their Wi-Fi id at the same moment, the first time: one makes it, all get that one, the
    /// tiers stay; later it is only read.
    #[test]
    fn one_id() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-config-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("x5desk").join("mcp");
        enable_at(&p, Tiers::parse("read").unwrap()).unwrap();
        for i in 0..50 {
            set(&p, "id", "").unwrap();
            let b = std::sync::Barrier::new(4);
            let got: Vec<String> = std::thread::scope(|s| {
                let v: Vec<_> = (0..4)
                    .map(|k| {
                        let (b, p) = (&b, &p);
                        s.spawn(move || {
                            b.wait();
                            get_or_set(p, "id", || format!("id-{i}-{k}")).unwrap()
                        })
                    })
                    .collect();
                v.into_iter().map(|h| h.join().unwrap()).collect()
            });
            let s = std::fs::read_to_string(&p).unwrap();
            assert!(
                got.iter().all(|g| Some(g.as_str()) == get(&s, "id")),
                "round {i}: {got:?} {s}"
            );
            assert_eq!(parse(&s).to_string(), "read", "round {i}");
        }
        let id = get(&std::fs::read_to_string(&p).unwrap(), "id")
            .unwrap()
            .to_string();
        assert_eq!(get_or_set(&p, "id", || unreachable!()).unwrap(), id);
        std::fs::remove_dir_all(&d).unwrap();
    }
}

//! x5desk's window hosting agents on a real Insta360 X5 over USB (M4 stage 9): opt-in, `X5_CAMERA_WINDOW=<scratch dir>`
//! (an absolute path: new, empty, or a dir of an earlier run, which it clears; kept afterwards with each process's
//! output, the agents' log and files). Then only these cases run, in this order, one camera, each within its bound and
//! the whole run within 15 minutes (a phase gets what is left after what may follow it, each with its overrun:
//! [`TAIL`]); `X5_WINDOW_CASES` narrows them (`x5` names them all). Every process gets the dir's home, config, cache,
//! data, runtime and temp dirs (`Tmp::cmd`), its endpoints in the dir; the window gets `realcam` (with `camera` or
//! `capture`, so it follows the USB bus) only here, `x5desk mcp` `realcam` with its files and tiers in the agents' dir
//! (`mcp-dir=`, the window's `agents=`). Neither Bluetooth nor Wi-Fi: no token opens them, and every agent's
//! `camera_connect` goes without an address (USB).
//!
//! At its start ([`begin`]) it waits up to 20 s for the X5 in USB app mode (saying to choose Android App on its USB
//! menu), connects once headless (an agent's connect: no clock) and records the camera's state: its mode, white
//! balance and album (each item's kind, URIs and size). It goes on only with the camera idle in plain Video or Photo,
//! 360, a mode x5desk ran on an X5 (as `X5_CAMERA_AGENT`), else it names what it found and changes nothing. At its end
//! ([`finish`], each step on its own), also after a failed case or one past its bound: the downloads a failed case left
//! kept forgotten (by the clean-up after such a case too: [`forget`]), every recording the run started stopped, the
//! mode and white balance as they began, every item it made deleted and nothing else ([`Ledger`]: an item is the
//! run's only if it was not on the card at the start and the run's capture named it, by its answer or a host's stop of
//! the run's recording, or it is the one new item of its kind in the album right after a photo of the run's whose
//! answer named no file; a name is kept before any listing ([`claim_by`]); one capture pending at a time, one left
//! pending by a failure settled by [`decide`], never by a late diff of the album; never by a name's pattern;
//! [`allowed`], an allowlist of the run's tools, refuses any other delete or tool before it is sent; a request refused
//! tried again an item at a time), the camera released by every process the run started (each ended, by pid, in
//! order: a window by its `close=` file, `x5desk mcp` by stdin's end or SIGTERM, also past a bound: [`terminate`]), and
//! a [`Summary`]; anything the end finds wrong
//! (an item of the run's left, one of the card's gone or changed, the mode or white balance not as it began, a
//! recording or a process left, an end that did not finish) fails the run, new items not the run's are said only.
//! Agents' connects never set the camera's clock; the window's own connect does (by design, as the user's own x5desk
//! does at every connect). No tool of the run formats the card, sets a favourite or a mark, or changes a setting it
//! does not set back.
//!
//! The cases ([`CASES`]; each starts with the camera released and idle):
//! - `x5handover`: headless A (the run's tiers: `read,local,camera,player`, `delete` only for the deletes of its own
//!   items) connects the camera (an agent's); the window on the same endpoint takes over (A idle: it yields, no lend),
//!   its own connect with the clock; its client sees the window's host with the camera on; the window closed (its
//!   hand-back), A hosts headless again and connects (the USB claim handed back); each step's time said.
//! - `x5held`: A on endpoint E1 holds the camera; a window on E2 (the split) is refused it (`Info::held`: macOS's
//!   kIOReturnExclusiveAccess, 0xe00002c5, Linux's EBUSY), hosts nobody and tries the camera no more; once A let go,
//!   the Camera place's Connect (the hook's `press=connect`, as the user would) connects it and the window hosts.
//! - `x5clock`: agents' connects through the window's host and through a headless host leave the camera's clock alone:
//!   their connect notes (the host's log) end without "camera clock set to …" (and the window's host logs no
//!   "connected by x5desk's window" for its agent's, nor adds a note of a connect with the clock), as the window's own
//!   connect's ends, and where the camera reports its clock (`camera_status.clock_offset_s`, read at each connect; an
//!   X5 may leave it out: then said), the camera's clock minus the computer's does not jump.
//! - `x5lend`: A renders an agent's export (synth, on this machine's GPU) when the window comes: A lends the camera at
//!   once (its session closed), the window connects; the export ends by itself, then A yields; its file is there.
//! - `x5capture`: the window's Capture screen with its live preview (`capture`): an agent's photo and a 3 s clip
//!   through the window's host, listed by their names; the preview still showing pictures after (the hook's `capture:
//!   preview` lines).
//! - `x5resume`: a clip of the run's long enough that its download takes some seconds (the rate measured first with a
//!   clip of its own: the bytes the camera served and the video they hold; at most 30 s of recording; that clip's
//!   listed size said at its answer and, from fresh listings, 2, 5 and 10 s after) downloaded by A; the window takes
//!   over mid-download, which goes on on its agents' lane (each file's sidecar never says less of it than at the
//!   takeover, nor its bytes through the window's host less than A had: not started over) and ends with each file at
//!   the size the camera served it, the same bytes as a second, uninterrupted download, and the main file no smaller
//!   than a fresh listing after the downloads says (a listing still under it, as the X5's right after a stop, said; its
//!   trailer's length said too); on the X5 the clip holds its seconds ([`holds`]; these two fail it at its end, after
//!   the rest). Finished before the takeover, it tries once more with a longer clip, then says it was not reached.
//! - `x5quit`: an agent records through the window; Cmd-Q through the app menu (`askquit=`; elsewhere the close button,
//!   `askclose=`) asks, naming the recording; Quit now; the host's end stops it; a later headless host lists the clip.
//! - `x5disc`: the Disconnect question with an agent's recording (`press=`): yes stops it and disconnects, agents
//!   paused; Activity's Stop agents' jobs with another: it stops it; each clip listed afterwards.
//! - `x5player`: the player tools on the run's own recording in the agent folder (x5resume's download, else a clip
//!   recorded and downloaded): on the X5 it holds its seconds ([`holds`], failing the case at its end, after the rest;
//!   the dry run checks `file_info`'s length against synth's); `open_file` (its kind, length, frames, rate, its size
//!   the trailer's, 2:1; its codec by `file_info`, H.264 not reached), `seek`, `view_frame` at two times inside the
//!   clip however short ([`seeks`]; decoded, within 1568, two frames), `set_view` (another picture), then its `.lrv`
//!   alone (a link in a folder of its own: beside its `.insv` the Viewer plays the main file), the proxy.
//! - `x5delete`: the run's items deleted, timed: one or two alone, then the rest in one request (ms a request, a file;
//!   what that says of the app's 200-URI requests and an agent's 10).
//!
//! The dry run: the same case functions on mcp's simulated camera (the window's `msim=`, `x5desk mcp --sim` with
//! `mcp-sim-dir=`, both in the run's temp dir; no USB bus) when `X5_WINDOW_CASES` names them and `X5_CAMERA_WINDOW` is
//! unset; not in the default window run. It checks the run's own logic (the order, the waits, the guards and cleanup,
//! the summary, the delete of its own items only: the simulated card's items stay, as many deleted as made), a case not
//! reaching what it was to show fails it, and where the simulated camera cannot show a real-only fact it checks the
//! closest thing and says so: its refusal text carries 0xe00002c5 on every OS, its clock is the simulated camera's
//! (the log of its clock writes, `camlog`, says more), it streams no preview (the Camera place shown instead), its
//! files are no recordings (the player tools on synth's patterned recording, a link to it named as an `.lrv` the proxy
//! alone), its clips are files of one chunk (x5resume downloads the simulated card's own 1 MB recording instead, slowed
//! by its rate tokens, and checks the window's GETs: none of a file A finished, the cut one's from where A left it;
//! its first try ends before the takeover on purpose, so the retry runs; its rate probe runs, its value unused).
//! Its own `x5guards` (in `x5`, or by name; never on the X5) looks at the run's guards ([`guards`]): a photo the run
//! did not take left alone, a case that fails with a recording of the run's open, one past its bound (which starts no
//! process after, its window ended by its `close=` file), one whose window dies with the run's recording (stopped by
//! the simulated camera's capture time), one cut while a download of the run's runs (the download forgotten: its
//! clip's delete not refused), each cleaned up after, and a claim refused. A case list naming anything but the run's
//! cases fails the run on the X5 at once ([`unknown`]), and an `x5…` typo the dry run's.

use super::*;
use std::{
    cell::Cell,
    collections::BTreeMap,
    ops::{Deref, DerefMut},
    panic::AssertUnwindSafe,
    process::ExitStatus,
    sync::{
        MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

/// `m` locked, also once a panic poisoned it (a failed check of a case's while it held it): the clean-up, the end and
/// the summary go on with what it holds.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A panic's message.
fn panicked(p: &(dyn std::any::Any + Send)) -> String {
    (p.downcast_ref::<String>().cloned())
        .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "a panic".into())
}

thread_local! {
    /// The phase this thread runs ([`guarded`]): it starts processes only while that is still the running one.
    static CASE: Cell<u64> = const { Cell::new(0) };
}

/// The camera the run's processes reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cam {
    /// the X5 over USB: the window with `realcam`, `x5desk mcp` with `realcam,mcp-dir=`
    Real,
    /// mcp's simulated X5 in the agents' dir: the window with `msim=`, `x5desk mcp --sim` with `mcp-sim-dir=`
    Sim,
}

/// A case of the run: its name, its function (a failed check panics), its bound in seconds.
type Case = (&'static str, fn(&Rig), u64);

/// The cases in their order: the camera's mode changes little (photos once, then video), and a case that fails leaves
/// the next a camera released and idle ([`after`]); the delete last, which is also the cleanup's own path.
const CASES: [Case; 10] = [
    ("x5handover", x5_handover, 90),
    ("x5held", x5_held, 120),
    ("x5clock", x5_clock, 90),
    ("x5lend", x5_lend, 120),
    ("x5capture", x5_capture, 120),
    ("x5resume", x5_resume, 300),
    ("x5quit", x5_quit, 120),
    ("x5disc", x5_disc, 180),
    ("x5player", x5_player, 180),
    ("x5delete", x5_delete, 120),
];

/// The whole run's bound: a case gets at most what is left of it after what may follow it ([`TAIL`]).
const BUDGET: Duration = Duration::from_secs(15 * 60);

/// A case begins only with this much of its own left.
const LEAST: Duration = Duration::from_secs(45);

/// The bounds of the run's start, of the clean-up after a case and of its end.
const BEGIN: Duration = Duration::from_secs(90);
const AFTER: Duration = Duration::from_secs(90);
const FINISH: Duration = Duration::from_secs(120);

/// What a phase past its bound may take more: its processes ended together ([`terminate`]: their own ends up to
/// [`END`], the window's, then [`KILL`] after SIGKILL), then [`GRACE`] for its thread to come back (else it is left; it
/// starts nothing more: [`CASE`]).
const KILL: Duration = Duration::from_secs(5);
const GRACE: Duration = Duration::from_secs(20);
const OVERRUN: Duration = Duration::from_secs(15 + 5 + 20);

/// The run's last steps after its end: its processes checked by pid (and ended together), the summary.
const LAST: Duration = Duration::from_secs(25);

/// What may follow a case within the budget: its own overrun, the clean-up after it and the end, each with theirs.
const TAIL: Duration = Duration::from_secs(40 + 90 + 40 + 120 + 40 + 25);

/// The run's mark in its scratch dir: a dir with it is one it may clear.
const MARK: &str = ".x5-camera-window";

/// The tiers the run's hosts have (its tiers file, `<agents>/mcp`; the dry run's environment too); `delete` added only
/// for the deletes of its own items.
const TIERS: &str = "read,local,camera,player";

/// The modes the run may begin in (plain Video and Photo: `cam::conf::SHOT`).
const MODES: [&str; 2] = ["VIDEO_NORMAL", "PHOTO_SINGLE"];

/// How long the download x5resume cuts should take at the measured rate, s.
const TAKES: f64 = 12.0;

/// Whether `X5_WINDOW_CASES` (`only`) runs case `name`: every case without it or with `x5`, else those it names.
fn wanted(only: Option<&str>, name: &str) -> bool {
    only.is_none_or(|o| o.split(',').any(|x| x == name || x == "x5"))
}

/// Whether `X5_WINDOW_CASES` (`only`) names any of the run's cases: their dry run.
pub fn named(only: Option<&str>) -> bool {
    only.is_some_and(|o| (CASES.iter().map(|c| c.0).chain([GUARDS])).any(|c| wanted(Some(o), c)))
}

/// What `X5_WINDOW_CASES` (`only`) names that the run has not: on the X5 (`real`, `X5_CAMERA_WINDOW` set) any name but
/// `x5` and its cases ([`CASES`]; `x5guards` and the window's own cases run without it only), an empty one too, so
/// the opt-in run never passes having run nothing or less than asked; else a name like the run's (`x5…`) that is none
/// of its cases or `x5guards` (a typo). None: all its names are the run's (or none given).
pub fn unknown(only: Option<&str>, real: bool) -> Option<String> {
    let o = only?;
    let ours = |n: &str| n == "x5" || CASES.iter().any(|c| c.0 == n) || !real && n == GUARDS;
    let bad: Vec<&str> = (o.split(','))
        .filter(|n| !ours(n) && (real || n.starts_with("x5")))
        .collect();
    let all: Vec<&str> = CASES.iter().map(|c| c.0).collect();
    let more = match real {
        true => "; x5guards and the window's own cases run without X5_CAMERA_WINDOW only",
        false => ", x5guards",
    };
    (!bad.is_empty()).then(|| {
        format!(
            "X5_WINDOW_CASES={o}: {bad:?} not among the real-X5 run's cases ({}, or x5 for all{more})",
            all.join(", ")
        )
    })
}

/// The dry run's look at the run's own guards ([`guards`]): never on the X5.
const GUARDS: &str = "x5guards";

/// An album item as the run reads it (`album_list`): its key, its kind (`video`, `photo`, `other`), its files (camera
/// URIs), its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    key: String,
    kind: String,
    uris: Vec<String>,
    size: u64,
}

impl Item {
    fn of(v: &Value) -> Item {
        let uris = (v["uris"].as_array().into_iter().flatten())
            .filter_map(|u| u.as_str().map(String::from))
            .collect();
        Item {
            key: v["key"].as_str().unwrap_or_default().to_string(),
            kind: v["kind"].as_str().unwrap_or_default().to_string(),
            uris,
            size: v["size_bytes"].as_u64().unwrap_or(0),
        }
    }

    /// Its files' names, as the camera names them.
    fn names(&self) -> Vec<&str> {
        (self.uris.iter())
            .map(|u| u.rsplit('/').next().unwrap_or(u))
            .collect()
    }
}

/// A capture of the run's under way whose item is not known yet ([`Rig::pending`]): the album before it, what it is,
/// whether it records, where the agents' log was then (a host's stop of it is said after), when its call went out, and
/// when that call answered that the capture began (none: refused, or no answer: what it did is not known).
#[derive(Clone, Debug)]
struct Pending {
    before: Vec<Item>,
    what: String,
    rec: bool,
    mark: Mark,
    sent: Instant,
    ok: Option<Instant>,
}

/// What the run does with a capture of its still pending when a case failed or at its end ([`decide`]).
#[derive(Clone, Debug, PartialEq)]
enum Act {
    /// its item claimed by this name: a host of the run's said it stopped the recording it started (its end, a
    /// Disconnect, Stop agents' jobs), in the agents' log since the capture began
    Claim(String),
    /// the camera's recording stopped and its clip claimed: the run's by its start (the camera's capture time)
    Stop,
    /// nothing claimed (a recording running left alone): why
    Leave(String),
}

/// What to do with pending capture `p` (an answer lost, a case failed before it claimed its item) as a host of the
/// run's finds the camera `now`: capturing or not, for `for_s` whole seconds by the camera's own capture time
/// (`capture_status`' `capturing_for_s`), and the agents' log since the capture began (`said`). Its item is the run's
/// only by a name a host of the run's gave it (the run's clients are its hosts' only agents, so a recording such a host
/// started is the run's), or by the stop of a recording that began between the run's start call and its answer; never
/// by a late diff of the album (the user's shutter or own recording meanwhile), nor a recording the run never got an
/// answer for.
fn decide(p: &Pending, capturing: bool, for_s: Option<u64>, said: &str, now: Instant) -> Act {
    if let Some(u) = stopped_uri(said) {
        return Act::Claim(u);
    }
    let s3 = Duration::from_secs(3);
    let began = |ok: Instant| {
        let b = for_s.and_then(|e| now.checked_sub(Duration::from_secs(e)));
        b.is_some_and(|b| b + s3 >= p.sent && b <= ok + s3)
    };
    match (capturing, p.ok) {
        (true, Some(ok)) if p.rec && began(ok) => Act::Stop,
        (true, Some(_)) => Act::Leave(
            "the camera's recording began at another time than the run's start: not the run's, left alone".into(),
        ),
        (true, None) => Act::Leave(
            "its call was refused or not answered: the camera's recording not known to be the run's, left alone"
                .into(),
        ),
        (false, _) => Act::Leave(
            "the camera captures nothing and no host of the run's named its item: not claimed (said at the end if new \
             on the card)"
                .into(),
        ),
    }
}

/// A place in the agents' log (`<d>/mcp.log`; at 1 MB a host moves it to `mcp.log.1`, mcp's `log::MAX`): the file's
/// inode and length then.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Mark {
    ino: u64,
    len: u64,
}

/// The agents' log in `d` here and now.
fn mark(d: &Path) -> Mark {
    std::fs::metadata(d.join("mcp.log")).map_or(Mark::default(), |m| Mark {
        ino: m.ino(),
        len: m.len(),
    })
}

/// What the agents' log in `d` said after `m`: across its move to `mcp.log.1` too (the rest of the old file, then the
/// new one); moved twice since, what is left.
fn since(d: &Path, m: Mark) -> String {
    let read = |p: &Path, from: u64| {
        let b = std::fs::read(p).unwrap_or_default();
        String::from_utf8_lossy(b.get(from as usize..).unwrap_or_default()).into_owned()
    };
    let (cur, old) = (d.join("mcp.log"), d.join("mcp.log.1"));
    let ino = |p: &Path| std::fs::metadata(p).ok().map(|m| m.ino());
    if ino(&cur) == Some(m.ino) {
        return read(&cur, m.len);
    }
    match ino(&old) == Some(m.ino) {
        true => read(&old, m.len) + &read(&cur, 0),
        false => read(&cur, 0),
    }
}

/// What the run did to the card. Its own items only, by the rule: an item is the run's if it was not on the card when
/// the run began (neither its key nor any of its files) and either the run's capture named it (its key or a URI of it:
/// [`Ledger::named`]; the capture's answer, a host's stop of the run's recording, [`decide`]) or it is the one new item
/// of its kind in the album right after a photo of the run's whose answer named no file ([`Ledger::diff`]). Never by a
/// pattern of names, never one that came from elsewhere meanwhile (the user's shutter): a diff with more new items
/// than the capture made claims none. Only those are deleted ([`Ledger::deletable`]).
#[derive(Debug, Default)]
struct Ledger {
    /// the album when the run began
    start: Vec<Item>,
    /// the run's items, and what made each
    ours: Vec<(Item, String)>,
    /// names the run's answers gave that no listing showed yet
    names: Vec<(String, String)>,
    /// new items the run did not claim (said, left alone)
    strays: Vec<(Item, String)>,
    /// a capture of the run's under way (one at a time: [`Ledger::begin`])
    pending: Option<Pending>,
    /// how the clean-up and the end settled the captures left pending ([`settle_pending`]): what each was, the act
    settled: Vec<(String, Act)>,
    /// the keys the run deleted
    gone: Vec<String>,
    /// a recording of the run's downloaded whole into the agent folder: its files (x5resume's, for x5player), and the
    /// seconds it was recorded for
    files: Vec<PathBuf>,
    files_s: u64,
}

impl Ledger {
    fn new(start: Vec<Item>) -> Ledger {
        Ledger {
            start,
            ..Default::default()
        }
    }

    /// Capture `p` of the run's begins; refused while another is still pending: that one is left for the clean-up and
    /// the end ([`settle_pending`], each against its own mark), never replaced and its record lost.
    fn begin(&mut self, p: Pending) -> Result<(), String> {
        match &self.pending {
            Some(o) => Err(format!(
                "{}: {} still unsettled (for the end): no capture of the run's meanwhile",
                p.what, o.what
            )),
            None => {
                self.pending = Some(p);
                Ok(())
            }
        }
    }

    /// Whether item `it` is new to the card: neither its key nor any of its files listed when the run began.
    fn fresh(&self, it: &Item) -> bool {
        !(self.start.iter()).any(|s| s.key == it.key || s.uris.iter().any(|u| it.uris.contains(u)))
    }

    /// A capture answer of the run's named `name` (an item's key, or a URI of it): the item `now` lists by it is the
    /// run's when it is new ([`Ledger::fresh`]); not listed yet, the name is kept for a later listing
    /// ([`Ledger::seen`]); one that was on the card at the start is never the run's (Err).
    fn named(&mut self, now: &[Item], name: &str, what: &str) -> Result<Option<Item>, String> {
        let Some(it) = (now.iter()).find(|i| i.key == name || i.uris.iter().any(|u| u == name))
        else {
            if !self.names.iter().any(|n| n.0 == name) {
                self.names.push((name.to_string(), what.to_string()))
            }
            return Ok(None);
        };
        self.names.retain(|n| n.0 != name);
        if !self.fresh(it) {
            return Err(format!(
                "{what}: {name} names {}, which was on the card when the run began: never the run's",
                it.key
            ));
        }
        if !self.ours.iter().any(|o| o.0.key == it.key) {
            self.ours.push((it.clone(), what.to_string()))
        }
        Ok(Some(it.clone()))
    }

    /// What the run's answers named that listing `now` shows: claimed as [`Ledger::named`] claims them.
    fn seen(&mut self, now: &[Item]) -> Vec<String> {
        let mut bad = vec![];
        for (n, w) in self.names.clone() {
            if let Err(e) = self.named(now, &n, &w) {
                bad.push(e)
            }
        }
        bad
    }

    /// The items `after` lists and `before` did not, around one capture of the run's that made `n` items of kind
    /// `kind` (`album_list`'s), `after` read right after it: the run's when exactly `n` are new, each of that kind and
    /// fresh; else none, the new ones kept as strays (left alone).
    fn diff(
        &mut self,
        before: &[Item],
        after: &[Item],
        n: usize,
        kind: &str,
        what: &str,
    ) -> Vec<Item> {
        let new: Vec<Item> = (after.iter())
            .filter(|a| !before.iter().any(|b| b.key == a.key))
            .cloned()
            .collect();
        if new.len() != n || !new.iter().all(|i| i.kind == kind && self.fresh(i)) {
            for i in new {
                if !self.ours.iter().any(|o| o.0.key == i.key) {
                    self.strays.push((i, what.to_string()))
                }
            }
            return vec![];
        }
        for i in &new {
            if !self.ours.iter().any(|o| o.0.key == i.key) {
                self.ours.push((i.clone(), what.to_string()))
            }
        }
        new
    }

    /// What the run may delete as `now` lists the card: its own items still there, each new to the card as listed now.
    fn deletable(&self, now: &[Item]) -> Vec<String> {
        (now.iter())
            .filter(|i| self.ours.iter().any(|o| o.0.key == i.key) && self.fresh(i))
            .map(|i| i.key.clone())
            .collect()
    }
}

/// The run's rules checked ([`checks`], on every window test run): what the clean-up says kept to the run's own.
static QUIET: AtomicBool = AtomicBool::new(false);

/// Says `s` (on stderr with `err`) unless the run's rules are being checked ([`QUIET`]).
fn say(err: bool, s: &str) {
    match (QUIET.load(Relaxed), err) {
        (true, _) => {}
        (false, true) => eprintln!("x5 camera window: {s}"),
        (false, false) => println!("  {s}"),
    }
}

/// A host's tool call (`Kid::call`, or a test's fake host): its whole answer, a result or an error.
type Call<'a> = &'a mut dyn FnMut(&str, Value) -> Value;

/// The album as `call`'s host lists it; Err: a listing refused (the camera recording, the album not listed in time).
fn album_by(call: Call) -> Result<Vec<Item>, String> {
    let mut v: Vec<Item> = vec![];
    loop {
        let r = call("album_list", json!({ "offset": v.len(), "limit": 500 }));
        if r["result"]["isError"] != false {
            return Err(format!("album_list: {r}"));
        }
        let l = data(&r);
        let items = l["items"].as_array().cloned().unwrap_or_default();
        v.extend(items.iter().map(Item::of));
        if l["more"] != true || items.is_empty() {
            return Ok(v);
        }
    }
}

/// The item a capture of the run's named (`name`, its key or URI) as `call`'s host lists it, looked for about 15 times
/// within `within` (a listing refused meanwhile, the camera recording or the card slow, is no listing yet): the run's
/// ([`Ledger::named`]). The name is kept first, so a listing that fails, panics or never shows it leaves it to the end
/// ([`Ledger::seen`], else said as never listed); one the card had at the start panics (never the run's).
fn claim_by(book: &Mutex<Ledger>, call: Call, name: &str, what: &str, within: Duration) -> Item {
    // kept first (an empty listing names nothing); its own statement: the lock is let go of before a panic below
    let _ = lock(book).named(&[], name, what);
    let end = Instant::now() + within;
    loop {
        let got = album_by(call).map(|now| lock(book).named(&now, name, what));
        match got {
            Ok(Ok(Some(i))) => return i,
            Ok(Err(e)) => panic!("{e}"),
            Ok(Ok(None)) | Err(_) if Instant::now() < end => {}
            Ok(Ok(None)) => panic!("{what}: {name} not listed (the end looks for it again)"),
            Err(e) => panic!("{what}: {name} not listed: {e} (the end looks for it again)"),
        }
        std::thread::sleep((within / 15).max(Duration::from_millis(10)))
    }
}

/// The capture of the run's still pending in `book` settled through `call`'s host as [`decide`] says, by the camera's
/// capture status `st` and what the agents' log said since the capture began (`said`): its item claimed by a host's
/// stop of it, or its recording stopped and the clip claimed (each name kept before any listing: [`claim_by`], within
/// `within`); else nothing claimed and the camera's recording, if any, left alone (said; the end counts a recording
/// left as wrong). It stays pending only while its recording's stop fails (the end tries again). What was done; none
/// with nothing pending.
fn settle_pending(
    book: &Mutex<Ledger>,
    call: Call,
    st: &Value,
    said: impl FnOnce(Mark) -> String,
    now: Instant,
    within: Duration,
) -> Option<Act> {
    let cap = st["capturing"] == true;
    let Some(p) = lock(book).pending.clone() else {
        if cap {
            say(true, "the camera records, not by the run: left alone")
        }
        return None;
    };
    let act = decide(&p, cap, st["capturing_for_s"].as_u64(), &said(p.mark), now);
    say(false, &format!("{} still pending: {act:?}", p.what));
    let name = match &act {
        Act::Claim(u) => Some(u.clone()),
        Act::Stop => {
            let r = call("capture_record", json!({ "action": "stop" }));
            assert_eq!(r["result"]["isError"], false, "{}: its stop: {r}", p.what);
            let v = data(&r);
            say(false, &format!("{} stopped: {v}", p.what));
            let n = v["key"].as_str().or(v["uri"].as_str()).map(String::from);
            if n.is_none() {
                say(true, &format!("{}: its clip unnamed: not claimed", p.what))
            }
            n
        }
        Act::Leave(why) => {
            say(true, &format!("{}: {why}", p.what));
            None
        }
    };
    {
        let mut b = lock(book);
        b.pending = None;
        b.settled.push((p.what.clone(), act.clone()));
    }
    if let Some(n) = name {
        let i = claim_by(book, call, &n, &p.what, within);
        let n = i.names().join(", ");
        say(false, &format!("{}: {n} ({} B), the run's", p.what, i.size));
    }
    Some(act)
}

/// The camera as the run found it.
#[derive(Clone, Debug)]
struct Start {
    mode: String,
    wb: Option<String>,
    album: Vec<Item>,
}

/// The mode the run may begin in, from `capture_status`'s answer `st`: idle, 360, plain Video or Photo, a mode x5desk
/// ran on an X5 (`X5_CAMERA_AGENT`'s rule); else what it found and why not.
fn start_mode(st: &Value) -> Result<String, String> {
    let m = st["mode"]["name"].as_str().unwrap_or("none");
    let label = st["mode"]["label"].as_str().unwrap_or(m);
    let why = if st["capturing"] != false {
        "it captures"
    } else if st["lens"] != "360" {
        "a single-lens mode"
    } else if !MODES.contains(&m) {
        "not plain Video or Photo"
    } else if st["mode"]["tested"] != true {
        "not a mode x5desk ran on an X5 (another firmware?)"
    } else {
        return Ok(m.to_string());
    };
    Err(format!(
        "the camera must start idle in plain Video or Photo, 360: it is in {label} ({m}), {why}"
    ))
}

/// A setting's value in a `capture_status` answer.
fn setting(st: &Value, k: &str) -> Option<String> {
    (st["settings"].as_array()?.iter()).find(|x| x["key"] == k)?["value"]
        .as_str()
        .map(String::from)
}

/// What the run's guard lets through besides the cases' own tools: the clean-up's delete of these keys (the run's
/// own, handed over by [`Rig::delete`] just before), its white balance set back.
#[derive(Debug, Default)]
struct Leave {
    delete: Vec<String>,
    set: Option<(String, String)>,
}

/// The tools the run calls that change nothing on the camera it does not set back or own: they read, capture what the
/// run then owns (`capture_photo`, `capture_record`), download or render into the agent folder, or look at a file.
const TOOLS: [&str; 16] = [
    "status",
    "camera_status",
    "camera_release",
    "capture_status",
    "capture_photo",
    "album_list",
    "album_download",
    "job_status",
    "job_wait",
    "export",
    "render_still",
    "file_info",
    "open_file",
    "seek",
    "set_view",
    "view_frame",
];

/// Whether the run may send tool call `name` with arguments `a` (every client's guard, `Kid::guard`): only the tools
/// it calls ([`TOOLS`]; an allowlist: a tool mcp adds later is refused), `camera_connect` only without an address
/// (USB, never Wi-Fi), `capture_mode` only to a mode the end sets back ([`MODES`]), `capture_record` only to start,
/// stop or wait; no delete but of the keys `leave` hands over (all of the card's files, nothing else asked), no setting
/// changed but the one it sets back.
fn allowed(name: &str, a: &Value, leave: &Leave) -> Result<(), String> {
    let only = |keys: &[&str]| {
        a.as_object()
            .is_none_or(|o| o.keys().all(|k| keys.contains(&k.as_str())))
    };
    let ok = match name {
        "camera_delete" => {
            let keys: Vec<&str> = (a["keys"].as_array().into_iter().flatten())
                .filter_map(|k| k.as_str())
                .collect();
            let all = only(&["keys", "downloaded_only"])
                && (a["downloaded_only"].is_null() || a["downloaded_only"] == false);
            !keys.is_empty() && all && keys.iter().all(|k| leave.delete.iter().any(|x| x == k))
        }
        "capture_set" => matches!(&leave.set, Some((k, v)) if only(&["key", "value"])
            && a["key"] == k.as_str() && a["value"] == v.as_str()),
        "camera_connect" => a.as_object().is_none_or(|o| o.is_empty()),
        "capture_mode" => only(&["mode"]) && MODES.iter().any(|m| a["mode"] == *m),
        "capture_record" => ["start", "stop", "wait"].iter().any(|x| a["action"] == *x),
        n => TOOLS.contains(&n),
    };
    match ok {
        true => Ok(()),
        false => Err(format!(
            "{name} {a}: not the run's (its tools only, USB, the modes it sets back, its own items' delete, a setting \
             set back)"
        )),
    }
}

/// What came of a case.
#[derive(Clone, Debug, PartialEq)]
enum Outcome {
    Passed,
    Failed(String),
    /// it ran, but did not reach what it was to show (not a failure): why
    Unreached(String),
    /// never begun: why
    NotRun(String),
}

/// What the run's end found ([`finish`]), for the summary.
#[derive(Debug, Default)]
struct End {
    /// what breaks the run's promises (it fails the run): a starting item gone or changed, an item of the run's left
    /// on the card, the mode or white balance not as it began, a recording left running, a step of the end that failed
    bad: Vec<String>,
    /// new items not the run's, left alone: said only
    strays: Vec<String>,
    /// how it leaves the camera
    camera: Vec<String>,
    /// the end got as far as storing this (else it was ended past its bound: nothing of it checked)
    done: bool,
}

/// What the run says at its end: each case's outcome and time, the card, the camera.
#[derive(Debug, Default)]
struct Summary {
    what: String,
    rows: Vec<(String, Outcome, f64)>,
    /// the run's items, and how many of them it deleted
    made: usize,
    deleted: usize,
    /// what the end found wrong ([`End::bad`], a process of the run's left running): the run fails
    bad: Vec<String>,
    /// new items not the run's, left alone ([`End::strays`])
    strays: Vec<String>,
    /// how it leaves the camera
    camera: Vec<String>,
    /// how long it took, s
    took: f64,
}

impl Summary {
    /// The cases that failed, and in the dry run (`strict`) those that did not reach what they were to show too.
    fn failed(&self, strict: bool) -> usize {
        (self.rows.iter())
            .filter(|r| {
                matches!(r.1, Outcome::Failed(_)) || strict && matches!(r.1, Outcome::Unreached(_))
            })
            .count()
    }

    /// Whether the run passed: no case failed (in the dry run, `strict`, each reached what it was to show) and the end
    /// found nothing wrong.
    fn passed(&self, strict: bool) -> bool {
        self.failed(strict) == 0 && self.bad.is_empty()
    }

    /// What the run's end found ([`finish`]); one that never stored it (ended past its bound) checked nothing: wrong.
    fn end(&mut self, e: End) {
        (self.bad, self.strays, self.camera) = (e.bad, e.strays, e.camera);
        if !e.done {
            self.bad.push(
                "the end did not finish: the card, the mode, the white balance and a recording unchecked".into(),
            )
        }
    }

    fn text(&self) -> String {
        let mut s = format!("x5 camera window: summary, on {}\n", self.what);
        let first = |e: &str| {
            let l = e.lines().next().unwrap_or_default();
            match l.char_indices().nth(240) {
                Some((i, _)) => format!("{}…", &l[..i]),
                None => l.to_string(),
            }
        };
        for (n, o, t) in &self.rows {
            let (w, why) = match o {
                Outcome::Passed => ("passed", String::new()),
                Outcome::Failed(e) => ("FAILED", format!(": {}", first(e))),
                Outcome::Unreached(e) => ("not reached", format!(": {}", first(e))),
                Outcome::NotRun(e) => ("not run", format!(": {}", first(e))),
            };
            match o {
                Outcome::NotRun(_) => s += &format!("  {n:<11} {w}{why}\n"),
                _ => s += &format!("  {n:<11} {w} in {t:.1} s{why}\n"),
            }
        }
        s += &format!(
            "  the card: {} items made by the run, {} deleted; {}\n",
            self.made,
            self.deleted,
            match self.bad.is_empty() {
                true => "nothing left behind or changed",
                false => "WRONG at the end (the run fails):",
            }
        );
        for l in &self.bad {
            s += &format!("    {l}\n")
        }
        if !self.strays.is_empty() {
            s += "  new on the card, not the run's (left alone):\n";
            for l in &self.strays {
                s += &format!("    {l}\n")
            }
        }
        for c in &self.camera {
            s += &format!("  the camera: {c}\n")
        }
        s += &format!(
            "  it took {:.0} s, {} its {} minutes\n",
            self.took,
            match self.took <= BUDGET.as_secs_f64() {
                true => "within",
                false => "OVER",
            },
            BUDGET.as_secs() / 60
        );
        let n = |f: fn(&Outcome) -> bool| self.rows.iter().filter(|r| f(&r.1)).count();
        s += &format!(
            "x5 camera window: {} passed, {} failed, {} not reached, {} not run; {} wrong at the end",
            n(|o| *o == Outcome::Passed),
            self.failed(false),
            n(|o| matches!(o, Outcome::Unreached(_))),
            n(|o| matches!(o, Outcome::NotRun(_))),
            self.bad.len(),
        );
        s
    }
}

/// The run's dirs, its camera's state and items, its processes.
pub struct Rig {
    cam: Cam,
    t: Tmp,
    /// the agents' dir: the window's `agents=`, the headless hosts' `mcp-dir=` (real) or `mcp-sim-dir=` (dry run)
    d: PathBuf,
    start: Mutex<Option<Start>>,
    book: Mutex<Ledger>,
    leave: Arc<Mutex<Leave>>,
    /// the tiers' `delete` on (the deletes of the run's own items)
    del: AtomicBool,
    /// every process the run started: pid, what, a window's `close=` file
    procs: Mutex<Vec<(u32, String, Option<PathBuf>)>>,
    /// the running case's processes, which its bound ends
    live: Mutex<Vec<Live>>,
    /// why the running case did not reach what it was to show
    unreached: Mutex<Option<String>>,
    /// the case before the clean-up failed
    failed: AtomicBool,
    /// the phase running ([`guarded`]; [`CASE`]): one past its bound is no longer it
    phase: AtomicU64,
    /// when the running phase's bound ends ([`guarded`]): the end's delete waits no longer than it leaves
    due: Mutex<Option<Instant>>,
    /// what the run's end found, for the summary
    end: Mutex<End>,
    /// the dry run's item taken by no capture of the run's (`x5guards`' stray): never the run's, left on the card
    stray: Mutex<Option<String>>,
    /// the dry run's `x5desk mcp`s slowed (`x5guards`' `x5cut`): their downloads at 0.03 MB/s, a gap of 4.4 s before
    /// each chunk, so none finishes a download kept from before while it runs
    slow: AtomicBool,
}

/// An `x5desk mcp` of the run's: its stdin's end when it drops, which ends its host in order (the camera released, a
/// recording it started stopped), then [`ended`].
struct Gk(Kid);

impl Deref for Gk {
    type Target = Kid;
    fn deref(&self) -> &Kid {
        &self.0
    }
}

impl DerefMut for Gk {
    fn deref_mut(&mut self) -> &mut Kid {
        &mut self.0
    }
}

impl Drop for Gk {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        ended(&mut self.0.c, Duration::from_secs(20));
    }
}

/// A window of the run's: its `close=` file when it drops (the hand-back, as every close of the hook's), then
/// [`ended`].
struct Gw(Win);

impl Deref for Gw {
    type Target = Win;
    fn deref(&self) -> &Win {
        &self.0
    }
}

impl DerefMut for Gw {
    fn deref_mut(&mut self) -> &mut Win {
        &mut self.0
    }
}

impl Drop for Gw {
    fn drop(&mut self) {
        if self.0.c.try_wait().ok().flatten().is_none() {
            let _ = std::fs::write(&self.0.close, b"");
        }
        ended(&mut self.0.c, END);
    }
}

/// Process `c` of the run's ended in order: waited for up to `d` (its own end under way), then SIGTERM and 5 s more
/// (an `x5desk mcp` ends its host so too); the inner drop's SIGKILL after that, which may leave the X5 to fall back to
/// its disk mode (said).
fn ended(c: &mut Child, d: Duration) -> Option<ExitStatus> {
    let wait = |c: &mut Child, d: Duration| {
        let end = Instant::now() + d;
        loop {
            match c.try_wait() {
                Ok(Some(s)) => return Some(s),
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
                _ => return None,
            }
        }
    };
    if let Some(s) = wait(c, d) {
        return Some(s);
    }
    // SAFETY: kill(2) on a child of this process that has not been reaped (try_wait saw it running)
    unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
    let s = wait(c, Duration::from_secs(5));
    if s.is_none() {
        eprintln!(
            "x5 camera window: pid {} still runs after SIGTERM: killed",
            c.id()
        );
    }
    s
}

/// Whether process `pid` still runs as a child of this process (not one reaped and its pid taken by another's).
fn ours(pid: u32) -> bool {
    !gone(pid) && ppid(pid) == Some(std::process::id())
}

/// A process of the run's: its pid and, for a window, its `close=` file.
type Live = (u32, Option<PathBuf>);

/// Processes `ps` ended together, those still children of this process (never another's: a pid reaped and reused),
/// each by its own end in order first: a window by its `close=` file (its hand-back, its host's end stopping an
/// agent's recording; it takes no signal in order: SIGTERM ends it at once), an `x5desk mcp` by SIGTERM (its host's
/// end); up to [`END`], the window's; then SIGKILL and up to [`KILL`]. Those still running after.
fn terminate(ps: &[Live]) -> Vec<u32> {
    let left = || -> Vec<u32> { ps.iter().map(|p| p.0).filter(|p| ours(*p)).collect() };
    let first = left();
    for (p, close) in ps.iter().filter(|p| first.contains(&p.0)) {
        let _ = match close {
            Some(c) => std::fs::write(c, b"").map_or(-1, |_| 0),
            // SAFETY: kill(2) on a child of this process (its parent checked just above)
            None => unsafe { libc::kill(*p as i32, libc::SIGTERM) },
        };
    }
    if first.is_empty() || until(END.as_secs_f64(), || left().is_empty()) {
        return vec![];
    }
    for p in left() {
        // SAFETY: kill(2) on a child of this process (its parent checked just above)
        unsafe { libc::kill(p as i32, libc::SIGKILL) };
    }
    until(KILL.as_secs_f64(), || left().is_empty());
    left()
}

/// The agents' download queue and its jobs kept in the agents' dir `d` (mcp's `host::kept`: `mcp-downloads`,
/// `mcp-jobs`, a save of either under way, their lock, a queue moved aside) removed, and in its agent folder each cut
/// download's data and sidecar (link's `<file>.part`, `<file>.part.todo`): the run's own downloads only (the dir is
/// the run's). A case a failure cuts leaves its download kept; the next host on `d` would run it on, and mcp refuses
/// a delete whose items one of them still wants, the whole request. Renders never carry over (`mcp-renders` and a
/// render's `.part`, which has no sidecar, left). What it removed.
fn forget(d: &Path) -> Vec<String> {
    let kept = [
        "mcp-downloads",
        "mcp-downloads.new",
        "mcp-downloads.bad",
        "mcp-jobs",
        "mcp-jobs.new",
        "mcp-downloads.lock",
    ];
    let mut gone: Vec<String> = (kept.into_iter())
        .filter(|n| std::fs::remove_file(d.join(n)).is_ok())
        .map(String::from)
        .collect();
    let agent = d.join("agent");
    for e in std::fs::read_dir(&agent).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        let Some(f) = n.strip_suffix(".part.todo") else {
            continue;
        };
        for p in [format!("{f}.part"), n.clone()] {
            if std::fs::remove_file(agent.join(&p)).is_ok() {
                gone.push(format!("agent/{p}"))
            }
        }
    }
    gone
}

/// The first of hook tokens `more` (after a comma) that names a camera, its files or an agents' dir other than the
/// run's own ([`Rig::window`], [`Rig::mcp`] set those): by the token's name, or a camera that is no USB one (Wi-Fi, a
/// webcam); a path in a token's value never counts.
fn foreign(more: &str) -> Option<&str> {
    let own = [
        "realcam",
        "msim",
        "replay",
        "ble",
        "webcam",
        "agents",
        "mcp-dir",
        "mcp-sim-dir",
    ];
    (more.split(',')).find(|t| {
        let (k, v) = t.split_once('=').unwrap_or((t, ""));
        own.contains(&k.trim()) || ["wireless", "webcam"].contains(&v.trim())
    })
}

/// Prints step `what` of a case begun at `t0`, with its time.
fn step(t0: Instant, what: &str) {
    println!("  {:>6.1} s: {what}", t0.elapsed().as_secs_f64());
}

/// The window's own camera connects, as it says them (`x5desk: camera <model> serial <serial> connected`).
fn connects(w: &Win) -> usize {
    (w.out().lines())
        .filter(|l| l.starts_with("x5desk: camera ") && l.ends_with(" connected"))
        .count()
}

/// The notes of a host's `camera_status` (its last ten).
fn notes(k: &mut Kid) -> Vec<String> {
    let c = k.ok("camera_status", json!({}));
    (c["notes"].as_array().into_iter().flatten())
        .filter_map(|n| n["text"].as_str().map(String::from))
        .collect()
}

/// The camera's clock minus the computer's as the host read it at the connect (`clock_offset_s`; up to 10 s for it).
fn offset(k: &mut Kid) -> Option<i64> {
    let mut o = None;
    until(10.0, || {
        o = k.ok("camera_status", json!({}))["clock_offset_s"].as_i64();
        o.is_some()
    });
    o
}

/// The notes of a host's that came after `before` (an earlier `camera_status`' last ten: `now`'s first ones are its
/// last ones) and tell of the camera's clock: set ("camera clock set to …", "camera clock …") or a sync that failed
/// ("time sync: …").
fn clock_notes(before: &[String], now: &[String]) -> Vec<String> {
    let o = (0..=before.len().min(now.len()))
        .rev()
        .find(|&n| now[..n] == before[before.len() - n..])
        .unwrap_or(0);
    (now[o..].iter())
        .filter(|n| n.starts_with("time sync") || n.contains("camera clock"))
        .cloned()
        .collect()
}

/// The URI of the recording a host's end, Disconnect or Stop said it stopped, last in `s`.
fn stopped_uri(s: &str) -> Option<String> {
    let at = s.rfind("stopped the recording this host started: ")?;
    let u = &s[at + "stopped the recording this host started: ".len()..];
    let u = u.split(['\n', ';']).next()?.trim();
    (!u.is_empty()).then(|| u.to_string())
}

/// The pictures the Capture screen's preview showed, as the hook said them (`x5desk: capture: preview: <n> …`).
fn pictures(o: &str) -> Vec<u64> {
    (o.lines())
        .filter_map(|l| l.strip_prefix("x5desk: capture: preview: "))
        .filter_map(|l| l.split(' ').next()?.parse().ok())
        .collect()
}

/// Whether the files at `a` and `b` hold the same bytes.
fn same(a: &Path, b: &Path) -> bool {
    let (Ok(mut x), Ok(mut y)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let (mut p, mut q) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    loop {
        let n = x.read(&mut p).unwrap();
        if n == 0 {
            return y.read(&mut q).unwrap() == 0;
        }
        if y.read_exact(&mut q[..n]).is_err() || p[..n] != q[..n] {
            return false;
        }
    }
}

/// How far a timed clip's real length may fall short of its seconds ([`short`]): its last frame's own length and the
/// camera's whole frames (33 ms at 30 fps) are well within it, and so is a first frame up to about half a second after
/// the camera says it records (on S9's run the X5's came about half a second before: 0.868 s of video for a stop sent
/// right after the host saw it capturing). The timer counting from the start's call, which S9's run showed, missed by
/// 2 s and more.
const SLACK: f64 = 0.5;

/// What is wrong with a timed clip of `secs` seconds whose video holds `len`: none when it holds them ([`SLACK`]).
fn short(len: f64, secs: f64) -> Option<String> {
    (len < secs - SLACK).then(|| {
        format!(
            "a {secs} s clip holds {len:.3} s of video, {:.3} s short (x5desk's timer cut it short)",
            secs - len
        )
    })
}

/// The length of the video track `file_info`'s answer `fi` lists, s.
fn vlen(fi: &Value) -> Option<f64> {
    (fi["mp4"]["tracks"].as_array().into_iter().flatten())
        .find(|t| t["handler"] == "vide")
        .and_then(|t| t["duration_s"].as_f64())
}

/// A timed clip of the run's (`secs`), its main file read by `file_info` (`fi`): its video's length said, and on the X5
/// what is wrong when it does not hold its seconds ([`short`]), said now and failing the case at its end, after the
/// rest of its evidence. The dry run's clips are no recordings: their length said only (x5player's synth stand-in's).
fn holds(r: &Rig, fi: &Value, secs: f64) -> Option<String> {
    let len = vlen(fi);
    match len {
        Some(l) => println!("  {}: {l:.3} s of video for its {secs} s", fi["path"]),
        None => println!("  {}: no video track's length", fi["path"]),
    }
    let e = match (r.real(), len) {
        (false, _) => None,
        (true, None) => Some(format!("no video track's length: {fi}")),
        (true, Some(l)) => short(l, secs),
    };
    if let Some(e) = &e {
        println!("  {e}: the case fails at its end")
    }
    e
}

/// The main file's `n` B against a fresh listing's `l` B after its download (`tl`: its trailer's length): the same or
/// a listing under the file said (the X5 lists a clip without its trailer right after its stop: S9's run); a file
/// smaller than the camera lists it is wrong.
fn listed_vs(l: u64, n: u64, tl: Option<u64>) -> Result<String, String> {
    let say = "a fresh listing after the download";
    match l.cmp(&n) {
        std::cmp::Ordering::Equal => Ok(format!("{say}: {l} B, the file's size")),
        std::cmp::Ordering::Less => Ok(format!(
            "{say}: {l} B, {} B under the file (its trailer {tl:?} B)",
            n - l
        )),
        std::cmp::Ordering::Greater => {
            Err(format!("{n} B, {} B smaller than {say} ({l} B)", l - n))
        }
    }
}

/// Two seek times inside a clip of `frames` frames at `fps`, within [0, its last frame's time] and apart by half of
/// that however short it is: a quarter and three quarters of the way, or 0.5 s and up to 5.5 s, half a second before
/// its last frame, in a longer one.
fn seeks(frames: u64, fps: f64) -> (f64, f64) {
    let last = frames.saturating_sub(1) as f64 / fps;
    let t1 = (last / 4.0).min(0.5);
    let t2 = (last * 3.0 / 4.0).max(last - 0.5).min(5.5);
    (t1, t2)
}

/// The length of file `p`'s Insta360 trailer (the camera's metadata, gyro, thumbnails at its end: its last 40 bytes are
/// the trailer's length, version 3 and the magic), none without one.
fn trailer_len(p: &Path) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p).ok()?;
    let n = f.metadata().ok()?.len();
    let mut b = [0u8; 40];
    f.seek(SeekFrom::Start(n.checked_sub(78)? + 38)).ok()?;
    f.read_exact(&mut b).ok()?;
    let le = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as u64;
    let ok = &b[8..] == b"8db42d694ccc418790edff439fe026bf" && le(4) == 3;
    Some(le(0)).filter(|t| ok && (78..=n).contains(t))
}

/// The listed size of item `key` (a clip of the run's, `first` B as listed at its capture's answer, `at`) from fresh
/// listings about `after` seconds after that answer, said only: a host lists the album only at a connect or when the
/// camera tells of a change, so each is a release and a connect of `k`'s headless host (S9's run: right after the
/// stop the X5 listed its clips without their trailers, which came with the download).
fn listed_over(r: &Rig, k: &mut Kid, key: &str, first: u64, at: Instant, after: &[f64]) {
    let mut v = vec![format!("{first} B at its answer")];
    for &s in after {
        std::thread::sleep(Duration::from_secs_f64(s).saturating_sub(at.elapsed()));
        let rel = k.call("camera_release", json!({}));
        if rel["result"]["isError"] != false {
            v.push(format!("its release refused: {rel}"));
            break;
        }
        r.connect(k);
        let t = at.elapsed().as_secs_f64();
        v.push(match r.album(k).into_iter().find(|i| i.key == key) {
            Some(i) => format!("{} B {t:.1} s after", i.size),
            None => format!("not listed {t:.1} s after"),
        });
    }
    println!("  its listed size: {}", v.join("; "));
}

/// A done download's files (`job_wait`'s answer): their paths, each checked whole at the size its answer names.
fn files(r: &Value) -> Vec<PathBuf> {
    let f = r["files"]
        .as_array()
        .unwrap_or_else(|| panic!("no files: {r}"));
    assert!(!f.is_empty(), "{r}");
    (f.iter())
        .map(|f| {
            let p = PathBuf::from(f["path"].as_str().unwrap());
            let n = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            assert_eq!(Some(n), f["total_bytes"].as_u64(), "{}", p.display());
            p
        })
        .collect()
}

impl Rig {
    fn new(cam: Cam, t: Tmp) -> Rig {
        let d = t.d.clone();
        Rig {
            cam,
            t,
            d,
            start: Mutex::new(None),
            book: Mutex::new(Ledger::default()),
            leave: Arc::default(),
            del: AtomicBool::new(false),
            procs: Mutex::default(),
            live: Mutex::default(),
            unreached: Mutex::new(None),
            failed: AtomicBool::new(false),
            phase: AtomicU64::new(0),
            due: Mutex::default(),
            end: Mutex::default(),
            stray: Mutex::default(),
            slow: AtomicBool::new(false),
        }
    }

    /// Whole seconds left of the running phase's bound after `keep` for what follows in it ([`left_of`]).
    fn left(&self, keep: Duration) -> u64 {
        left_of(*lock(&self.due), keep)
    }

    /// The agents' kept downloads forgotten ([`forget`]) once no process of the run's runs (none holds their lock or
    /// saves them again); else left, said.
    fn forget(&self) {
        let alive: Vec<u32> = (lock(&self.procs).iter())
            .map(|p| p.0)
            .filter(|p| ours(*p))
            .collect();
        if !alive.is_empty() {
            say(
                true,
                &format!("the agents' kept downloads left: pids {alive:?} of the run's still run"),
            );
            return;
        }
        let gone = forget(&self.d);
        if !gone.is_empty() {
            say(
                false,
                &format!("the agents' kept downloads forgotten: {}", gone.join(", ")),
            )
        }
    }

    /// A phase past its bound starts no more processes: its thread, left to end by itself, reaches nothing.
    fn going(&self) {
        assert_eq!(
            CASE.get(),
            self.phase.load(Relaxed),
            "past its bound: no more processes"
        );
    }

    fn real(&self) -> bool {
        self.cam == Cam::Real
    }

    /// An endpoint of the run's, in its dir.
    fn ep(&self, n: &str) -> PathBuf {
        self.t.sock(n)
    }

    /// The tiers its hosts have now ([`TIERS`], with `delete` while the run deletes its own items).
    fn tiers_now(&self) -> String {
        match self.del.load(Relaxed) {
            true => format!("{TIERS},delete"),
            false => TIERS.into(),
        }
    }

    /// The tiers with `delete` or without: the agents' tiers file (read by the window's host and the real run's
    /// headless hosts, every 2 s; replaced whole, by a rename, so no read finds it empty), and the dry run's
    /// environment for the hosts started next.
    fn tiers(&self, delete: bool) {
        self.del.store(delete, Relaxed);
        let (p, tmp) = (self.d.join("mcp"), self.d.join("mcp.tmp"));
        std::fs::write(&tmp, format!("tiers = {}\n", self.tiers_now())).unwrap();
        std::fs::rename(&tmp, &p).unwrap();
    }

    /// Process `pid` started (`close`: a window's `close=` file): the run's, and the running case's.
    fn spawned(&self, pid: u32, what: String, close: Option<PathBuf>) {
        lock(&self.procs).push((pid, what, close.clone()));
        lock(&self.live).push((pid, close));
    }

    /// The guard of every client of the run's ([`allowed`], with what the clean-up hands over now).
    fn guard(&self) -> Guard {
        let l = self.leave.clone();
        Arc::new(move |n: &str, a: &Value| allowed(n, a, &lock(&l)))
    }

    /// An `x5desk mcp` on endpoint `ep` (`more`: more of its hook's tokens, after a comma): real, with `realcam` and
    /// its files and tiers in the agents' dir (`mcp-dir=`); dry, `--sim` on the simulated camera there
    /// (`mcp-sim-dir=`). A 2025-11-25 client, guarded.
    fn mcp(&self, ep: &Path, more: &str) -> Gk {
        assert_eq!(foreign(more), None, "{more}: the run's camera is its own");
        self.going();
        let c = match self.cam {
            Cam::Real => {
                let mut c =
                    (self.t).cmd(ep, &format!("realcam,mcp-dir={}{more}", self.d.display()));
                c.arg("mcp");
                c
            }
            Cam::Sim => {
                let slow = match self.slow.load(Relaxed) {
                    true => ",mcp-sim-rate=0.03",
                    false => "",
                };
                let d = self.d.display();
                let mut c = (self.t).cmd(ep, &format!("mcp-sim-dir={d}{slow}{more}"));
                c.env("X5DESK_MCP_TIERS", self.tiers_now())
                    .args(["mcp", "--sim"]);
                c
            }
        };
        let mut k = Kid::spawn(c);
        k.guard = Some(self.guard());
        self.spawned(k.pid(), format!("x5desk mcp on {}", ep.display()), None);
        let mut k = Gk(k);
        k.init();
        k
    }

    /// The window `name` on endpoint `ep`, its agents' dir `agents` (`agents=`, its tiers file there), closed by
    /// `<agents>/close`; its camera the X5 (`realcam`) or the simulated one in the agents' dir (`msim=`); `more` more
    /// of the hook's tokens (one of them `camera` or `capture`, so a real run follows the USB bus); its output in
    /// `<t>/<name>.log`. A press an earlier window left untaken (`<t>/press`) is gone first: never this one's.
    fn window(&self, name: &str, ep: &Path, agents: &Path, more: &str) -> Gw {
        assert_eq!(foreign(more), None, "{more}: the run's camera is its own");
        self.going();
        let cam = match self.cam {
            Cam::Real => "realcam".to_string(),
            Cam::Sim => format!("msim={}", self.d.display()),
        };
        let close = agents.join("close");
        let _ = std::fs::remove_file(&close);
        for p in ["press", "press.tmp"] {
            let _ = std::fs::remove_file(self.t.t.join(p));
        }
        let test = format!(
            "agents={},{cam},close={}{more}",
            agents.display(),
            close.display()
        );
        assert!(self.real() || !test.contains("realcam"), "{test}");
        let log = self.t.t.join(format!("{name}.log"));
        let f = std::fs::File::create(&log).unwrap();
        let mut c = self.t.cmd(ep, &test);
        let c = c
            .stdin(Stdio::null())
            .stdout(f.try_clone().unwrap())
            .stderr(f)
            .spawn()
            .unwrap();
        println!("  window {name}: pid {}", c.id());
        self.spawned(c.id(), format!("window {name}"), Some(close.clone()));
        Gw(Win { c, log, close })
    }

    /// Says how to put the X5 into USB app mode (it leaves it after about 15 s without a session, or when its mode is
    /// changed on the camera), once a wait (`told`).
    fn tell(&self, told: &mut bool) {
        if !std::mem::replace(told, true) {
            eprintln!(
                "x5 camera window: no X5 in USB app mode: choose Android App on the X5's USB menu (the run waits)"
            );
        }
    }

    /// Whether `k`'s host sees the X5 in USB app mode (or connected) within `secs`, saying meanwhile how to put it so.
    fn plugged(&self, k: &mut Kid, secs: f64) -> bool {
        let (t, mut told) = (Instant::now(), false);
        loop {
            let s = k.ok("status", json!({}));
            if s["camera"]["usb"] == "app mode" || s["camera"]["connection"] == "on" {
                return true;
            }
            if t.elapsed().as_secs_f64() > secs {
                return false;
            }
            if t.elapsed() > Duration::from_secs(2) {
                self.tell(&mut told)
            }
            std::thread::sleep(Duration::from_millis(250))
        }
    }

    /// [`Rig::plugged`] within 60 s, else the case fails.
    fn ready(&self, k: &mut Kid) {
        assert!(
            self.plugged(k, 60.0),
            "no X5 in USB app mode: choose Android App on the X5's USB menu"
        );
    }

    /// The camera connected through `k` (an agent's connect, no address): its answer. A claim another process lets
    /// go of a moment late ("in use"), or the X5 not in app mode (said), is tried again, up to 60 s.
    fn connect(&self, k: &mut Kid) -> Value {
        let (end, mut told) = (Instant::now() + Duration::from_secs(60), false);
        loop {
            let r = k.call_in("camera_connect", json!({}), 60);
            if r["result"]["isError"] == false {
                let v = data(&r);
                assert_eq!(v["connection"], "on", "{v}");
                return v;
            }
            let e = error(&r);
            let again =
                e.contains("in use") || e.contains("app mode") || e.contains("still connecting");
            assert!(
                again && Instant::now() < end,
                "camera_connect: {e} (another app connected to the X5, x5desk's own window?)"
            );
            if e.contains("app mode") {
                self.tell(&mut told)
            }
            std::thread::sleep(Duration::from_secs(1))
        }
    }

    /// Until `k`'s host has the camera on (the window's own connect), up to 60 s.
    fn on(&self, k: &mut Kid, w: &Win) {
        let (t, mut told) = (Instant::now(), false);
        loop {
            let s = k.ok("status", json!({}));
            if s["camera"]["connection"] == "on" {
                return;
            }
            assert!(
                t.elapsed() < Duration::from_secs(60),
                "the window's camera not connected: {s}\n{}",
                w.out()
            );
            if s["camera"]["usb"] != "app mode" && t.elapsed() > Duration::from_secs(2) {
                self.tell(&mut told)
            }
            std::thread::sleep(Duration::from_millis(250))
        }
    }

    /// The camera's album as `k`'s host lists it (which must succeed).
    fn album(&self, k: &mut Kid) -> Vec<Item> {
        album_by(&mut |n, a| k.call(n, a)).unwrap_or_else(|e| panic!("{e}"))
    }

    /// A capture of the run's begins through `k` (`rec`: a recording): the album before it and the agents' log's
    /// place kept ([`Pending`]); its call goes out next ([`Rig::start`]). Refused (the case fails) while one of the
    /// run's is still unsettled: that one is left for the end ([`Ledger::begin`]).
    fn pending(&self, k: &mut Kid, what: &str, rec: bool) {
        let held = lock(&self.book).pending.as_ref().map(|o| o.what.clone());
        if let Some(o) = held {
            panic!("{what}: {o} still unsettled (for the end): no capture of the run's meanwhile")
        }
        let before = self.album(k);
        let p = Pending {
            before,
            what: what.into(),
            rec,
            mark: mark(&self.d),
            sent: Instant::now(),
            ok: None,
        };
        let r = lock(&self.book).begin(p);
        r.unwrap_or_else(|e| panic!("{e}"))
    }

    /// The pending capture's call `name` (`args`) through `k`, answered within `secs`: its answer, which must succeed;
    /// the capture begun then ([`Pending::ok`]: the end may stop its recording). Refused or unanswered, the case fails
    /// and its outcome is not known: its item is claimed only by a host's stop of it ([`decide`]).
    fn start(&self, k: &mut Kid, name: &str, args: Value, secs: u64) -> Value {
        if let Some(p) = &mut lock(&self.book).pending {
            p.sent = Instant::now()
        }
        let r = k.call_in(name, args, secs);
        assert_eq!(r["result"]["isError"], false, "{name}: {r}");
        if let Some(p) = &mut lock(&self.book).pending {
            p.ok = Some(Instant::now())
        }
        data(&r)
    }

    /// The item a capture of the run's named (`name`, its key or URI) as `k` lists it (up to 15 s): the run's. The
    /// name kept first: not listed by then (or a listing refused), the end claims it once listed ([`claim_by`]).
    fn claim(&self, k: &mut Kid, name: &str, what: &str) -> Item {
        claim_by(
            &self.book,
            &mut |n, a| k.call(n, a),
            name,
            what,
            Duration::from_secs(15),
        )
    }

    /// The capture under way ended, settled first (a claim that fails keeps the name for the end, not the capture):
    /// its item the run's by the name `name` (an answer's, a host's log's), else (a photo whose answer named no file,
    /// read right after it) the one new item of its kind since it began, as `k` lists it.
    fn ended_capture(&self, k: &mut Kid, name: Option<&str>) -> Option<Item> {
        let p = lock(&self.book).pending.take()?;
        let it = match name {
            Some(n) => Some(self.claim(k, n, &p.what)),
            None => {
                let now = self.album(k);
                let kind = if p.rec { "video" } else { "photo" };
                let got = lock(&self.book).diff(&p.before, &now, 1, kind, &p.what);
                got.into_iter().next()
            }
        };
        if let Some(i) = &it {
            println!(
                "  {}: {} ({} B), the run's",
                p.what,
                i.names().join(", "),
                i.size
            );
        }
        it
    }

    /// A photo of the run's through `k` (PHOTO_SINGLE, no self-timer): its item.
    fn photo(&self, k: &mut Kid, what: &str) -> Item {
        k.ok("capture_mode", json!({ "mode": "PHOTO_SINGLE" }));
        self.pending(k, what, false);
        let v = self.start(k, "capture_photo", json!({ "self_timer": false }), 150);
        match v["key"].as_str().or(v["uri"].as_str()) {
            Some(n) => self.ended_capture(k, Some(n)).unwrap(),
            None => (self.ended_capture(k, None)).unwrap_or_else(|| {
                panic!(
                    "{what}: no photo named, nor one new photo alone in the album right after: {v}"
                )
            }),
        }
    }

    /// A clip of `s` seconds of the run's through `k` (VIDEO_NORMAL; the timed start's call waits for its clip): its
    /// item.
    fn clip(&self, k: &mut Kid, s: u64, what: &str) -> Item {
        k.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        self.pending(k, what, true);
        let v = self.start(
            k,
            "capture_record",
            json!({ "action": "start", "seconds": s }),
            s + 90,
        );
        let n = (v["key"].as_str().or(v["uri"].as_str()))
            .unwrap_or_else(|| panic!("{what}: no clip named: {v}"))
            .to_string();
        self.ended_capture(k, Some(&n)).unwrap()
    }

    /// A recording of the run's begun through `k` with no duration (VIDEO_NORMAL): stopped by what the case does, its
    /// item claimed then ([`Rig::ended_capture`]), or by the clean-up ([`stop_ours`]).
    fn record(&self, k: &mut Kid, what: &str) {
        k.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        self.pending(k, what, true);
        let v = self.start(k, "capture_record", json!({ "action": "start" }), 30);
        assert_eq!(v["capturing"], true, "{what}: {v}");
    }

    /// The run's own items `keys` deleted through `k` (a host with the delete tier), its answer within `secs`: only
    /// those the ledger lets go of as listed now, handed to the guard for this call alone. Its answer, its time, the
    /// files it named; none when none of them is the run's on the card now; Err: the request refused (none deleted, or
    /// some: the next listing shows which).
    fn try_delete(
        &self,
        k: &mut Kid,
        keys: &[String],
        secs: u64,
    ) -> Result<Option<(Value, Duration, usize)>, String> {
        let now = self.album(k);
        let ok = lock(&self.book).deletable(&now);
        let keys: Vec<String> = (keys.iter()).filter(|x| ok.contains(x)).cloned().collect();
        if keys.is_empty() {
            return Ok(None);
        }
        let uris = (now.iter())
            .filter(|i| keys.contains(&i.key))
            .map(|i| i.uris.len())
            .sum();
        // handed over for this call; taken back however it ends
        struct Back<'a>(&'a Mutex<Leave>);
        impl Drop for Back<'_> {
            fn drop(&mut self) {
                lock(self.0).delete.clear()
            }
        }
        lock(&self.leave).delete = keys.clone();
        let back = Back(&self.leave);
        let t = Instant::now();
        let r = k.call_in("camera_delete", json!({ "keys": keys }), secs);
        let took = t.elapsed();
        drop(back);
        if r["result"]["isError"] != false {
            let why = match r["result"]["isError"] == true {
                true => error(&r),
                false => r.to_string(),
            };
            return Err(format!("camera_delete of {keys:?}: {why}"));
        }
        let v = data(&r);
        let done: Vec<String> = (v["deleted"].as_array().into_iter().flatten())
            .filter_map(|d| d["key"].as_str().map(String::from))
            .collect();
        lock(&self.book).gone.extend(done);
        Ok(Some((v, took, uris)))
    }

    /// [`Rig::try_delete`], which must delete.
    fn delete(&self, k: &mut Kid, keys: &[String], secs: u64) -> (Value, Duration, usize) {
        match self.try_delete(k, keys, secs) {
            Ok(Some(x)) => x,
            Ok(None) => panic!("nothing of the run's to delete"),
            Err(e) => panic!("{e}"),
        }
    }

    /// The case did not reach what it was to show: said in the summary; a failure in the dry run only.
    fn unreached(&self, why: &str) {
        println!("  not reached: {why}");
        let mut u = lock(&self.unreached);
        *u = Some(match u.take() {
            Some(w) => format!("{w}; {why}"),
            None => why.to_string(),
        });
    }
}

/// Runs `f` on a thread of its own within `bound`: its outcome and time. Past the bound the processes it started are
/// ended ([`terminate`]), so what it waits on fails, and its thread starts no more ([`CASE`]); it gets [`GRACE`] to
/// come back, else it is left (it reaches nothing then).
fn guarded(r: &Arc<Rig>, name: &str, bound: Duration, f: fn(&Rig)) -> (Outcome, f64) {
    *lock(&r.unreached) = None;
    let g = r.phase.fetch_add(1, Relaxed) + 1;
    let t = Instant::now();
    *lock(&r.due) = Some(t + bound);
    let (tx, rx) = mpsc::channel();
    let rr = r.clone();
    let th = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            CASE.set(g);
            let x = std::panic::catch_unwind(AssertUnwindSafe(|| f(&rr)));
            let _ = tx.send(x.map_err(|p| panicked(&*p)));
        })
        .unwrap();
    let res = match rx.recv_timeout(bound) {
        Ok(x) => Some(x),
        Err(_) => {
            r.phase.fetch_add(1, Relaxed);
            eprintln!(
                "x5 camera window: {name} past its bound of {} s: its processes ended",
                bound.as_secs()
            );
            let live = lock(&r.live).clone();
            terminate(&live);
            rx.recv_timeout(GRACE).ok().map(|x| {
                Err(format!(
                    "past its bound of {} s ({})",
                    bound.as_secs(),
                    x.err().unwrap_or_default()
                ))
            })
        }
    };
    let res = match res {
        Some(x) => {
            let _ = th.join();
            x
        }
        None => Err(format!(
            "past its bound of {} s, and stuck after its processes ended: left running (it starts nothing more)",
            bound.as_secs()
        )),
    };
    let o = match res {
        Ok(()) => match lock(&r.unreached).take() {
            Some(w) => Outcome::Unreached(w),
            None => Outcome::Passed,
        },
        Err(e) => Outcome::Failed(e),
    };
    (o, t.elapsed().as_secs_f64())
}

/// Whole seconds a call may wait in a phase whose bound ends `due` (none: mcp's longest, 900 s), `keep` kept for what
/// follows it in the phase; at least 5.
fn left_of(due: Option<Instant>, keep: Duration) -> u64 {
    let d = due.map_or(Duration::from_secs(900), |d| {
        d.saturating_duration_since(Instant::now())
    });
    d.saturating_sub(keep).as_secs().max(5)
}

/// A case's bound with `left` of the budget, its own `b` at most: what is left after what may follow it ([`TAIL`]);
/// none below [`LEAST`] (it does not run).
fn case_bound(left: Duration, b: Duration) -> Option<Duration> {
    let room = left.saturating_sub(TAIL);
    (room >= LEAST).then(|| b.min(room))
}

/// The clean-up's bound after a case with `left` of the budget: [`AFTER`], what the case's bound kept for it; at least
/// 30 s (the camera's state goes before the 15 minutes, said by the summary).
fn after_bound(left: Duration) -> Duration {
    (left.saturating_sub(OVERRUN + FINISH + OVERRUN + LAST))
        .min(AFTER)
        .max(Duration::from_secs(30))
}

/// The end's bound with `left` of the budget: [`FINISH`], what the bounds before kept for it; at least 60 s.
fn finish_bound(left: Duration) -> Duration {
    (left.saturating_sub(OVERRUN + LAST))
        .min(FINISH)
        .max(Duration::from_secs(60))
}

/// The real run's dir `d`: absolute, new, empty or an earlier run's ([`MARK`]), cleared and marked, kept afterwards.
fn scratch(d: &Path) -> Result<Tmp, String> {
    if !d.is_absolute() {
        return Err("not an absolute path".into());
    }
    // its paths go into the hook's comma-separated tokens (`agents=`, `mcp-dir=`, `close=`)
    if d.to_string_lossy().contains(',') {
        return Err("a path with a comma: give another dir".into());
    }
    if d.exists() {
        let mut r = std::fs::read_dir(d).map_err(|e| e.to_string())?.peekable();
        if r.peek().is_some() {
            if !d.join(MARK).exists() {
                return Err(format!(
                    "not empty and not a dir of this run's (no {MARK}): give a new or empty dir"
                ));
            }
            for e in r.flatten() {
                let p = e.path();
                let _ = match e.file_type().is_ok_and(|t| t.is_dir()) {
                    true => std::fs::remove_dir_all(&p),
                    false => std::fs::remove_file(&p),
                };
            }
        }
    }
    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    std::fs::write(d.join(MARK), b"").map_err(|e| e.to_string())?;
    Ok(Tmp::at(d.to_path_buf(), true))
}

/// The run on camera `cam` (real: in scratch dir `dir`; dry: in a temp dir), its cases as `X5_WINDOW_CASES`
/// (`only`) narrows them; fails (a panic) if a case failed.
pub fn run(cam: Cam, dir: Option<PathBuf>, only: Option<&str>) {
    let t0 = Instant::now();
    // on the X5 a name not its own fails the run (before the camera is reached): it never passes having run less
    if let Some(e) = unknown(only, cam == Cam::Real) {
        panic!("{e}")
    }
    // nothing to run (the dry run's caller names some): no camera reached
    if !CASES.iter().any(|c| wanted(only, c.0)) && !(cam == Cam::Sim && wanted(only, GUARDS)) {
        println!(
            "x5 camera window: X5_WINDOW_CASES={} names none of its cases",
            only.unwrap_or("")
        );
        return;
    }
    let t = match (cam, dir) {
        (Cam::Real, Some(d)) => {
            scratch(&d).unwrap_or_else(|e| panic!("X5_CAMERA_WINDOW={}: {e}", d.display()))
        }
        (Cam::Real, None) => panic!("X5_CAMERA_WINDOW: no dir"),
        (Cam::Sim, _) => Tmp::new("x5"),
    };
    let r = Arc::new(Rig::new(cam, t));
    let what = match cam {
        Cam::Real => "a real X5 over USB",
        Cam::Sim => "the simulated camera (the dry run)",
    };
    println!("x5 camera window: on {what}, in {}", r.t.t.display());
    let mut s = Summary {
        what: what.into(),
        ..Default::default()
    };
    let (o, secs) = guarded(&r, "begin", BEGIN, begin);
    println!("x5 camera window: begin: {o:?} in {secs:.1} s");
    let began = o == Outcome::Passed;
    s.rows.push(("begin".into(), o, secs));
    if cam == Cam::Sim && began && wanted(only, GUARDS) {
        println!("x5 camera window: {GUARDS}");
        let t = Instant::now();
        let o = match std::panic::catch_unwind(AssertUnwindSafe(|| guards(&r))) {
            Ok(()) => Outcome::Passed,
            Err(p) => Outcome::Failed(panicked(&*p)),
        };
        let secs = t.elapsed().as_secs_f64();
        println!("x5 camera window: {GUARDS}: {o:?} in {secs:.1} s");
        s.rows.push((GUARDS.into(), o, secs));
    }
    // the budget: a phase gets at most what is left of it after what may follow it, each with its overrun
    let deadline = t0 + BUDGET;
    let left = || deadline.saturating_duration_since(Instant::now());
    for (name, f, b) in CASES {
        if !wanted(only, name) {
            continue;
        }
        if !began {
            s.rows.push((
                name.into(),
                Outcome::NotRun("the run did not begin".into()),
                0.0,
            ));
            continue;
        }
        // a capture of the run's the clean-up could not settle: left for the end, no case meanwhile
        let held = lock(&r.book).pending.as_ref().map(|p| p.what.clone());
        if let Some(w) = held {
            let why = format!("{w} left unsettled by the clean-up: for the end");
            s.rows.push((name.into(), Outcome::NotRun(why), 0.0));
            continue;
        }
        let Some(bound) = case_bound(left(), Duration::from_secs(b)) else {
            let why = "the run's 15 minutes were spent".into();
            s.rows.push((name.into(), Outcome::NotRun(why), 0.0));
            continue;
        };
        println!("x5 camera window: {name}");
        let (o, secs) = guarded(&r, name, bound, f);
        println!("x5 camera window: {name}: {o:?} in {secs:.1} s");
        r.failed.store(matches!(o, Outcome::Failed(_)), Relaxed);
        s.rows.push((name.into(), o, secs));
        let (o, secs) = guarded(&r, "after", after_bound(left()), after);
        if o != Outcome::Passed {
            s.rows.push((format!("{name}+"), o, secs));
        }
    }
    let (o, secs) = guarded(&r, "finish", finish_bound(left()), finish);
    s.rows.push(("finish".into(), o, secs));
    s.end(std::mem::take(&mut *lock(&r.end)));
    let b = lock(&r.book);
    (s.made, s.deleted) = (b.ours.len(), b.gone.len());
    for (n, w) in &b.names {
        s.bad.push(format!(
            "{n} ({w}): named by the run's capture, never listed: it may be on the card"
        ))
    }
    // the dry run's stray (`x5guards`): never the run's, said at the end as new and left on the card
    if let Some(k) = lock(&r.stray).clone() {
        let said = s.strays.iter().any(|l| l.starts_with(&format!("{k} (")));
        if b.ours.iter().any(|o| o.0.key == k) || !said {
            s.bad.push(format!(
                "the dry run's stray {k}: claimed by the run, or not said at the end as new and left alone"
            ))
        }
    }
    drop(b);
    if cam == Cam::Sim && s.made != s.deleted {
        s.bad.push(format!(
            "the dry run made {} items and deleted {}",
            s.made, s.deleted
        ))
    }
    // every process the run started: ended (its own; never another's pid)
    let procs = lock(&r.procs).clone();
    let alive: Vec<u32> = procs.iter().map(|p| p.0).filter(|p| ours(*p)).collect();
    let live: Vec<Live> = (procs.iter())
        .filter(|p| alive.contains(&p.0))
        .map(|p| (p.0, p.2.clone()))
        .collect();
    let stuck = terminate(&live);
    for p in procs.iter().filter(|p| alive.contains(&p.0)) {
        s.bad.push(format!(
            "{} (pid {}) still ran at the end: {}",
            p.1,
            p.0,
            match stuck.contains(&p.0) {
                true => "could not be ended",
                false => "ended now",
            }
        ))
    }
    s.camera.push(format!(
        "let go of by all {} processes the run started{}",
        procs.len(),
        if alive.is_empty() { ", each ended" } else { "" }
    ));
    s.took = t0.elapsed().as_secs_f64();
    println!("{}", s.text());
    let strict = cam == Cam::Sim;
    assert!(
        s.passed(strict),
        "x5 camera window: {} failed{}, {} wrong at the end (above)",
        s.failed(strict),
        if strict { " or not reached" } else { "" },
        s.bad.len()
    );
}

/// The run's start: the X5 in app mode (up to 20 s), connected once headless (an agent's connect, no clock), its state
/// read and kept: mode, white balance, album. It goes on only with the camera idle in plain Video or Photo, 360.
fn begin(r: &Rig) {
    r.tiers(false);
    let e = r.ep("e0");
    let mut h = r.mcp(&e, "");
    h.kind("headless", 30.0);
    assert!(
        r.plugged(&mut h, 20.0),
        "no X5 in USB app mode within 20 s: choose Android App on the X5's USB menu, then start the run again"
    );
    let c = r.connect(&mut h);
    println!(
        "  {} firmware {}, battery {} %",
        c["model"], c["firmware"], c["battery_percent"]
    );
    let st = h.ok("capture_status", json!({}));
    let mode = start_mode(&st).unwrap_or_else(|e| {
        let _ = h.ok("camera_release", json!({}));
        panic!("{e}: the run changed nothing; set the camera so, then start it again")
    });
    let wb = setting(&st, "white_balance");
    // room for the run's clips (up to about 80 s of video)
    match st["remaining_video_s"].as_u64() {
        Some(s) if r.real() => assert!(
            s >= 150,
            "{s} s of video left on the card: the run records up to about 80 s"
        ),
        None if r.real() => {
            println!("  the camera says nothing of the video time left: not checked")
        }
        _ => {}
    }
    let album = r.album(&mut h);
    println!(
        "  the camera: {mode}, white balance {}, {} items on the card",
        wb.as_deref().unwrap_or("none"),
        album.len()
    );
    *lock(&r.book) = Ledger::new(album.clone());
    *lock(&r.start) = Some(Start { mode, wb, album });
    h.ok("camera_release", json!({}));
    assert!(h.close().success(), "{}", h.stderr());
}

/// After a case: its processes ended (their drops did; any a case past its bound left, now), and after a failed case
/// or with a capture of the run's still open, the downloads it left kept forgotten ([`Rig::forget`]: no later host
/// runs them on, nor has a delete of their items refused) and the camera made idle and released ([`settle`]).
fn after(r: &Rig) {
    let live = std::mem::take(&mut *lock(&r.live));
    terminate(&live);
    let open = lock(&r.book).pending.is_some();
    if r.failed.load(Relaxed) || open {
        r.forget();
        settle(r)
    }
}

/// The camera released after a failed case: a capture of the run's still pending settled ([`stop_ours`]), what the
/// run's captures named and a listing now shows claimed; a recording not the run's left alone (said).
fn settle(r: &Rig) {
    let e = r.ep("es");
    let mut h = r.mcp(&e, "");
    h.kind("headless", 30.0);
    r.ready(&mut h);
    r.connect(&mut h);
    stop_ours(r, &mut h);
    let now = r.album(&mut h);
    let bad = lock(&r.book).seen(&now);
    for b in bad {
        eprintln!("x5 camera window: {b}")
    }
    h.ok("camera_release", json!({}));
    assert!(h.close().success(), "{}", h.stderr());
}

/// Through `h`, a capture of the run's still pending settled as [`decide`] says: its item claimed by a host's stop of
/// it, or its recording stopped and the clip claimed; otherwise nothing claimed and the camera's recording, if any,
/// left alone (said; the end counts a recording left as wrong).
fn stop_ours(r: &Rig, h: &mut Gk) {
    let st = h.ok("capture_status", json!({}));
    let call = &mut |n: &str, a: Value| h.call(n, a);
    let within = Duration::from_secs(15);
    settle_pending(
        &r.book,
        call,
        &st,
        |m| since(&r.d, m),
        Instant::now(),
        within,
    );
}

/// The end's steps, each on its own: one that fails (a panic, said by the panic hook) is kept for the summary, the next
/// still runs.
#[derive(Default)]
struct Steps(Vec<String>);

impl Steps {
    fn run(&mut self, what: &str, f: impl FnOnce()) {
        if let Err(p) = std::panic::catch_unwind(AssertUnwindSafe(f)) {
            let m = panicked(&*p);
            let m = format!(
                "the end's {what} failed: {}",
                m.lines().next().unwrap_or_default()
            );
            self.0.push(m)
        }
    }
}

/// `keys` deleted by `del` (a request: [`Rig::try_delete`]) in one request; that refused, one at a time, so an item
/// refused (a download still wanting it) keeps none of the others. The batch's answer; none once it was refused and
/// every item then went; Err: the batch's refusal and each item's.
fn delete_each<T>(
    keys: &[String],
    mut del: impl FnMut(&[String]) -> Result<T, String>,
) -> Result<Option<T>, String> {
    let e = match del(keys) {
        Ok(v) => return Ok(Some(v)),
        Err(e) => e,
    };
    say(true, &format!("{e}: one item at a time"));
    let no: Vec<String> = (keys.iter())
        .filter_map(|k| del(std::slice::from_ref(k)).err())
        .collect();
    match no.is_empty() {
        true => Ok(None),
        false => Err(format!("{e}; one at a time: {no:?}")),
    }
}

/// What the end's steps after its delete may take (its state and card read, the camera released, its host ended): the
/// delete waits no longer than its bound leaves after them.
const ENDS: Duration = Duration::from_secs(25);

/// The run's end, also after failures, each step on its own (one that fails is said and counted wrong, the rest still
/// run): the downloads the run left kept forgotten ([`Rig::forget`]), a capture of the run's still pending settled,
/// the mode and white balance set back as they began (before the delete, whose time on the X5 is not known), its items
/// still on the card deleted (the delete tier on for this alone; within what the end's bound leaves; a request refused
/// tried again one item at a time, so one item cannot keep the others), the camera's state and card checked against
/// its start (the run's items gone, the rest as it was, no recording), the camera released.
fn finish(r: &Rig) {
    let Some(start) = lock(&r.start).clone() else {
        // the run did not begin: it connected, read and let go, changing nothing
        *lock(&r.end) = End {
            camera: vec!["the run did not begin: it changed nothing".into()],
            done: true,
            ..Default::default()
        };
        return;
    };
    let mut e = End {
        done: true,
        ..Default::default()
    };
    let mut steps = Steps::default();
    steps.run("downloads", || r.forget());
    let mut host = None;
    steps.run("connect", || {
        r.tiers(true);
        let mut h = r.mcp(&r.ep("ef"), "");
        h.kind("headless", 30.0);
        let on = r.plugged(&mut h, 60.0);
        assert!(
            on,
            "no X5 in USB app mode: choose Android App on the X5's USB menu"
        );
        r.connect(&mut h);
        host = Some(h);
    });
    let Some(mut h) = host else {
        steps.run("tiers", || r.tiers(false));
        e.bad.extend(steps.0);
        e.bad
            .push("the run's items, the mode and white balance unchecked: see above".into());
        let m = e.bad[0].clone();
        *lock(&r.end) = e;
        panic!("{m}")
    };
    steps.run("stop", || stop_ours(r, &mut h));
    steps.run("claims", || {
        let now = r.album(&mut h);
        let bad = lock(&r.book).seen(&now);
        e.bad.extend(bad)
    });
    steps.run("mode", || {
        h.ok("capture_mode", json!({ "mode": start.mode }));
    });
    steps.run("white balance", || {
        let st = h.ok("capture_status", json!({}));
        let wb = setting(&st, "white_balance");
        if let (Some(w), true) = (&start.wb, wb != start.wb) {
            lock(&r.leave).set = Some(("white_balance".into(), w.clone()));
            let x = h.call("capture_set", json!({ "key": "white_balance", "value": w }));
            lock(&r.leave).set = None;
            println!("  white balance {wb:?} set back to {w}: {x}");
        }
    });
    steps.run("delete", || {
        let now = r.album(&mut h);
        let del = lock(&r.book).deletable(&now);
        if del.is_empty() {
            return;
        }
        let on = until(15.0, || tools(&mut h).iter().any(|t| t == "camera_delete"));
        assert!(on, "no delete tier");
        let got = delete_each(&del, |k| r.try_delete(&mut h, k, r.left(ENDS)));
        if let Some(Some((v, t, n))) = got.unwrap_or_else(|e| panic!("{e}")) {
            println!(
                "  deleted the run's {} items left ({n} files) in {} ms: {}",
                del.len(),
                t.as_millis(),
                v["note"]
            );
        }
    });
    steps.run("tiers", || r.tiers(false));
    steps.run("state", || {
        let st = h.ok("capture_status", json!({}));
        let (m, wb) = (
            st["mode"]["name"].as_str().unwrap_or("?").to_string(),
            setting(&st, "white_balance"),
        );
        let as_was = |b: bool| if b { "as it began" } else { "NOT as it began" };
        e.camera.push(format!("{m} {}", as_was(m == start.mode)));
        e.camera.push(format!(
            "white balance {} {}",
            wb.as_deref().unwrap_or("none"),
            as_was(wb == start.wb)
        ));
        if m != start.mode {
            e.bad
                .push(format!("the mode {m}, not {} as it began", start.mode))
        }
        if wb != start.wb {
            e.bad.push(format!(
                "the white balance {wb:?}, not {:?} as it began",
                start.wb
            ))
        }
        match st["capturing"] == true {
            true => {
                e.camera.push("recording".into());
                e.bad.push(
                    "the camera still records (not known to be the run's: left alone; stop it on the camera)".into(),
                )
            }
            false => e.camera.push("idle".into()),
        }
    });
    steps.run("card", || {
        // what was there at the start: still there as it was; what is new: the run's left (wrong), or strays (said)
        let end = r.album(&mut h);
        for s in &start.album {
            match end.iter().find(|i| i.key == s.key) {
                None => e
                    .bad
                    .push(format!("{} gone from the card: NOT by the run", s.key)),
                Some(i) if i != s => e.bad.push(format!("{} changed: {s:?} → {i:?}", s.key)),
                _ => {}
            }
        }
        let b = lock(&r.book);
        for i in (end.iter()).filter(|i| !start.album.iter().any(|s| s.key == i.key)) {
            let n = format!("{} ({})", i.key, i.names().join(", "));
            match b.ours.iter().any(|o| o.0.key == i.key) {
                true => e.bad.push(format!("{n}: the run's, still on the card")),
                false => e
                    .strays
                    .push(format!("{n}: new on the card, not the run's: left alone")),
            }
        }
    });
    steps.run("release", || {
        h.ok("camera_release", json!({}));
        e.camera.push("released".into());
        assert!(h.close().success(), "{}", h.stderr());
    });
    let first = steps.0.first().cloned();
    e.bad.extend(steps.0);
    *lock(&r.end) = e;
    if let Some(m) = first {
        panic!("{m}")
    }
}

/// The dry run's look at the run's own guards (`x5guards`; the simulated camera only, never the X5):
/// - a photo no capture of the run's took (as the user's shutter, `x5stray`) is never the run's: left on the card and
///   said at the end as new ([`run`] checks);
/// - a case that fails while a recording of the run's runs through the window (its drops end the window, whose host's
///   end stops the recording) is cleaned up after ([`after`], [`settle`]: the clip the run's by that host's stop line);
/// - one past its bound has its processes ended ([`terminate`]: the call it waits on fails), fails saying so, starts
///   no process after, and is cleaned up after the same way;
/// - one whose window dies (SIGKILL: no host's end, no stop line) while the run's recording runs: the clean-up stops
///   it as the run's by its start (the simulated camera's capture time, [`decide`]'s Stop) and claims its clip;
/// - a claim refused (it names an item the card had at the start) poisons nothing and claims nothing;
/// - one that fails while a download of the run's clip runs (`x5cut`): the clean-up forgets the download its host's
///   end kept ([`Rig::forget`]), so a later host neither runs it on nor refuses the clip's delete.
fn guards(r: &Arc<Rig>) {
    // the ledger's state, read with its lock let go of before any check
    let book = || {
        let b = lock(&r.book);
        let w: Vec<String> = b.ours.iter().map(|o| o.1.clone()).collect();
        let k: Vec<String> = b.ours.iter().map(|o| o.0.key.clone()).collect();
        (b.pending.clone(), w, k, b.settled.last().cloned())
    };
    let n0 = book().1.len();
    let (o, _) = guarded(r, "x5stray", Duration::from_secs(60), stray);
    assert_eq!(o, Outcome::Passed);
    assert_eq!(guarded(r, "after", AFTER, after).0, Outcome::Passed);
    let k = lock(&r.stray).clone().expect("the stray's key");
    let (o, _) = guarded(r, "x5fails", Duration::from_secs(90), fails);
    assert!(
        matches!(&o, Outcome::Failed(e) if e.contains("the dry run's failure")),
        "{o:?}"
    );
    r.failed.store(true, Relaxed);
    assert_eq!(guarded(r, "after", AFTER, after).0, Outcome::Passed);
    let (p, w, keys, last) = book();
    assert!(p.is_none(), "{p:?}");
    assert_eq!(w[n0..], ["x5fails' recording"], "{w:?}");
    assert!(matches!(last, Some((_, Act::Claim(_)))), "{last:?}");
    assert!(!keys.contains(&k), "the stray {k} claimed: {keys:?}");
    STUCK.store(false, Relaxed);
    let (o, secs) = guarded(r, "x5stuck", Duration::from_secs(20), stuck);
    println!("  x5stuck: {o:?} in {secs:.1} s");
    // its bound met while its recording ran (a setup that took the whole bound shows nothing of the guard)
    assert!(
        STUCK.load(Relaxed),
        "x5stuck's setup took its whole bound (a loaded machine?): its recording never began: {o:?}"
    );
    assert!(
        matches!(&o, Outcome::Failed(e) if e.starts_with("past its bound of 20 s")),
        "{o:?}"
    );
    assert!(
        secs < (Duration::from_secs(20) + OVERRUN).as_secs_f64(),
        "{secs}"
    );
    // its window ended by its `close=` file (its hand-back), not a signal
    let wl = std::fs::read_to_string(r.t.t.join("stuck.log")).unwrap_or_default();
    assert!(wl.contains("/close: closing"), "{wl}");
    // its thread, were it still running, would start no process: x5stuck is no longer the running phase
    let (rr, was) = (r.clone(), r.phase.load(Relaxed) - 1);
    let late = std::thread::spawn(move || {
        CASE.set(was);
        std::panic::catch_unwind(AssertUnwindSafe(|| rr.going())).is_err()
    });
    assert!(
        late.join().unwrap(),
        "a phase past its bound started a process"
    );
    assert_eq!(guarded(r, "after", AFTER, after).0, Outcome::Passed);
    let (p, w, _, _) = book();
    assert!(p.is_none(), "{p:?}");
    assert_eq!(
        w[n0..],
        ["x5fails' recording", "x5stuck's recording"],
        "{w:?}"
    );
    // a window that dies with the run's recording running: stopped and claimed by its start
    let (o, _) = guarded(r, "x5crash", Duration::from_secs(90), crashes);
    assert!(
        matches!(&o, Outcome::Failed(e) if e.contains("the dry run's crash")),
        "{o:?}"
    );
    assert_eq!(guarded(r, "after", AFTER, after).0, Outcome::Passed);
    let (p, w, keys, last) = book();
    assert!(p.is_none(), "{p:?}");
    assert_eq!(
        last,
        Some(("x5crash's recording".into(), Act::Stop)),
        "stopped as the run's by its start"
    );
    assert_eq!(
        w[n0..].last().map(String::as_str),
        Some("x5crash's recording")
    );
    assert!(!keys.contains(&k), "the stray {k} claimed: {keys:?}");
    // a claim refused (it names an item the card had at the start): the case fails, the ledger's lock not poisoned
    // (the run's end and summary need it), nothing claimed
    let (o, _) = guarded(r, "x5claim", Duration::from_secs(60), refused);
    assert!(
        matches!(&o, Outcome::Failed(e) if e.contains("never the run's")),
        "{o:?}"
    );
    assert!(!r.book.is_poisoned(), "a claim's panic poisoned the ledger");
    assert_eq!(guarded(r, "after", AFTER, after).0, Outcome::Passed);
    assert_eq!(book().1.len(), n0 + 3);
    // a download of the run's clip a failure cuts (its host's end keeps it queued): the clean-up forgets it, so no
    // later host runs it on or refuses its clip's delete; every host slowed meanwhile, so none finishes it first
    struct Fast<'a>(&'a AtomicBool);
    impl Drop for Fast<'_> {
        fn drop(&mut self) {
            self.0.store(false, Relaxed)
        }
    }
    r.slow.store(true, Relaxed);
    let fast = Fast(&r.slow);
    let (o, _) = guarded(r, "x5cut", Duration::from_secs(60), cut);
    assert!(
        matches!(&o, Outcome::Failed(e) if e.contains("the dry run's cut download")),
        "{o:?}"
    );
    assert_eq!(guarded(r, "after", AFTER, after).0, Outcome::Passed);
    assert_eq!(
        guarded(r, "x5cut+", Duration::from_secs(60), uncut).0,
        Outcome::Passed
    );
    drop(fast);
    assert_eq!(book().1.len(), n0 + 4);
    r.failed.store(false, Relaxed);
}

/// x5cut's clip and its download's job.
static CUT: Mutex<Option<(String, String)>> = Mutex::new(None);

/// A case that fails while a download of the run's own clip runs (the dry run's hosts slowed, [`Rig::slow`]: it waits
/// 4.4 s for its first chunk): its host's end keeps it queued in the agents' dir.
fn cut(r: &Rig) {
    let e = r.ep("eu");
    let mut a = r.mcp(&e, "");
    a.kind("headless", 30.0);
    r.connect(&mut a);
    let c = r.clip(&mut a, 1, "x5cut's clip");
    let j = a.ok("album_download", json!({ "keys": [c.key] }))["job"].clone();
    let v = a.ok("job_status", json!({ "job": j }));
    assert_eq!(v["finished"], false, "slowed, not done yet: {v}");
    let j = j.as_str().unwrap_or_default().to_string();
    println!("  x5cut: {} downloading as job {j}", c.key);
    *lock(&CUT) = Some((c.key, j));
    panic!("the dry run's cut download")
}

/// After x5cut's clean-up, a host on the agents' dir (slowed as the clean-up's was): x5cut's job is none of its (the
/// download forgotten; kept, the clean-up's host would have run it on, unfinished), and its clip's delete goes through
/// (a download still wanting it refuses the request whole).
fn uncut(r: &Rig) {
    let (key, job) = lock(&CUT).clone().expect("x5cut's clip and job");
    struct Off<'a>(&'a Rig);
    impl Drop for Off<'_> {
        fn drop(&mut self) {
            self.0.tiers(false)
        }
    }
    r.tiers(true);
    let _off = Off(r);
    let mut h = r.mcp(&r.ep("ev"), "");
    h.kind("headless", 30.0);
    r.connect(&mut h);
    let s = h.call("job_status", json!({ "job": job }));
    assert_eq!(s["result"]["isError"], true, "x5cut's download kept: {s}");
    assert!(
        until(15.0, || tools(&mut h).iter().any(|t| t == "camera_delete")),
        "no delete tier"
    );
    let (v, _, _) = r.delete(&mut h, &[key], 60);
    println!("  x5cut's clip deleted: {v}");
    h.ok("camera_release", json!({}));
    assert!(h.close().success(), "{}", h.stderr());
}

/// x5stuck's recording runs and its window is up, within its bound (its bound met while it waits).
static STUCK: AtomicBool = AtomicBool::new(false);

/// A photo no capture of the run's takes (as the user's shutter): its key kept as the dry run's stray, outside the
/// ledger.
fn stray(r: &Rig) {
    let e = r.ep("et");
    let mut a = r.mcp(&e, "");
    a.kind("headless", 30.0);
    r.connect(&mut a);
    let before = r.album(&mut a);
    a.ok("capture_mode", json!({ "mode": "PHOTO_SINGLE" }));
    a.ok_in("capture_photo", json!({ "self_timer": false }), 60);
    let new: Vec<Item> = (r.album(&mut a).into_iter())
        .filter(|i| !before.iter().any(|b| b.key == i.key))
        .collect();
    assert_eq!(new.len(), 1, "{new:?}");
    println!("  the stray: {}", new[0].key);
    *lock(&r.stray) = Some(new[0].key.clone());
    a.ok("camera_release", json!({}));
    assert!(a.close().success(), "{}", a.stderr());
}

/// A case that fails while the run's recording runs through the window; a press an earlier window left untaken never
/// reaches it.
fn fails(r: &Rig) {
    let e = r.ep("eg");
    let stale = r.t.t.join("press");
    std::fs::write(&stale, b"disconnect").unwrap();
    let w = r.window("fails", &e, &r.d, ",camera");
    assert!(!stale.exists(), "a stale press left for the window");
    assert!(until(60.0, || e.exists()), "no socket:\n{}", w.out());
    let mut a = r.mcp(&e, "");
    a.kind("window", 30.0);
    r.on(&mut a, &w);
    r.record(&mut a, "x5fails' recording");
    panic!("the dry run's failure")
}

/// A case whose window dies (SIGKILL: no host's end, no stop line) while the run's recording runs through it.
fn crashes(r: &Rig) {
    let e = r.ep("ek");
    let mut w = r.window("crash", &e, &r.d, ",camera");
    assert!(until(60.0, || e.exists()), "no socket:\n{}", w.out());
    let mut a = r.mcp(&e, "");
    a.kind("window", 30.0);
    r.on(&mut a, &w);
    r.record(&mut a, "x5crash's recording");
    // longer than `decide`'s 3 s: a clean-up host's own connect time is then no start of the run's (only the camera's
    // capture time, which the simulated camera keeps, shows it)
    std::thread::sleep(Duration::from_secs(5));
    let _ = w.c.kill();
    let _ = w.c.wait();
    panic!("the dry run's crash")
}

/// A case whose claim is refused: the name of an item the card had at the start.
fn refused(r: &Rig) {
    let e = r.ep("ec");
    let mut a = r.mcp(&e, "");
    a.kind("headless", 30.0);
    r.connect(&mut a);
    let n = lock(&r.start).as_ref().map(|s| s.album[0].key.clone());
    r.claim(&mut a, &n.expect("an item at the start"), "x5claim's name");
}

/// A case stuck past its bound in a call (a recording's wait) while its recording runs, a window of its open (on
/// agents of its own, refused the camera A holds): its bound ends the window by its `close=` file, in order.
fn stuck(r: &Rig) {
    let e = r.ep("es2");
    let mut a = r.mcp(&e, "");
    a.kind("headless", 30.0);
    r.connect(&mut a);
    r.record(&mut a, "x5stuck's recording");
    let w = r.window("stuck", &r.ep("es3"), &r.t.dir("w3"), ",camera");
    w.said(
        "x5desk: agents: the camera is in use by another process",
        60.0,
    );
    // set only while still the running phase: a thread past its bound, in its grace, sets nothing
    STUCK.store(CASE.get() == r.phase.load(Relaxed), Relaxed);
    a.call_in(
        "capture_record",
        json!({ "action": "wait", "wait_s": 120 }),
        200,
    );
}

/// x5handover: the USB claim handed from a headless host to the window and back.
fn x5_handover(r: &Rig) {
    let t0 = Instant::now();
    let e = r.ep("e1");
    let mut a = r.mcp(&e, "");
    a.kind("headless", 30.0);
    r.ready(&mut a);
    r.connect(&mut a);
    step(
        t0,
        "headless host A connected the camera (an agent's connect)",
    );
    let m = mark(&r.d);
    let mut w = r.window("handover", &e, &r.d, ",camera");
    let s = a.kind("window", 60.0);
    step(
        t0,
        &format!("the window took over (host {})", s["host"]["id"]),
    );
    let l = since(&r.d, m);
    assert!(l.contains("yields to x5desk's window"), "{l}");
    r.on(&mut a, &w);
    let c = a.ok("camera_status", json!({}));
    assert_eq!(c["session"], "x5desk's window's", "{c}");
    // the window's own connect set the camera's clock (its connect's note), as every connect of the user's
    let set = until(15.0, || {
        (notes(&mut a).iter())
            .any(|n| n.starts_with("connected") && n.contains("camera clock set to"))
    });
    assert!(
        set,
        "the window's connect set the clock: {:?}",
        notes(&mut a)
    );
    assert!(
        until(10.0, || connects(&w) >= 1),
        "no connect said by the window:\n{}",
        w.out()
    );
    if !r.real() {
        assert_eq!(camlog(&r.d, w.pid(), "clock"), 1);
    }
    step(
        t0,
        "the window connected the camera as its own (its clock set)",
    );
    let x = w.close();
    assert!(x.success(), "{x:?}:\n{}", w.out());
    step(t0, "the window closed (its hand-back)");
    a.kind("headless", 20.0);
    step(t0, "A hosts headless again");
    r.connect(&mut a);
    step(t0, "A's camera_connect: the USB claim handed back");
    a.ok("camera_release", json!({}));
    assert!(a.close().success(), "{}", a.stderr());
}

/// x5held: the split. A on E1 holds the camera; the window on E2 is refused it and hosts nobody, trying it no more
/// (`mcp::window`: once its own camera is connected, the user's Connect or a replug's auto-connect, it hosts); once A
/// let go, the Camera place's Connect (the hook's `press=connect`) connects it as its own and the window hosts.
fn x5_held(r: &Rig) {
    let t0 = Instant::now();
    let (e1, e2) = (r.ep("e1"), r.ep("e2"));
    let mut a = r.mcp(&e1, "");
    a.kind("headless", 30.0);
    r.ready(&mut a);
    r.connect(&mut a);
    step(t0, "A on E1 holds the camera");
    let wd = r.t.dir("w2");
    let more = format!(",camera=settings{}", presses(&r.t));
    let mut w = r.window("held", &e2, &wd, &more);
    w.said(
        "x5desk: agents: the camera is in use by another process",
        60.0,
    );
    step(t0, "the window on E2 refused to host: the camera is in use");
    let l = || std::fs::read_to_string(wd.join("mcp.log")).unwrap_or_default();
    assert!(
        l().contains("x5desk's window does not host: the camera is in use"),
        "{}",
        l()
    );
    // its connect refused as another process's claim (`Info::held`): macOS kIOReturnExclusiveAccess, Linux EBUSY (the
    // simulated camera's refusal says 0xe00002c5 everywhere)
    let line = |w: &Win| {
        (w.out().lines()).find_map(|l| {
            l.strip_prefix("x5desk: camera: connect: ")
                .map(String::from)
        })
    };
    assert!(
        until(10.0, || line(&w).is_some()),
        "no refusal said:\n{}",
        w.out()
    );
    let said = line(&w).unwrap();
    println!("  its connect: {said}");
    match (r.real(), cfg!(target_os = "macos")) {
        (true, false) => assert!(said.to_lowercase().contains("busy"), "{said}"),
        _ => assert!(said.contains("0xe00002c5"), "{said}"),
    }
    assert!(until(10.0, || !e2.exists()), "a socket of the window's");
    // passive: no connect of its own meanwhile
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(
        connects(&w),
        0,
        "a connect said by the window:\n{}",
        w.out()
    );
    assert!(!e2.exists(), "hosting while A holds the camera");
    // A lets go; the window's Connect: its own connect, then it hosts
    let v = a.ok("camera_release", json!({}));
    assert_eq!(v["connection"], "off", "{v}");
    step(t0, "A let go of the camera");
    let t1 = Instant::now();
    press(&r.t, &w, &["connect"]);
    assert!(
        until(30.0, || connects(&w) >= 1),
        "no connect said by the window:\n{}",
        w.out()
    );
    step(t0, "the window's Connect pressed: its own connect");
    assert!(until(30.0, || e2.exists()), "not hosting:\n{}", w.out());
    step(
        t0,
        &format!(
            "the window hosts on E2, {:.1} s after its Connect",
            t1.elapsed().as_secs_f64()
        ),
    );
    let mut c = r.mcp(&e2, "");
    c.kind("window", 30.0);
    r.on(&mut c, &w);
    let s = c.ok("camera_status", json!({}));
    assert_eq!(s["session"], "x5desk's window's", "{s}");
    if !r.real() {
        assert_eq!(
            camlog(&r.d, w.pid(), "clock"),
            1,
            "its own connect sets the clock"
        );
    }
    step(t0, "the camera the window's");
    // the client first (it would host E2 on the agents' dir A holds)
    assert!(c.close().success(), "{}", c.stderr());
    assert!(w.close().success(), "{}", w.out());
    assert!(a.close().success(), "{}", a.stderr());
}

/// x5clock: agents' connects through the window's host and through a headless host set no clock (the window's own
/// connect does, by design: not counted).
fn x5_clock(r: &Rig) {
    let e = r.ep("e1");
    let mut w = r.window("clock", &e, &r.d, ",camera");
    assert!(until(60.0, || e.exists()), "no socket:\n{}", w.out());
    let mut a = r.mcp(&e, "");
    a.kind("window", 30.0);
    r.on(&mut a, &w);
    let set = until(15.0, || {
        (notes(&mut a).iter())
            .any(|n| n.starts_with("connected") && n.contains("camera clock set to"))
    });
    assert!(set, "the window's own connect: {:?}", notes(&mut a));
    let o0 = offset(&mut a);
    // an agent's session through the window's host: the window's let go of (its Library uses none of it)
    let off = until(15.0, || {
        a.ok("camera_release", json!({}))["connection"] == "off"
    });
    assert!(off, "the window keeps its session: {:?}", notes(&mut a));
    // the connects with the clock among the host's notes (its last ten): none more after the agent's
    let clocked = |a: &mut Kid| {
        (notes(a).iter())
            .filter(|n| n.starts_with("connected") && n.contains("camera clock set to"))
            .count()
    };
    let k0 = clocked(&mut a);
    let b0 = notes(&mut a);
    let n0 = mark(&r.d);
    r.connect(&mut a);
    let c = a.ok("camera_status", json!({}));
    assert_eq!(c["session"], "an agent's (camera_connect)", "{c}");
    let o1 = offset(&mut a);
    let said = |from: Mark| {
        (since(&r.d, from).lines())
            .filter(|x| x.contains("camera: connected"))
            .map(String::from)
            .collect::<Vec<_>>()
    };
    // the window's host logs an agent's connect's outcome: "connected …" without the clock, or "connected by
    // x5desk's window (its own session)" had it turned out to be one with the clock
    let l1 = said(n0);
    println!("  through the window's host: {l1:?}");
    assert!(!l1.is_empty(), "{}", log(&r.d));
    assert!(
        (l1.iter())
            .all(|l| !l.contains("camera clock set to")
                && !l.contains("connected by x5desk's window")),
        "{l1:?}"
    );
    let k1 = clocked(&mut a);
    assert!(
        k1 <= k0,
        "a connect with the clock after the agent's: {k0} then {k1}"
    );
    // nor a sync tried and failed (cam's worker: "time sync: <error>", the connect's note then without the clock);
    // the window's host logs no worker notes: its notes say it
    let t1 = clock_notes(&b0, &notes(&mut a));
    assert!(t1.is_empty(), "the agent's connect: {t1:?}");
    if !r.real() {
        assert_eq!(
            camlog(&r.d, w.pid(), "clock"),
            1,
            "an agent's connect sets no clock"
        );
    }
    assert!(w.close().success(), "{}", w.out());
    a.kind("headless", 20.0);
    // through a headless host (it logs every worker note: a sync tried and failed too)
    let b1 = notes(&mut a);
    let n1 = mark(&r.d);
    r.connect(&mut a);
    let o2 = offset(&mut a);
    let l2 = said(n1);
    println!("  through a headless host: {l2:?}");
    assert!(!l2.is_empty(), "{}", log(&r.d));
    assert!(
        l2.iter().all(|l| !l.contains("camera clock set to")),
        "{l2:?}"
    );
    let since1 = since(&r.d, n1);
    assert!(!since1.contains("time sync"), "{since1}");
    let t2 = clock_notes(&b1, &notes(&mut a));
    assert!(t2.is_empty(), "the agent's connect: {t2:?}");
    if !r.real() {
        assert_eq!(
            camlog(&r.d, a.pid(), "clock"),
            0,
            "an agent's connect sets no clock"
        );
    }
    println!(
        "  the camera's clock minus the computer's: {o0:?} s after the window's own connect, {o1:?} s after an agent's \
         through the window's host, {o2:?} s after one through a headless host"
    );
    // compared where the camera reports its clock (cam's settings read; an X5 may leave it out: then no read-only
    // clock read is left, and the connects' notes above, which a set clock would end in "camera clock set to …", are
    // the evidence)
    match (o0, o1, o2) {
        (Some(x), Some(y), Some(z)) => {
            assert!((y - x).abs() <= 2 && (z - x).abs() <= 2, "{x} {y} {z}")
        }
        _ => println!(
            "  NOTE: the camera reports no clock here: the connects' notes and the host's log are the evidence that no \
             agent's connect set it"
        ),
    }
    a.ok("camera_release", json!({}));
    assert!(a.close().success(), "{}", a.stderr());
}

/// x5lend: lending while A renders, then the yield once A's export ended by itself.
fn x5_lend(r: &Rig) {
    let t0 = Instant::now();
    let e = r.ep("e1");
    let src = long(&r.d);
    let mut a = r.mcp(&e, "");
    a.kind("headless", 30.0);
    r.ready(&mut a);
    r.connect(&mut a);
    let x = json!({
        "path": src, "preset": "pano57", "raft": false, "stabilisation": "off", "start_s": 0, "end_s": SPAN,
    });
    let j = a.ok_in("export", x, 120)["job"].clone();
    a.until(&j, 120, |v| {
        v["frames_done"].as_u64().is_some_and(|n| n >= 3)
    });
    step(
        t0,
        "A renders an agent's export (synth, on this machine's GPU), the camera connected",
    );
    let m = mark(&r.d);
    let mut w = r.window("lend", &e, &r.d, ",camera");
    let l = || since(&r.d, m);
    assert!(until(60.0, || l().contains(LENDS)), "{}", l());
    let v = a.ok("job_status", json!({ "job": j }));
    step(
        t0,
        &format!(
            "A lent the camera at {} of {} frames",
            v["frames_done"], v["frames_total"]
        ),
    );
    assert_eq!(v["state"], "running", "lent before the render ends: {v}");
    assert!(l().contains(&format!("{WAITS} (1 renders)")), "{}", l());
    let off = until(10.0, || {
        a.ok("camera_status", json!({}))["connection"] == "off"
    });
    assert!(off, "A's session closed at the lend");
    assert!(
        until(30.0, || connects(&w) >= 1),
        "the window's own connect:\n{}",
        w.out()
    );
    if !r.real() {
        assert_eq!(camlog(&r.d, w.pid(), "clock"), 1);
        assert_eq!(camlog(&r.d, a.pid(), "clock"), 0);
    }
    step(t0, "the window connected the camera as its own");
    let st = json!({ "path": src, "output": 360, "width": 1920, "raft": false, "time_s": 1 });
    let e2 = refusal(&a.call_in("render_still", st, 30));
    assert!(e2.contains(mcp::host::LEASED), "{e2}");
    let v = a.ok_in("job_wait", json!({ "job": j, "wait_s": 60 }), 70);
    assert_eq!(v["state"], "done", "{v}");
    let out = PathBuf::from(v["path"].as_str().unwrap());
    step(t0, "A's export done");
    a.kind("window", 30.0);
    step(t0, "A yielded: the window hosts");
    let said = l();
    assert!(
        said.lines()
            .any(|x| x.ends_with("yields to x5desk's window")),
        "{said}"
    );
    let part = PathBuf::from(format!("{}.part", out.display()));
    assert!(out.exists() && !part.exists(), "{}", out.display());
    assert!(w.close().success(), "{}", w.out());
    a.kind("headless", 20.0);
    assert!(a.close().success(), "{}", a.stderr());
}

/// x5capture: an agent's photo and short clip through the window's host while its Capture screen's preview runs.
fn x5_capture(r: &Rig) {
    let t0 = Instant::now();
    let e = r.ep("e1");
    let mut w = r.window("capture", &e, &r.d, ",capture");
    assert!(until(60.0, || e.exists()), "no socket:\n{}", w.out());
    let mut a = r.mcp(&e, "");
    a.kind("window", 30.0);
    r.on(&mut a, &w);
    w.said("x5desk: tab: camera", 30.0);
    // its preview showing pictures (the simulated camera streams none: the Capture screen shown is all it shows)
    if r.real() {
        let ok = until(60.0, || pictures(&w.out()).iter().any(|n| *n > 0));
        assert!(ok, "no preview pictures:\n{}", w.out());
        step(t0, "the window's preview shows pictures");
    } else {
        println!("  the simulated camera streams no preview: the Capture screen shown");
    }
    let p = r.photo(&mut a, "x5capture's photo");
    step(
        t0,
        &format!(
            "an agent's photo through the window: {}",
            p.names().join(", ")
        ),
    );
    let c = r.clip(&mut a, 3, "x5capture's clip");
    step(
        t0,
        &format!(
            "an agent's 3 s clip through the window: {}",
            c.names().join(", ")
        ),
    );
    let now = r.album(&mut a);
    for i in [&p, &c] {
        assert!(now.iter().any(|x| x.key == i.key), "{} listed", i.key);
    }
    if r.real() {
        // still showing pictures: a step of the hook's line after the clip
        let at = w.out().len();
        let more = until(30.0, || pictures(&w.out()[at..]).iter().any(|n| *n > 0));
        assert!(more, "the preview stopped:\n{}", &w.out()[at..]);
        step(t0, "the preview still shows pictures");
    }
    assert!(w.close().success(), "{}", w.out());
    a.kind("headless", 20.0);
    assert!(a.close().success(), "{}", a.stderr());
}

/// x5resume: a download cut by the takeover resumed on the window's agents' lane; not reached if it ended first (on
/// the X5 also if no file was cut mid-way), twice (in the dry run a failure). The dry run's first try ends first on
/// purpose (its retry shown), its second is cut; its rate probe runs as on the X5 (its value is the simulated one's).
fn x5_resume(r: &Rig) {
    let mut secs = 0;
    for attempt in 0..2 {
        match resume_once(r, &mut secs, attempt) {
            Ok(()) if attempt == 0 && !r.real() => {
                panic!("the dry run's first try ended after the takeover: its retry not shown")
            }
            Ok(()) => return,
            Err(why) if attempt == 0 => println!("  {why}: once more, with a longer clip"),
            Err(why) => r.unreached(&format!("{why}, twice")),
        }
    }
}

/// The downloads under way in the agent folder `agent`: each file's name and where its sidecar (link's `.part.todo`:
/// etag, total, then the missing ranges) says its rest begins.
fn sidecars(agent: &Path) -> Vec<(String, u64)> {
    let mut v = vec![];
    for e in std::fs::read_dir(agent).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        let Some(f) = n.strip_suffix(".part.todo") else {
            continue;
        };
        let s = std::fs::read_to_string(e.path()).unwrap_or_default();
        let from = (s.lines().skip(2)).filter_map(|l| l.split(' ').next()?.parse::<u64>().ok());
        if let Some(x) = from.min() {
            v.push((f.to_string(), x))
        }
    }
    v
}

/// A tool call's JSON through `k`, or none when it fails (a call meeting the hosts' switch).
fn tried(k: &mut Kid, name: &str, a: Value) -> Option<Value> {
    let r = k.call(name, a);
    (r["result"]["isError"] == false).then(|| data(&r))
}

/// One try of x5resume, its clip `secs` long (0: measured first; a second try doubles it, up to 30 s). Err: the
/// download ended before the takeover, or (on the X5) the takeover came between its files: no partial file resumed.
fn resume_once(r: &Rig, secs: &mut u64, attempt: u32) -> Result<(), String> {
    let t0 = Instant::now();
    let e = r.ep(&format!("r{attempt}"));
    // the dry run: the simulated camera slow for A (a gap of 128 KiB at 0.03 MB/s, 4.4 s, before each chunk it sends:
    // its 1 MB file on one connection takes 35 s), quicker for the window (0.65 s a chunk); its first try at full
    // speed, the window started once A's download is done (the retry's path)
    let early = !r.real() && attempt == 0;
    let (am, wm) = match (r.cam, early) {
        (Cam::Real, _) => ("", ",camera"),
        (Cam::Sim, true) => ("", ",camera"),
        (Cam::Sim, false) => (",mcp-sim-rate=0.03", ",camera,drate=0.2"),
    };
    let mut a = r.mcp(&e, am);
    a.kind("headless", 30.0);
    r.ready(&mut a);
    r.connect(&mut a);
    if *secs == 0 {
        // the rate over USB: a short clip of the run's own, its download timed; first its listed size over time (on
        // the X5 2, 5 and 10 s after its answer; the dry run once)
        let p = r.clip(&mut a, 3, "x5resume's probe clip");
        let after: &[f64] = if r.real() { &[2.0, 5.0, 10.0] } else { &[0.0] };
        listed_over(r, &mut a, &p.key, p.size, Instant::now(), after);
        let t = Instant::now();
        let j = a.ok("album_download", json!({ "keys": [p.key] }))["job"].clone();
        let v = a.ok_in("job_wait", json!({ "job": j, "wait_s": 50 }), 60);
        let took = t.elapsed().as_secs_f64();
        assert_eq!(v["state"], "done", "{v}");
        // by the bytes the camera served (it lists a clip short of them right after it: S9's run) and the video they
        // hold (a clip of the run's holds its seconds: S9b); the simulated clip holds none (read all the same), its 3 s
        // taken
        let got = files(&v);
        let served: u64 = (got.iter())
            .map(|f| std::fs::metadata(f).unwrap().len())
            .sum();
        let main = (got.iter()).find(|f| f.extension().is_some_and(|e| e == "insv"));
        let len = main
            .map(|m| a.ok("file_info", json!({ "path": m })))
            .and_then(|fi| vlen(&fi))
            .unwrap_or(3.0);
        let rate = served as f64 / took;
        let made = served as f64 / len;
        *secs = ((TAKES * rate / made).ceil() as u64).clamp(5, 30);
        println!(
            "  the probe: {served} B served (its main file listed at {} B) in {took:.1} s, {:.1} MB/s; {len:.3} s of \
             video, {:.1} MB a second of it: a {secs} s clip",
            p.size,
            rate / 1e6,
            made / 1e6
        );
        for f in got {
            let _ = std::fs::remove_file(f);
        }
        assert!(
            lock(&r.book).ours.iter().any(|o| o.0.key == p.key),
            "the probe's clip not the run's: {}",
            p.key
        );
        if !r.real() {
            // the simulated camera's rate and clips say nothing of the X5's: the dry run's clip as before
            *secs = 3;
            println!("  the dry run's clip: {secs} s");
        }
    } else if attempt > 0 {
        *secs = (*secs * 2).min(30);
    }
    let c = r.clip(&mut a, *secs, "x5resume's clip");
    step(t0, &format!("a {secs} s clip of the run's: {} B", c.size));
    // what A downloads: the run's clip; the simulated camera's clips are two files of 8 KiB, one chunk each, so the dry
    // run takes the simulated card's own 1 MB recording (a download only reads it) for a file cut mid-way
    let it = match r.cam {
        Cam::Real => c.clone(),
        Cam::Sim => {
            let s = lock(&r.start).clone().expect("the run's start");
            (s.album.into_iter())
                .filter(|i| i.kind == "video")
                .max_by_key(|i| i.size)
                .expect("a recording on the simulated card")
        }
    };
    let jd = a.ok("album_download", json!({ "keys": [it.key] }))["job"].clone();
    let v = a.until(&jd, 60, |v| {
        v["done_bytes"].as_u64().is_some_and(|b| b > 0) || v["finished"] == true
    });
    step(
        t0,
        &format!(
            "A downloads {}: {} of {} B",
            it.key, v["done_bytes"], v["total_bytes"]
        ),
    );
    if early {
        let v = a.ok_in("job_wait", json!({ "job": jd, "wait_s": 60 }), 70);
        assert_eq!(v["state"], "done", "{v}");
        step(
            t0,
            "the dry run's first try: A's download done before the window",
        );
    }
    let agent = r.d.join("agent");
    let m = mark(&r.d);
    let mut w = r.window(&format!("resume{attempt}"), &e, &r.d, wm);
    let wp = w.pid();
    // from the window's start to the job's end, every 50 ms: where each file's rest begins by its sidecar (one started
    // over has its rest from 0 again), the window's host's start in the agents' log, and the job through A's client
    // with the host that answered it (`status` after it: the switch goes one way); a file's bytes through the window's
    // host while it runs there never below what A had of it (a resumed transfer starts with what its sidecar holds)
    let (mut host, mut on_window) = (false, false);
    let mut cut: BTreeMap<String, u64> = BTreeMap::new();
    let mut had: BTreeMap<String, u64> = BTreeMap::new();
    let mut low: Vec<String> = vec![];
    let end = Instant::now() + Duration::from_secs(150);
    let done = loop {
        assert!(
            Instant::now() < end,
            "the download not done through the window's host within 150 s:\n{}",
            w.out()
        );
        // the sidecars first, the log after: read before a log without the window's host's start, they are A's (A's
        // cut); read with it there, they may be the window's (compared with A's cut; A's own only grow)
        let sc = sidecars(&agent);
        host = host || since(&r.d, m).contains(" started in x5desk's window");
        for (f, off) in &sc {
            match (host, cut.get(f)) {
                (false, _) => {
                    cut.insert(f.clone(), *off);
                }
                (true, Some(c)) if off < c => low.push(format!(
                    "{f}'s sidecar: its rest from {off} B, from {c} B at the takeover"
                )),
                _ => {}
            }
        }
        let js = tried(&mut a, "job_status", json!({ "job": jd }));
        let kind = tried(&mut a, "status", json!({})).map(|s| s["host"]["kind"].clone());
        let whose = match (on_window, kind.as_ref().and_then(|k| k.as_str())) {
            (true, _) => Some("window"),
            (false, Some("headless")) => Some("headless"),
            _ => None,
        };
        on_window = on_window || kind.is_some_and(|k| k == "window");
        if let Some(js) = js {
            for f in js["files"].as_array().into_iter().flatten() {
                let n = (f["path"].as_str()).map_or("", |p| p.rsplit('/').next().unwrap_or(p));
                let d = f["done_bytes"].as_u64().unwrap_or(0);
                match (whose, f["state"] == "running") {
                    (Some("headless"), true) => {
                        had.insert(n.to_string(), d);
                    }
                    (Some("window"), true) if d > 0 && had.get(n).is_some_and(|x| d < *x) => low
                        .push(format!(
                            "{n}: {d} B through the window's host, A had {} B",
                            had[n]
                        )),
                    _ => {}
                }
            }
            if whose == Some("window") && js["finished"] == true {
                break js;
            }
        }
        std::thread::sleep(Duration::from_millis(50))
    };
    step(
        t0,
        &format!("done through the window's host: {}", done["state"]),
    );
    assert_eq!(done["state"], "done", "{done}");
    let got = files(&done);
    // the files the window's lane finished: those its host's log says it downloaded, after its start
    let l = since(&r.d, m);
    let at = l
        .find(" started in x5desk's window")
        .expect("the window's host");
    let after = |p: &Path| l[at..].contains(&format!("downloaded {}", p.display()));
    let resumed: Vec<&PathBuf> = got.iter().filter(|p| after(p)).collect();
    if resumed.is_empty() {
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        for f in &got {
            let _ = std::fs::remove_file(f);
        }
        return Err(format!(
            "the download of {} ended before the takeover",
            it.key
        ));
    }
    let name = |p: &Path| p.file_name().unwrap().to_string_lossy().to_string();
    println!(
        "  A's at the takeover: {:?}; finished on the window's lane: {:?}",
        cut,
        resumed.iter().map(|p| name(p)).collect::<Vec<_>>()
    );
    assert!(low.is_empty(), "started over on the window's lane: {low:?}");
    // a file A had begun: else the window's lane only began files A had not, and nothing above checked a resume
    let mid = cut.values().any(|c| *c > 0);
    if !mid && r.real() {
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        for f in &got {
            let _ = std::fs::remove_file(f);
        }
        return Err(format!(
            "no file of {} was cut mid-way (the takeover came between its files: {cut:?})",
            it.key
        ));
    }
    if !r.real() {
        // the simulated camera's log: the window GETs no file A finished, and a file A cut from where A left it (one
        // started anew GETs from 0)
        assert!(mid, "the dry run's takeover came between files: {cut:?}");
        for p in &got {
            let n = name(p);
            let g = gets(&r.d, wp, &n);
            match (resumed.contains(&p), cut.get(&n)) {
                (false, _) => assert!(g.is_empty(), "{n}: A's, fetched again by the window: {g:?}"),
                (true, Some(c)) => assert!(
                    g.first().is_some_and(|x| x >= c),
                    "{n}: the window's GETs from {g:?}, A had it to {c} B"
                ),
                (true, None) => {}
            }
            println!("  the window's GETs of {n} from {g:?}");
        }
    }
    // each file at the size the camera served it ([`files`]); the main one against a fresh listing after the
    // downloads (below); a timed clip of the run's holds its seconds (the X5's: [`holds`])
    let main = (got.iter())
        .find(|p| p.file_name().is_some_and(|n| it.names()[0] == n))
        .unwrap_or_else(|| panic!("no {} in {got:?}", it.names()[0]))
        .clone();
    let n = std::fs::metadata(&main).unwrap().len();
    let tl = trailer_len(&main);
    println!(
        "  {}: {n} B as the camera served it, listed at {} B at its capture's answer; its trailer {tl:?} B",
        main.display(),
        it.size
    );
    let held = holds(r, &a.ok("file_info", json!({ "path": main })), *secs as f64);
    // the same bytes as a second, uninterrupted download
    let first: Vec<PathBuf> = (got.iter())
        .map(|p| {
            let f = PathBuf::from(format!("{}.first", p.display()));
            std::fs::rename(p, &f).unwrap();
            f
        })
        .collect();
    let j2 = a.ok("album_download", json!({ "keys": [it.key] }))["job"].clone();
    let d2 = a.ok_in("job_wait", json!({ "job": j2, "wait_s": 120 }), 130);
    assert_eq!(d2["state"], "done", "{d2}");
    let again = files(&d2);
    for (p, f) in got.iter().zip(&first) {
        assert!(again.contains(p), "{again:?}");
        assert!(
            same(p, f),
            "{}: other bytes than the resumed one",
            p.display()
        );
        let _ = std::fs::remove_file(f);
    }
    step(t0, "a second, uninterrupted download: the same bytes");
    if r.real() {
        let mut b = lock(&r.book);
        (b.files, b.files_s) = (got, *secs);
    }
    assert!(w.close().success(), "{}", w.out());
    a.kind("headless", 20.0);
    // the main file against a fresh listing after the downloads (a connect lists the album): a file smaller than the
    // camera lists it fails; a listing still under the file (the X5 lists a clip without its trailer right after its
    // stop: S9's run) is said ([`listed_vs`])
    r.connect(&mut a);
    let l = (r.album(&mut a).into_iter())
        .find(|i| i.key == it.key)
        .unwrap_or_else(|| panic!("{} not listed after its download", it.key))
        .size;
    let listed = listed_vs(l, n, tl).map_err(|e| format!("{}: {e}", main.display()));
    match &listed {
        Ok(s) => println!("  {s}"),
        Err(e) => println!("  {e}"),
    }
    assert!(a.close().success(), "{}", a.stderr());
    // what failed, once the case's evidence is all taken: the clip short of its seconds, the file of the listing
    let wrong: Vec<String> = held.into_iter().chain(listed.err()).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
    Ok(())
}

/// x5quit: Cmd-Q (macOS: the app menu's Quit, `askquit=`; elsewhere the close button, `askclose=`) with an agent's
/// recording: the question names it, Quit now, the host's end stops it, a later host lists its clip.
fn x5_quit(r: &Rig) {
    let t0 = Instant::now();
    let e = r.ep("e1");
    let f = r.t.t.join("quit");
    let how = if cfg!(target_os = "macos") {
        "askquit"
    } else {
        "askclose"
    };
    let more = format!(",camera,{how}={},quitq=now", f.display());
    let mut w = r.window("quit", &e, &r.d, &more);
    assert!(until(60.0, || e.exists()), "no socket:\n{}", w.out());
    let mut a = r.mcp(&e, "");
    a.kind("window", 30.0);
    r.on(&mut a, &w);
    let m = mark(&r.d);
    r.record(&mut a, "x5quit's recording");
    step(t0, "an agent records through the window");
    std::thread::sleep(Duration::from_secs(2));
    std::fs::write(&f, b"").unwrap();
    let o = w.said("x5desk: quit: answered now", 30.0);
    let q = asked(&o);
    println!("  asked: {q:?}");
    assert!(
        q.len() == 1 && q[0].starts_with("A recording an agent started: 0:"),
        "{o}"
    );
    step(t0, &format!("{how}: the quit question, answered Quit now"));
    let x = w.wait(Duration::from_secs(20) + END);
    assert!(x.success(), "{x:?}:\n{}", w.out());
    // its host's own stop, said after this recording began
    let l = since(&r.d, m);
    let uri =
        stopped_uri(&l).unwrap_or_else(|| panic!("no stop in the log since the recording:\n{l}"));
    step(
        t0,
        &format!("the window quit; its host's end stopped {uri}"),
    );
    a.kind("headless", 20.0);
    r.connect(&mut a);
    let st = a.ok("capture_status", json!({}));
    assert_eq!(st["capturing"], false, "{st}");
    let it = r.ended_capture(&mut a, Some(&uri)).unwrap();
    step(t0, &format!("a headless host lists it: {}", it.key));
    a.ok("camera_release", json!({}));
    assert!(a.close().success(), "{}", a.stderr());
}

/// x5disc: the Disconnect question with an agent's recording, then Activity's Stop agents' jobs with another.
fn x5_disc(r: &Rig) {
    let t0 = Instant::now();
    // the Disconnect question
    let e = r.ep("e1");
    let more = format!(",camera=settings{}", presses(&r.t));
    let mut w = r.window("disc", &e, &r.d, &more);
    assert!(until(60.0, || e.exists()), "no socket:\n{}", w.out());
    let mut a = r.mcp(&e, "");
    a.kind("window", 30.0);
    r.on(&mut a, &w);
    r.record(&mut a, "x5disc's recording");
    press(&r.t, &w, &["disconnect"]);
    let o = w.said("x5desk: disconnect: asked: ", 10.0);
    let q = (o.lines()).find_map(|l| l.strip_prefix("x5desk: disconnect: asked: "));
    println!("  asked: {q:?}");
    assert!(
        q.is_some_and(|q| q.starts_with("An agent's recording runs on it (0:")),
        "{o}"
    );
    press(&r.t, &w, &["disc-yes"]);
    let o = w.said("; disconnecting", 45.0);
    let said = (o.lines())
        .find_map(|l| l.strip_prefix("x5desk: disconnect: the agent's recording: "))
        .unwrap()
        .to_string();
    let uri = stopped_uri(&said).unwrap_or_else(|| panic!("{said}"));
    let at = |s: &str| o.find(s).unwrap_or_else(|| panic!("no {s:?}:\n{o}"));
    assert!(
        at("x5desk: disconnect: answered yes") < at("x5desk: disconnect: agents paused")
            && at("x5desk: disconnect: agents paused")
                < at("x5desk: disconnect: the agent's recording"),
        "{o}"
    );
    let conn = |a: &mut Kid| a.ok("status", json!({}))["camera"]["connection"].clone();
    assert!(until(15.0, || conn(&mut a) == "off"), "disconnected");
    // the camera's capture state follows its stop a moment later
    let idle = |a: &mut Kid| a.ok("status", json!({}))["camera"]["recording"] == false;
    assert!(until(10.0, || idle(&mut a)), "still recording");
    step(
        t0,
        &format!("Disconnect asked; yes: agents paused, {uri} stopped, disconnected"),
    );
    assert!(w.close().success(), "{}", w.out());
    a.kind("headless", 20.0);
    r.connect(&mut a);
    assert_eq!(a.ok("capture_status", json!({}))["capturing"], false);
    r.ended_capture(&mut a, Some(&uri)).unwrap();
    step(t0, "its clip listed");
    a.ok("camera_release", json!({}));
    assert!(a.close().success(), "{}", a.stderr());
    drop((a, w));
    // Activity's Stop agents' jobs
    let e = r.ep("e2");
    let more = format!(",camera,activity=agents{}", presses(&r.t));
    let mut w = r.window("discstop", &e, &r.d, &more);
    assert!(until(60.0, || e.exists()), "no socket:\n{}", w.out());
    let mut a = r.mcp(&e, "");
    a.kind("window", 30.0);
    r.on(&mut a, &w);
    r.record(&mut a, "x5disc's second recording");
    heads(&w, "Stop agents' jobs", 30.0);
    press(&r.t, &w, &["stop"]);
    let o = w.said("x5desk: activity: stop asked: ", 10.0);
    let q = (o.lines())
        .find_map(|l| l.strip_prefix("x5desk: activity: stop asked: "))
        .unwrap();
    println!("  asked: {q}");
    assert!(q.contains("A recording an agent started: 0:"), "{q}");
    press(&r.t, &w, &["stop-yes"]);
    let p = "x5desk: activity: stopped agents' jobs: ";
    let o = w.said(p, 45.0);
    let said = (o.lines())
        .find_map(|l| l.strip_prefix(p))
        .unwrap()
        .to_string();
    let uri = stopped_uri(&said).unwrap_or_else(|| panic!("{said}"));
    // the camera's capture state follows its stop a moment later
    let idle = |a: &mut Kid| a.ok("status", json!({}))["camera"]["recording"] == false;
    assert!(until(10.0, || idle(&mut a)), "still recording");
    step(t0, &format!("Stop agents' jobs: {said}"));
    assert!(w.close().success(), "{}", w.out());
    a.kind("headless", 20.0);
    r.connect(&mut a);
    assert_eq!(a.ok("capture_status", json!({}))["capturing"], false);
    r.ended_capture(&mut a, Some(&uri)).unwrap();
    step(t0, "its clip listed");
    a.ok("camera_release", json!({}));
    assert!(a.close().success(), "{}", a.stderr());
}

/// x5player: the player tools on the run's own recording (x5resume's download, else a short clip recorded and
/// downloaded now): open, seek, view, its `.lrv` alone.
fn x5_player(r: &Rig) {
    let t0 = Instant::now();
    let e = r.ep("e1");
    let mut w = r.window("player", &e, &r.d, ",camera");
    assert!(until(60.0, || e.exists()), "no socket:\n{}", w.out());
    let mut a = r.mcp(&e, "");
    a.kind("window", 30.0);
    r.on(&mut a, &w);
    let (mut got, mut secs) = {
        let b = lock(&r.book);
        (b.files.clone(), b.files_s)
    };
    if got.is_empty() || !got.iter().all(|p| p.exists()) {
        let c = r.clip(&mut a, 3, "x5player's clip");
        let j = a.ok("album_download", json!({ "keys": [c.key] }))["job"].clone();
        let v = a.ok_in("job_wait", json!({ "job": j, "wait_s": 50 }), 60);
        assert_eq!(v["state"], "done", "{v}");
        (got, secs) = (files(&v), 3);
        step(t0, &format!("a 3 s clip of the run's downloaded: {got:?}"));
    }
    let ext = |x: &str| {
        (got.iter())
            .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(x)))
            .cloned()
    };
    let (main, lrv) = match r.cam {
        Cam::Real => (
            ext("insv").unwrap_or_else(|| panic!("no .insv: {got:?}")),
            ext("lrv"),
        ),
        // the simulated camera's files are no recordings: synth's patterned one stands in (H.264), its copy named as
        // an `.lrv` for the proxy alone
        Cam::Sim => {
            println!(
                "  the simulated camera's clip is no recording: synth's patterned one stands in"
            );
            let s = patterned(&r.d);
            (s.clone(), Some(s))
        }
    };
    let fi = a.ok("file_info", json!({ "path": main }));
    let codec = (fi["mp4"]["tracks"].as_array().into_iter().flatten())
        .find(|t| t["handler"] == "vide")
        .map(|t| t["codec"].as_str().unwrap_or("?").to_string());
    println!(
        "  {}: codec {codec:?}, the trailer's size {} ({})",
        main.display(),
        fi["trailer"]["dimension"],
        fi["trailer"]["resolution"]
    );
    if r.real() {
        let c = codec.as_deref().unwrap_or("?");
        assert!(["hvc1", "hev1", "avc1", "avc3"].contains(&c), "{fi}");
        if !c.starts_with("hv") && !c.starts_with("he") {
            r.unreached("an H.264 recording (the camera's settings): H.265 not tried");
        }
    }
    // a timed clip of the run's holds its seconds (on the X5; failing the case at its end)
    let held = holds(r, &fi, secs as f64);
    let o = a.ok_in("open_file", json!({ "path": main }), 90);
    println!("  open_file: {o}");
    assert_eq!(
        (&o["kind"], &o["opened_by_agent"], &o["proxy"]),
        (&json!("video"), &json!(true), &json!(false)),
        "{o}"
    );
    let (n, fps, len) = (
        o["frames"].as_u64().unwrap(),
        o["fps"].as_f64().unwrap(),
        o["duration_s"].as_f64().unwrap(),
    );
    assert!(
        n > 0 && fps > 0.0 && (n as f64 / fps - len).abs() < 0.2,
        "{o}"
    );
    if !r.real() {
        // [`holds`] reads `file_info`'s answer as the X5's check needs it: synth's video length, open_file's
        let v = vlen(&fi);
        assert!(
            v.is_some_and(|v| (v - len).abs() < 0.2),
            "{v:?} against {len}: {fi}"
        );
    }
    // the size as the trailer gives it (`file_info`'s `dimension`: a lens square, the sphere twice as wide; a stored
    // size as it is); an X5's is an equirect's, 2:1
    let (ww, hh) = (o["width"].as_u64().unwrap(), o["height"].as_u64().unwrap());
    let dim = |i: usize| fi["trailer"]["dimension"][i].as_u64().unwrap_or(0);
    let want = match [dim(0), dim(1)] {
        [0, _] | [_, 0] => None,
        [x, y] if x == y => Some([2 * x, x]),
        d => Some(d),
    };
    match (r.real(), want) {
        (true, None) => panic!("no size in the trailer: {fi}"),
        (true, Some(d)) => {
            assert_eq!([ww, hh], d, "the trailer's size: {o}");
            assert_eq!(ww, 2 * hh, "an equirect: {o}");
        }
        (false, Some(d)) => assert_eq!([ww, hh], d, "the trailer's size: {o}"),
        (false, None) => {
            println!("  synth's trailer has no size: the lens pictures' ({ww} × {hh})")
        }
    }
    step(
        t0,
        &format!("open_file: {n} frames at {fps} fps, {len} s, {ww} × {hh}"),
    );
    let at = |a: &mut Kid, s: f64| {
        let v = a.ok("seek", json!({ "time_s": s }));
        assert!((v["time_s"].as_f64().unwrap() - s).abs() < 0.1, "{v}");
        frame(a)
    };
    // two times inside the clip however short (S9's 3 s clip held 0.868 s: 1 s was past its end)
    let (t1, t2) = seeks(n, fps);
    let (v1, p1, n1) = at(&mut a, t1);
    let (v2, p2, n2) = at(&mut a, t2);
    for x in [n1, n2] {
        assert!(x[0] <= 1568 && x[1] <= 1568, "{x:?}");
    }
    assert!(v2["frame"].as_u64() > v1["frame"].as_u64(), "{v1} {v2}");
    assert!(p1 != p2, "two times, two pictures");
    step(
        t0,
        &format!(
            "view_frame at {t1:.3} s and {t2:.3} s: {n1:?}, {:.1} apart",
            apart(&p1, &p2)
        ),
    );
    a.ok("set_view", json!({ "yaw_deg": 90, "pitch_deg": 60 }));
    let (_, p3, _) = frame(&mut a);
    let d = apart(&p2, &p3);
    assert!(d > 2.0, "another view, another picture: {d}");
    step(t0, &format!("set_view turned: {d:.1} apart"));
    // its `.lrv` alone: in a folder of its own (beside its `.insv` the Viewer pairs them and plays the main file), the
    // folder gone however the case ends
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let alone = Gone(r.d.join("agent").join("lrv-alone"));
    match lrv {
        None => r.unreached("no .lrv came with the recording: its proxy alone not tried"),
        Some(l) => {
            let _ = std::fs::remove_dir_all(&alone.0);
            std::fs::create_dir_all(&alone.0).unwrap();
            let name = match r.cam {
                Cam::Real => l.file_name().unwrap().to_os_string(),
                Cam::Sim => "LRV_20260101_120000_01_001.lrv".into(),
            };
            let copy = alone.0.join(name);
            if std::fs::hard_link(&l, &copy).is_err() {
                std::fs::copy(&l, &copy).unwrap();
            }
            let o = a.ok_in("open_file", json!({ "path": copy }), 90);
            println!("  open_file of the .lrv alone: {o}");
            assert_eq!(o["proxy"], true, "{o}");
            let p = std::fs::canonicalize(o["path"].as_str().unwrap_or_default());
            assert_eq!(p.ok(), std::fs::canonicalize(&copy).ok(), "{o}");
            assert!(o["frames"].as_u64().is_some_and(|n| n > 0), "{o}");
            let (_, _, n) = frame(&mut a);
            step(
                t0,
                &format!("its .lrv alone: the proxy, its view_frame {n:?}"),
            );
        }
    }
    assert!(w.close().success(), "{}", w.out());
    drop(alone);
    a.kind("headless", 20.0);
    assert!(a.close().success(), "{}", a.stderr());
    // a clip short of its seconds, once the case's evidence is all taken
    if let Some(e) = held {
        panic!("{e}")
    }
}

/// x5delete: the run's items deleted, timed (TODO stage 1: the app's 200-URI requests, an agent's 10).
fn x5_delete(r: &Rig) {
    r.tiers(true);
    let e = r.ep("e1");
    let mut h = r.mcp(&e, "");
    h.kind("headless", 30.0);
    r.ready(&mut h);
    r.connect(&mut h);
    assert!(
        until(15.0, || tools(&mut h).iter().any(|t| t == "camera_delete")),
        "no delete tier"
    );
    let now = r.album(&mut h);
    let mut keys = lock(&r.book).deletable(&now);
    if keys.is_empty() {
        println!("  nothing of the run's on the card");
    }
    // the smallest one or two alone (by their files), then the rest in one request
    let files = |k: &String| now.iter().find(|i| i.key == *k).map_or(0, |i| i.uris.len());
    keys.sort_by_key(files);
    let singles = match keys.len() {
        0 | 1 => 0,
        2 => 1,
        _ => 2,
    };
    let mut alone: Vec<(usize, f64)> = vec![];
    // each request answered within the case's bound, what follows it kept: a delete that hangs fails as itself
    let keep = Duration::from_secs(15);
    for i in 0..singles {
        let (v, t, n) = r.delete(&mut h, &keys[i..i + 1], r.left(keep));
        let ms = t.as_secs_f64() * 1e3;
        println!("  alone: 1 item ({n} files) in {ms:.0} ms: {}", v["note"]);
        alone.push((n, ms));
    }
    if keys.len() > singles {
        let rest = &keys[singles..];
        let (v, t, n) = r.delete(&mut h, rest, r.left(keep));
        let ms = t.as_secs_f64() * 1e3;
        println!(
            "  one request: {} items ({n} files) in {ms:.0} ms, {:.0} ms an item, {:.0} ms a file: {}",
            rest.len(),
            ms / rest.len() as f64,
            ms / n.max(1) as f64,
            v["note"]
        );
        // a request's own cost and a file's, from the ones alone against the batch: what the app's request of 200
        // files and an agent's of 10 would take
        let k = alone.len() as f64;
        let (fa, ta) =
            (alone.iter()).fold((0.0, 0.0), |s, x| (s.0 + x.0 as f64 / k, s.1 + x.1 / k));
        let per = (ms - ta) / (n as f64 - fa);
        if alone.is_empty() || n as f64 <= fa {
        } else if per <= 0.0 {
            println!(
                "  the times do not grow with the files here: no estimate for 200 files and 10"
            );
        } else {
            let base = ta - per * fa;
            println!(
                "  ≈ {base:.0} ms a request and {per:.0} ms a file: the app's request of 200 files ≈ {:.1} s, an \
                 agent's of 10 ≈ {:.1} s (each call also lists the album after it)",
                (base + 200.0 * per) / 1e3,
                (base + 10.0 * per) / 1e3
            );
        }
    }
    let now = r.album(&mut h);
    let left = lock(&r.book).deletable(&now);
    assert!(left.is_empty(), "still on the card: {left:?}");
    r.tiers(false);
    h.ok("camera_release", json!({}));
    assert!(h.close().success(), "{}", h.stderr());
}

/// The run's own rules, checked on every run of the window tests (no window, no camera): the own-item rule, the
/// starting state, the guard, the summary.
pub fn checks() {
    QUIET.store(true, Relaxed);
    own_items();
    own_diff();
    pending_check();
    claim_check();
    settle_check();
    opt_in_check();
    steps_check();
    QUIET.store(false, Relaxed);
    start_check();
    guard_check();
    summary_check();
    budget_check();
    scratch_check();
    said_check();
    length_check();
    assert!(wanted(None, "x5held") && wanted(Some("hosts,x5"), "x5held"));
    assert!(!wanted(Some("hosts,x5held"), "x5lend") && named(Some("x5lend")));
    assert!(!named(None) && !named(Some("hosts,quit")));
    println!(
        "window: the real-X5 run's rules checked (own items, its captures left pending and their claims, start, guard, \
         summary, budget, its end's steps, its dir, its opt-in, its readings, its clips' lengths and seeks)"
    );
}

/// An item: a video by its first file's `.insv`, else a photo.
fn it(key: &str, uris: &[&str], size: u64) -> Item {
    let kind = match uris.first().is_some_and(|u| u.ends_with(".insv")) {
        true => "video",
        false => "photo",
    };
    Item {
        key: key.into(),
        kind: kind.into(),
        uris: uris.iter().map(|u| u.to_string()).collect(),
        size,
    }
}

/// An item is the run's when a capture answer of its named it and it was not on the card at the start: never the
/// user's, never one holding a file the card had; one not listed yet is claimed once listed; what may be deleted is
/// the run's items listed now, nothing else.
fn own_items() {
    let user = vec![
        it("A", &["/DCIM/a.insv", "/DCIM/a.lrv"], 10),
        it("B", &["/DCIM/b.jpg"], 5),
    ];
    let mut l = Ledger::new(user.clone());
    let c = it("C", &["/DCIM/c.insv", "/DCIM/c.lrv"], 20);
    let now = [user.clone(), vec![c.clone()]].concat();
    assert_eq!(l.named(&now, "/DCIM/c.lrv", "a clip"), Ok(Some(c.clone())));
    assert!(l.named(&now, "A", "x").is_err(), "the user's item");
    assert!(
        l.named(&now, "/DCIM/b.jpg", "x").is_err(),
        "the user's file"
    );
    let d = it("D", &["/DCIM/d.insp"], 3);
    assert_eq!(l.named(&now, "D", "a photo"), Ok(None));
    assert_eq!(l.deletable(&now), ["C"], "D not listed yet");
    let with = [now.clone(), vec![d.clone()]].concat();
    assert!(l.seen(&with).is_empty());
    // new by its key, but with a file the card had: not the run's
    let h = it("H", &["/DCIM/h.insv", "/DCIM/b.jpg"], 9);
    let all = [with.clone(), vec![h.clone()]].concat();
    assert!(l.named(&all, "H", "x").is_err());
    let mut del = l.deletable(&all);
    del.sort();
    assert_eq!(del, ["C", "D"]);
    // listed now with a file the card had: no longer deletable; one gone: not asked for
    let odd = it("C", &["/DCIM/c.insv", "/DCIM/a.lrv"], 20);
    assert!(l.deletable(&[odd]).is_empty());
    assert_eq!(l.deletable(&[user[0].clone(), d.clone()]), ["D"]);
    // claimed once however often named
    assert_eq!(l.named(&all, "C", "again"), Ok(Some(c)));
    assert_eq!(l.ours.len(), 2);
}

/// The album's diff right after one capture of the run's: the one new item of its kind is the run's; two new where one
/// was made (another from elsewhere meanwhile, the user's shutter) claims neither, nor does one of another kind (a
/// photo's diff and the user's clip) or one that holds a file the card had, and an item that appears between captures
/// is never claimed.
fn own_diff() {
    let user = vec![it("A", &["/DCIM/a.insv"], 10)];
    let mut l = Ledger::new(user.clone());
    let e = it("E", &["/DCIM/e.insv", "/DCIM/e.lrv"], 9);
    let after = [user.clone(), vec![e.clone()]].concat();
    assert_eq!(
        l.diff(&user, &after, 1, "video", "a recording"),
        [e.clone()]
    );
    let (f, g) = (it("F", &["/DCIM/f.insv"], 9), it("G", &["/DCIM/g.jpg"], 1));
    let more = [after.clone(), vec![f.clone(), g.clone()]].concat();
    assert_eq!(l.diff(&after, &more, 1, "video", "a recording"), []);
    assert_eq!(l.strays.len(), 2);
    let h = it("H", &["/DCIM/h.insv", "/DCIM/a.insv"], 9);
    let all = [more.clone(), vec![h]].concat();
    assert_eq!(l.diff(&more, &all, 1, "video", "a recording"), []);
    // a photo's whose answer named no file, and the one new item the user's clip: not the run's
    let u = it("U", &["/DCIM/u.insv"], 5);
    let with = [all.clone(), vec![u]].concat();
    assert_eq!(l.diff(&all, &with, 1, "photo", "a photo"), []);
    // an item of elsewhere between captures, then the run's next capture: only its own
    let x = it("X", &["/DCIM/x.jpg"], 1);
    let y = it("Y", &["/DCIM/y.insv"], 1);
    let b = [with.clone(), vec![x.clone()]].concat();
    let c = [b.clone(), vec![y.clone()]].concat();
    assert_eq!(l.diff(&b, &c, 1, "video", "a recording"), [y]);
    let mut del = l.deletable(&c);
    del.sort();
    assert_eq!(del, ["E", "Y"], "never the user's, the strays or X");
}

/// A capture of the run's still pending when a case failed ([`decide`]): never begun (refused, unanswered) it claims
/// nothing, also with a foreign item new on the card and the user's recording running (left alone); begun, its item is
/// the one its host said it stopped, since it began only (an older stop line is not its), or the clip of the camera's
/// recording if that began with the run's start, never one begun later or of unknown time.
fn pending_check() {
    let t = Instant::now();
    let at = |s: u64| t + Duration::from_secs(s);
    let p = |ok: Option<u64>| Pending {
        before: vec![],
        what: "a recording".into(),
        rec: true,
        mark: Mark::default(),
        sent: at(10),
        ok: ok.map(at),
    };
    let leave = |a: Act| matches!(a, Act::Leave(_));
    let stop = "2026 x5desk-test stopped the recording this host started: /DCIM/Camera01/VID_9_00_9.insv\n";
    // never begun: nothing claimed, nothing stopped
    assert!(leave(decide(&p(None), true, Some(5), "", at(20))));
    assert!(leave(decide(&p(None), true, Some(10), "", at(20))));
    assert!(leave(decide(&p(None), false, None, "", at(20))));
    // begun and stopped by its host (its end, a Disconnect): that clip, also with the user's recording running now
    // (what the ledger then holds: `settle_check`)
    let a = decide(&p(Some(11)), true, Some(2), stop, at(60));
    assert_eq!(a, Act::Claim("/DCIM/Camera01/VID_9_00_9.insv".into()));
    // one capture pending at a time: a second refused, the first kept (never replaced, its record lost)
    let mut l = Ledger::new(vec![]);
    assert_eq!(l.begin(p(Some(11))), Ok(()));
    let mut q = p(None);
    q.what = "another".into();
    let e = l.begin(q).unwrap_err();
    assert!(e.contains("a recording still unsettled"), "{e}");
    assert_eq!(l.pending.map(|p| p.what).as_deref(), Some("a recording"));
    // still recording since the run's start (the camera's capture time): stopped; begun later or of unknown time
    // (the user's after the run's ended unsaid): left alone
    assert_eq!(decide(&p(Some(11)), true, Some(50), "", at(60)), Act::Stop);
    assert_eq!(decide(&p(Some(11)), true, Some(52), "", at(60)), Act::Stop);
    assert!(leave(decide(&p(Some(11)), true, Some(20), "", at(60))));
    assert!(leave(decide(&p(Some(11)), true, Some(60), "", at(60))));
    assert!(leave(decide(&p(Some(11)), true, None, "", at(60))));
    // a photo's pending is never stopped
    let mut ph = p(Some(11));
    ph.rec = false;
    assert!(leave(decide(&ph, true, Some(50), "", at(60))));
    // the log since it began: a stop line before its mark is not its
    let d = std::env::temp_dir().join(format!("x5win-since-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("mcp.log"), stop).unwrap();
    let m = mark(&d);
    assert!(leave(decide(
        &p(Some(11)),
        false,
        None,
        &since(&d, m),
        at(60)
    )));
    std::fs::remove_dir_all(&d).unwrap();
}

/// `f` run with its panics kept quiet (no panic hook's message): its value, or its panic's message.
fn quiet<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = std::panic::catch_unwind(AssertUnwindSafe(f));
    std::panic::set_hook(hook);
    r.map_err(|p| panicked(&*p))
}

/// A host for the clean-up's checks: the card it lists (`album_list` refused, as while the camera records, `refuse`
/// times first), what `capture_record`'s stop names and adds to the card (none: the stop fails), the calls it got.
struct FakeHost {
    card: Vec<Item>,
    refuse: usize,
    stop: Option<Item>,
    sent: Vec<String>,
}

impl FakeHost {
    fn new(card: Vec<Item>, stop: Option<Item>) -> FakeHost {
        FakeHost {
            card,
            refuse: 0,
            stop,
            sent: vec![],
        }
    }

    fn call(&mut self, n: &str, _: Value) -> Value {
        self.sent.push(n.into());
        let ok = |v: Value| json!({ "result": { "isError": false, "structuredContent": v } });
        let no = |e: &str| json!({ "result": { "isError": true, "content": [{ "type": "text", "text": e }] } });
        match n {
            "album_list" if self.refuse > 0 => {
                self.refuse -= 1;
                no("the camera is recording: its files are listed once it stops")
            }
            "album_list" => {
                let items: Vec<Value> = (self.card.iter())
                    .map(|i| json!({ "key": i.key, "kind": i.kind, "uris": i.uris, "size_bytes": i.size }))
                    .collect();
                ok(json!({ "items": items, "more": false }))
            }
            "capture_record" => match self.stop.take() {
                Some(i) => {
                    let v = json!({ "key": i.key, "uri": i.uris[0], "capturing": false });
                    self.card.push(i);
                    ok(v)
                }
                None => no("no answer to the stop within 45 s"),
            },
            _ => panic!("the fake host has no {n}"),
        }
    }
}

/// A claim of the run's: the name kept before any listing, so a listing refused (the camera recording, a slow card)
/// or one that panics (no answer) leaves it to the end, which claims it once listed; a listing refused once is waited
/// out; a name the card had at the start is refused and kept nowhere.
fn claim_check() {
    let user = vec![it("A", &["/DCIM/a.insv"], 10)];
    let c = it("C", &["/DCIM/c.insv", "/DCIM/c.lrv"], 20);
    let all = [user.clone(), vec![c.clone()]].concat();
    // a bound that must run out (every listing refused), and one that a stall of this process never meets (claimed at
    // the second listing, 200 ms on)
    let (quick, slack) = (Duration::from_millis(150), Duration::from_secs(3));
    let book = Mutex::new(Ledger::new(user.clone()));
    let mut h = FakeHost::new(all.clone(), None);
    h.refuse = 1;
    let got = claim_by(
        &book,
        &mut |n, a| h.call(n, a),
        "/DCIM/c.lrv",
        "a clip",
        slack,
    );
    assert_eq!(got, c);
    assert!(lock(&book).names.is_empty());
    assert_eq!(h.sent, ["album_list", "album_list"]);
    for panics in [false, true] {
        let book = Mutex::new(Ledger::new(user.clone()));
        let mut h = FakeHost::new(all.clone(), None);
        h.refuse = usize::MAX;
        let mut call = |n: &str, a: Value| match panics {
            true => panic!("no answer to {n}"),
            false => h.call(n, a),
        };
        let e = quiet(|| claim_by(&book, &mut call, "/DCIM/c.insv", "a clip", quick)).unwrap_err();
        assert!(e.contains("not listed") || e.contains("no answer"), "{e}");
        assert!(!book.is_poisoned());
        let mut b = lock(&book);
        assert_eq!(
            b.names,
            [("/DCIM/c.insv".to_string(), "a clip".to_string())]
        );
        assert!(b.seen(&all).is_empty() && b.names.is_empty());
        assert_eq!(b.deletable(&all), ["C"]);
    }
    let book = Mutex::new(Ledger::new(user.clone()));
    let mut h = FakeHost::new(all.clone(), None);
    let e = quiet(|| claim_by(&book, &mut |n, a| h.call(n, a), "A", "x", quick)).unwrap_err();
    assert!(e.contains("never the run's"), "{e}");
    let b = lock(&book);
    assert!(b.names.is_empty() && b.ours.is_empty() && b.deletable(&all).is_empty());
}

/// The clean-up's settling of a capture left pending ([`settle_pending`], through a fake host): never begun, with the
/// user's recording running and a foreign item new on the card, nothing is stopped, listed or claimed; stopped by its
/// host (a line since its mark), its clip alone is claimed, also after a listing refused; still recording since the
/// run's start with its host gone unsaid, it is stopped and its clip claimed, never the foreign item; a stop that fails
/// leaves it pending for the end; nothing pending, nothing sent.
fn settle_check() {
    let t = Instant::now();
    let at = |s: u64| t + Duration::from_secs(s);
    let user = vec![it("A", &["/DCIM/a.insv"], 10)];
    let f = it("F", &["/DCIM/Camera01/IMG_8_00_8.insp"], 9);
    let c = it(
        "C",
        &[
            "/DCIM/Camera01/VID_9_00_9.insv",
            "/DCIM/Camera01/LRV_9_01_9.lrv",
        ],
        20,
    );
    // the claims' bound, which none must meet (claimed at the second listing at most, 200 ms on)
    let within = Duration::from_secs(3);
    let p = |ok: Option<u64>| Pending {
        before: user.clone(),
        what: "a recording".into(),
        rec: true,
        mark: Mark::default(),
        sent: at(10),
        ok: ok.map(at),
    };
    let st = |cap: bool, s: Option<u64>| json!({ "capturing": cap, "capturing_for_s": s });
    let book = |p: Option<Pending>| {
        let mut l = Ledger::new(user.clone());
        l.pending = p;
        Mutex::new(l)
    };
    let stop = "2026 x5desk-test stopped the recording this host started: /DCIM/Camera01/VID_9_00_9.insv\n";
    // never begun: the user's recording and a foreign item
    let b = book(Some(p(None)));
    let mut h = FakeHost::new([user.clone(), vec![f.clone()]].concat(), None);
    let a = settle_pending(
        &b,
        &mut |n, x| h.call(n, x),
        &st(true, Some(5)),
        |_| String::new(),
        at(20),
        within,
    );
    assert!(matches!(a, Some(Act::Leave(_))), "{a:?}");
    assert!(h.sent.is_empty(), "{:?}", h.sent);
    let l = lock(&b);
    assert!(l.pending.is_none() && l.ours.is_empty() && l.names.is_empty());
    assert!(l.deletable(&h.card).is_empty());
    drop(l);
    // stopped by its host, the user's recording running now, its first listing refused
    let b = book(Some(p(Some(11))));
    let mut h = FakeHost::new([user.clone(), vec![f.clone(), c.clone()]].concat(), None);
    h.refuse = 1;
    let a = settle_pending(
        &b,
        &mut |n, x| h.call(n, x),
        &st(true, Some(2)),
        |_| stop.into(),
        at(60),
        within,
    );
    assert_eq!(a, Some(Act::Claim(c.uris[0].clone())));
    assert_eq!(h.sent, ["album_list", "album_list"], "no stop");
    assert_eq!(lock(&b).deletable(&h.card), ["C"]);
    // its host gone unsaid, the camera recording since the run's start: stopped, its clip the run's
    let b = book(Some(p(Some(11))));
    let mut h = FakeHost::new([user.clone(), vec![f.clone()]].concat(), Some(c.clone()));
    let a = settle_pending(
        &b,
        &mut |n, x| h.call(n, x),
        &st(true, Some(50)),
        |_| String::new(),
        at(60),
        within,
    );
    assert_eq!(a, Some(Act::Stop));
    assert_eq!(h.sent, ["capture_record", "album_list"]);
    let l = lock(&b);
    assert_eq!(l.deletable(&h.card), ["C"]);
    assert_eq!(l.settled, [("a recording".to_string(), Act::Stop)]);
    assert!(l.pending.is_none());
    drop(l);
    // its stop fails: still pending, for the end's try
    let b = book(Some(p(Some(11))));
    let mut h = FakeHost::new(user.clone(), None);
    let call = &mut |n: &str, x: Value| h.call(n, x);
    let e = quiet(|| {
        settle_pending(
            &b,
            call,
            &st(true, Some(50)),
            |_| String::new(),
            at(60),
            within,
        )
    })
    .unwrap_err();
    assert!(e.contains("its stop"), "{e}");
    assert!(lock(&b).pending.is_some() && lock(&b).ours.is_empty());
    // nothing pending: nothing sent
    let b = book(None);
    let mut h = FakeHost::new(user.clone(), None);
    let a = settle_pending(
        &b,
        &mut |n, x| h.call(n, x),
        &st(true, Some(50)),
        |_| stop.into(),
        at(60),
        within,
    );
    assert_eq!(a, None);
    assert!(h.sent.is_empty());
}

/// With `X5_CAMERA_WINDOW` set, libtest's arguments that leave the test `window` out are refused (the opt-in run never
/// passes having run nothing), and so is a case list naming anything but its cases ([`unknown`]); without it they skip
/// it as before, and only a name like the run's that is none of its cases is refused.
fn opt_in_check() {
    let a = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(crate::go(a(&[]), true), Ok(true));
    assert_eq!(crate::go(a(&["window", "--nocapture"]), true), Ok(true));
    for x in [&["x5held"][..], &["--skip", "window"], &["--ignored"]] {
        assert!(crate::go(a(x), true).is_err(), "{x:?}");
        assert_eq!(crate::go(a(x), false), Ok(false), "{x:?}");
    }
    // `X5_WINDOW_CASES`: on the X5 only its cases (or `x5`), each by its whole name; without it an `x5…` typo
    for o in [None, Some("x5"), Some("x5held,x5lend"), Some("x5delete,x5")] {
        assert_eq!(unknown(o, true), None, "{o:?}");
    }
    for o in [
        "x5hled",
        "x5guards",
        "hosts",
        "",
        "x5held,x5hold",
        "x5held, x5lend",
        "x5held,",
    ] {
        let e = unknown(Some(o), true).unwrap_or_default();
        assert!(
            e.contains("not among") && e.contains("x5handover"),
            "{o:?}: {e}"
        );
    }
    for o in [
        None,
        Some("hosts"),
        Some("hosts,x5guards,x5held"),
        Some("x5,quit"),
    ] {
        assert_eq!(unknown(o, false), None, "{o:?}");
    }
    assert!(unknown(Some("hosts,x5hled"), false).is_some_and(|e| e.contains("x5hled")));
}

/// The run begins only idle in plain Video or Photo, 360, a mode x5desk ran on an X5; else it names what it found.
fn start_check() {
    let st = |m: &str, lens: &str, cap: bool, tested: bool| {
        let mode = json!({ "name": m, "label": "L", "tested": tested });
        json!({ "mode": mode, "lens": lens, "capturing": cap })
    };
    for m in MODES {
        assert_eq!(start_mode(&st(m, "360", false, true)), Ok(m.to_string()));
    }
    for (s, why) in [
        (
            st("VIDEO_TIMELAPSE", "360", false, true),
            "not plain Video or Photo",
        ),
        (st("VIDEO_NORMAL", "360", true, true), "it captures"),
        (
            st("VIDEO_NORMAL", "single lens", false, true),
            "single-lens",
        ),
        (
            st("PHOTO_SINGLE", "360", false, false),
            "not a mode x5desk ran",
        ),
        (json!({}), "it captures"),
    ] {
        let e = start_mode(&s).unwrap_err();
        assert!(
            e.contains(why) && e.contains("plain Video or Photo, 360"),
            "{e}"
        );
    }
    assert!(
        start_mode(&st("VIDEO_TIMELAPSE", "360", false, true))
            .unwrap_err()
            .contains("VIDEO_TIMELAPSE")
    );
}

/// The guard: no delete but of the keys handed over, all of the card's files and nothing else asked, no setting
/// changed but the one set back, no Wi-Fi connect, no mode the end does not set back, no tool it does not call (an
/// allowlist: an unknown one, a favourite, a mark, a card, a format refused); the run's own tools pass.
fn guard_check() {
    let mut l = Leave::default();
    let del = |k: Value| json!({ "keys": k });
    assert!(allowed("camera_delete", &del(json!(["C"])), &l).is_err());
    l.delete = vec!["C".into(), "D".into()];
    assert!(allowed("camera_delete", &del(json!(["C"])), &l).is_ok());
    assert!(allowed("camera_delete", &del(json!(["D", "C"])), &l).is_ok());
    let no = json!({ "keys": ["C"], "downloaded_only": false });
    assert!(allowed("camera_delete", &no, &l).is_ok());
    assert!(allowed("camera_delete", &del(json!(["C", "A"])), &l).is_err());
    assert!(allowed("camera_delete", &del(json!([])), &l).is_err());
    assert!(allowed("camera_delete", &json!({}), &l).is_err());
    let only = json!({ "keys": ["C"], "downloaded_only": true });
    assert!(allowed("camera_delete", &only, &l).is_err());
    let more = json!({ "keys": ["C"], "card": "sd" });
    assert!(allowed("camera_delete", &more, &l).is_err());
    let wb = json!({ "key": "white_balance", "value": "AUTO" });
    assert!(allowed("capture_set", &wb, &l).is_err());
    l.set = Some(("white_balance".into(), "AUTO".into()));
    assert!(allowed("capture_set", &wb, &l).is_ok());
    let other = json!({ "key": "white_balance", "value": "DAYLIGHT" });
    assert!(allowed("capture_set", &other, &l).is_err());
    let iso = json!({ "key": "iso", "value": "AUTO" });
    assert!(allowed("capture_set", &iso, &l).is_err());
    assert!(allowed("camera_connect", &json!({ "wifi_ip": "192.168.42.1" }), &l).is_err());
    assert!(allowed("camera_connect", &json!({}), &l).is_ok());
    for m in MODES {
        assert!(
            allowed("capture_mode", &json!({ "mode": m }), &l).is_ok(),
            "{m}"
        );
    }
    let lapse = json!({ "mode": "VIDEO_TIMELAPSE" });
    assert!(allowed("capture_mode", &lapse, &l).is_err());
    for x in ["start", "stop", "wait"] {
        assert!(
            allowed("capture_record", &json!({ "action": x }), &l).is_ok(),
            "{x}"
        );
    }
    assert!(allowed("capture_record", &json!({ "action": "mark" }), &l).is_err());
    for n in [
        "camera_format",
        "camera_favourite",
        "capture_mark",
        "card_open",
        "card_close",
        "album_source",
        "some_tool_mcp_adds_later",
    ] {
        assert!(allowed(n, &json!({}), &l).is_err(), "{n}");
    }
    for n in TOOLS {
        assert!(allowed(n, &json!({}), &l).is_ok(), "{n}");
    }
}

/// The summary: each case's outcome and time, what the end found wrong and the strays apart, how the camera ends, the
/// time against the budget, the counts; what fails the run: a failed case, anything wrong at the end, and in the dry
/// run a case that did not reach what it was to show.
fn summary_check() {
    let mut s = Summary {
        what: "a test".into(),
        rows: vec![
            ("begin".into(), Outcome::Passed, 4.04),
            (
                "x5held".into(),
                Outcome::Failed("no socket\nmore".into()),
                61.0,
            ),
            (
                "x5resume".into(),
                Outcome::Unreached("too fast".into()),
                80.0,
            ),
            (
                "x5player".into(),
                Outcome::NotRun("the run's 15 minutes were spent".into()),
                0.0,
            ),
        ],
        made: 3,
        deleted: 2,
        bad: vec!["K (VID_1.insv): the run's, still on the card".into()],
        strays: vec!["S (IMG_2.insp): new on the card, not the run's: left alone".into()],
        camera: vec!["VIDEO_NORMAL as it began".into()],
        took: 905.0,
    };
    assert_eq!((s.failed(false), s.failed(true)), (1, 2));
    let t = s.text();
    for l in [
        "x5 camera window: summary, on a test\n",
        "  begin       passed in 4.0 s\n",
        "  x5held      FAILED in 61.0 s: no socket\n",
        "  x5resume    not reached in 80.0 s: too fast\n",
        "  x5player    not run: the run's 15 minutes were spent\n",
        "  the card: 3 items made by the run, 2 deleted; WRONG at the end (the run fails):\n",
        "    K (VID_1.insv): the run's, still on the card\n",
        "  new on the card, not the run's (left alone):\n    S (IMG_2.insp): new on the card",
        "  the camera: VIDEO_NORMAL as it began\n",
        "  it took 905 s, OVER its 15 minutes\n",
    ] {
        assert!(t.contains(l), "{l:?} in:\n{t}");
    }
    assert!(
        t.ends_with(
            "x5 camera window: 1 passed, 1 failed, 1 not reached, 1 not run; 1 wrong at the end"
        ),
        "{t}"
    );
    assert!(!t.contains("more"), "a failure's first line: {t}");
    // the cases passed, the end wrong: failed; strays alone: passed; not reached: a failure in the dry run only
    s.rows.retain(|r| !matches!(r.1, Outcome::Failed(_)));
    assert!(!s.passed(false));
    s.bad.clear();
    assert!(s.passed(false) && !s.passed(true));
    let ok = Summary::default().text();
    assert!(
        ok.contains("0 items made by the run, 0 deleted; nothing left behind or changed")
            && ok.contains("it took 0 s, within its 15 minutes")
            && !ok.contains("new on the card"),
        "{ok}"
    );
    // an end that never stored what it found (ended past its bound): wrong, never "nothing left behind"
    let mut s = Summary::default();
    s.end(End::default());
    let t = s.text();
    assert!(!s.passed(false), "{t}");
    assert!(
        t.contains("WRONG at the end") && t.contains("the end did not finish"),
        "{t}"
    );
    let mut s = Summary::default();
    s.end(End {
        done: true,
        ..Default::default()
    });
    assert!(s.passed(true) && s.text().contains("nothing left behind or changed"));
}

/// The budget: every phase past its bound by its overrun (the worst) still ends the run within its 15 minutes, the
/// clean-up after each case and the end with their whole bounds; phases that take little leave the rest to the next
/// (all cases run); a call waits no longer than its phase's bound leaves.
fn budget_check() {
    // a phase's processes get the window's own end (its hand-back) before SIGKILL, then its thread its grace
    assert_eq!(OVERRUN, END + KILL + GRACE);
    assert!(LAST >= END + KILL);
    assert_eq!(TAIL, OVERRUN + AFTER + OVERRUN + FINISH + OVERRUN + LAST);
    for quick in [None, Some(Duration::from_secs(10))] {
        let mut left = BUDGET - (BEGIN + OVERRUN);
        let mut ran = 0;
        for (_, _, b) in CASES {
            let Some(c) = case_bound(left, Duration::from_secs(b)) else {
                continue;
            };
            ran += 1;
            let took = quick.map_or(c + OVERRUN, |q| q.min(c));
            left = left.checked_sub(took).expect("a case over the budget");
            let a = after_bound(left);
            assert_eq!(a, AFTER, "the clean-up's whole bound");
            let took = quick.unwrap_or(a + OVERRUN);
            left = left.checked_sub(took).expect("a clean-up over the budget");
        }
        let f = finish_bound(left);
        assert_eq!(f, FINISH, "the end's whole bound");
        assert!(left >= f + OVERRUN + LAST, "over the budget: {left:?}");
        let all = quick.is_some();
        assert!(ran >= 2 && (!all || ran == CASES.len()), "{ran} cases");
    }
    assert_eq!(
        case_bound(TAIL + LEAST - Duration::from_secs(1), BUDGET),
        None
    );
    assert_eq!(after_bound(Duration::ZERO), Duration::from_secs(30));
    assert_eq!(finish_bound(Duration::ZERO), Duration::from_secs(60));
    // the end's delete waits for what its bound leaves after the steps that follow it
    let at = |s: u64| Some(Instant::now() + Duration::from_secs(s));
    assert!(
        (93..=95).contains(&left_of(at(120), ENDS)),
        "{}",
        left_of(at(120), ENDS)
    );
    assert_eq!(left_of(at(20), ENDS), 5);
    assert_eq!(left_of(Some(Instant::now()), ENDS), 5);
    assert_eq!(left_of(None, ENDS), 875);
}

/// The end's steps: one that fails is said by its first line and kept, the next still runs; its delete refused whole
/// goes on an item at a time ([`delete_each`]).
fn steps_check() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let (mut s, mut ran) = (Steps::default(), vec![]);
    s.run("delete", || panic!("camera_delete: refused\nmore"));
    s.run("mode", || ran.push("mode"));
    std::panic::set_hook(hook);
    assert_eq!(ran, ["mode"]);
    assert_eq!(s.0, ["the end's delete failed: camera_delete: refused"]);
    // the end's delete: one request; refused (an item a download still wants), one item at a time, the others go
    let keys: Vec<String> = ["C", "D", "E"].map(String::from).into();
    let mut sent: Vec<Vec<String>> = vec![];
    let mut del = |k: &[String]| {
        sent.push(k.to_vec());
        match k.iter().any(|x| x == "D") {
            true => Err(format!("{k:?} are being downloaded")),
            false => Ok(k.len()),
        }
    };
    let e = delete_each(&keys, &mut del).unwrap_err();
    assert!(e.contains(r#"one at a time: ["[\"D\"] are"#), "{e}");
    assert_eq!(sent, [&keys[..], &keys[..1], &keys[1..2], &keys[2..]]);
    sent.clear();
    let mut del = |k: &[String]| {
        sent.push(k.to_vec());
        Ok::<_, String>(k.len())
    };
    assert_eq!(delete_each(&keys, &mut del), Ok(Some(3)));
    assert_eq!(sent.len(), 1, "no request but the batch");
    let mut once = true;
    let del = |k: &[String]| match std::mem::replace(&mut once, false) {
        true => Err(format!("{k:?} refused")),
        false => Ok(k.len()),
    };
    assert_eq!(
        delete_each(&keys, del),
        Ok(None),
        "refused once, then each went"
    );
}

/// The real run's dir: an absolute path only; one with files and no mark of the run's is refused and left alone; one of
/// an earlier run's (its mark) is cleared, marked again, kept after.
fn scratch_check() {
    assert!(scratch(Path::new("rel/dir")).is_err());
    let comma = std::env::temp_dir().join(format!("x5win,scratch-{}", std::process::id()));
    let e = scratch(&comma).err().unwrap_or_default();
    let made = comma.exists();
    let _ = std::fs::remove_dir_all(&comma);
    assert!(e.contains("comma") && !made, "{e}");
    // the hook's tokens by their names: a path in a value is no token of its own
    assert_eq!(foreign(",camera,askquit=/x/realcam/msim=,quitq=now"), None);
    assert_eq!(foreign(",camera,press=/x/webcam/agents=/p"), None);
    for t in [
        ",realcam",
        ",msim=/x",
        ",camera=wireless",
        ",capture,src=webcam",
        ",agents=/y",
        ",mcp-dir=/z",
        ",ble=sim",
    ] {
        assert!(foreign(t).is_some(), "{t}");
    }
    let d = std::env::temp_dir().join(format!("x5win-scratch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("mine.txt"), b"the user's").unwrap();
    let e = scratch(&d).err().unwrap_or_default();
    assert!(e.contains("not empty"), "{e}");
    assert_eq!(std::fs::read(d.join("mine.txt")).unwrap(), b"the user's");
    std::fs::remove_file(d.join("mine.txt")).unwrap();
    let t = scratch(&d).unwrap();
    assert!(d.join(MARK).exists() && t.d.join("mcp").exists() && t.keep);
    std::fs::write(d.join("left.log"), b"").unwrap();
    drop(t);
    assert!(d.join("left.log").exists(), "kept");
    let t = scratch(&d).unwrap();
    assert!(
        !d.join("left.log").exists() && d.join(MARK).exists(),
        "cleared, marked"
    );
    drop(t);
    std::fs::remove_dir_all(&d).unwrap();
}

/// What the run reads of what processes say: the URI of a recording a host stopped (its log, the Disconnect's and
/// Stop's lines), the Capture screen's pictures, the agents' log since a mark.
fn said_check() {
    let l = "x\n2026 stopped the recording this host started: /DCIM/Camera01/VID_1_00_7.insv\ny";
    assert_eq!(
        stopped_uri(l).as_deref(),
        Some("/DCIM/Camera01/VID_1_00_7.insv")
    );
    let d =
        "0; their recording: stopped the recording this host started: /DCIM/a.insv; disconnecting";
    assert_eq!(stopped_uri(d).as_deref(), Some("/DCIM/a.insv"));
    assert_eq!(stopped_uri("the recording may still run"), None);
    let o = "x5desk: capture: preview: 0 pictures shown\nx5desk: capture: agent: none\nx5desk: capture: preview: \
             150 pictures shown\nx5desk: capture: preview: none\n";
    assert_eq!(pictures(o), [0, 150]);
    // a host's notes after earlier ones (its last ten slide on) that tell of the clock: set or a sync failed
    let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let set = "connected to X5 in 900 ms; camera clock set to 2026-12-13 10:00:00";
    let before = v(&["a", set, "disconnected"]);
    assert!(
        clock_notes(
            &before,
            &v(&[set, "disconnected", "connected to X5 in 800 ms"])
        )
        .is_empty()
    );
    let failed = v(&[
        "disconnected",
        "connected to X5 in 800 ms",
        "time sync: status 500",
    ]);
    assert_eq!(clock_notes(&before, &failed), ["time sync: status 500"]);
    assert_eq!(clock_notes(&before, &v(&["disconnected", set])), [set]);
    assert!(clock_notes(&before, &before).is_empty());
    assert_eq!(clock_notes(&[], &v(&[set])), [set]);
    // the agents' log since a mark: what came after it, across its move to `mcp.log.1` (a host's at 1 MB) too, its
    // bytes from the mark however the text splits there
    let d = std::env::temp_dir().join(format!("x5win-mark-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    assert_eq!(
        (mark(&d), since(&d, mark(&d)).as_str()),
        (Mark::default(), "")
    );
    let add = |p: &Path, s: &str| {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
            .unwrap();
        f.write_all(s.as_bytes()).unwrap()
    };
    let (cur, old) = (d.join("mcp.log"), d.join("mcp.log.1"));
    add(&cur, "a\n");
    let m = mark(&d);
    add(&cur, "b → \n");
    assert_eq!(since(&d, m), "b → \n");
    let mut mid = m;
    mid.len += 3;
    assert_eq!(
        since(&d, mid),
        "\u{fffd}\u{fffd} \n",
        "cut within a character"
    );
    std::fs::rename(&cur, &old).unwrap();
    add(&cur, "c\n");
    assert_eq!(since(&d, m), "b → \nc\n", "moved once");
    // the first file kept (its inode not taken again by the next)
    std::fs::hard_link(&old, d.join("first")).unwrap();
    std::fs::rename(&cur, &old).unwrap();
    add(&cur, "d\n");
    assert_eq!(since(&d, m), "d\n", "moved twice: what is left");
    let mut gone = m;
    gone.len = 99;
    assert_eq!(since(&d, Mark { ino: 1, ..gone }), "d\n");
    std::fs::remove_dir_all(&d).unwrap();
}

/// A timed clip holds its seconds within [`SLACK`] (S9's run: 0.868 s for 3, 8.976 s for 12, both short); a fresh
/// listing under the downloaded file is said, one over it fails ([`listed_vs`]); the seeks fit a clip however short
/// (two times within its last frame's, frames apart; S9's 1 s was past a 0.868 s clip's end); a trailer's length read
/// from a file's end, none without one.
fn length_check() {
    assert!(short(0.868, 3.0).is_some() && short(8.976, 12.0).is_some());
    assert!(short(2.4, 3.0).is_some());
    assert_eq!(
        (short(2.6, 3.0), short(3.9, 3.0), short(12.0, 12.0)),
        (None, None, None)
    );
    // a fresh listing against the downloaded file: S9's VID_…_718 listed without its trailer is said, the same size
    // said, a file short of the listing fails
    let s = listed_vs(54_362_894, 65_982_815, Some(11_619_921));
    assert!(
        s.as_ref()
            .is_ok_and(|s| s.contains("11619921 B under the file")),
        "{s:?}"
    );
    let s = listed_vs(65_982_815, 65_982_815, None);
    assert!(
        s.as_ref().is_ok_and(|s| s.contains("the file's size")),
        "{s:?}"
    );
    let s = listed_vs(65_982_815, 54_362_894, None);
    assert!(
        s.as_ref().is_err_and(|e| e.contains("11619921 B smaller")),
        "{s:?}"
    );
    let (t1, t2) = seeks(26, 29.97);
    assert!(t2 <= 25.0 / 29.97 && t1 < t2 && t2 < 1.0, "{t1} {t2}");
    assert_eq!(seeks(300, 30.0), (0.5, 5.5));
    for n in 3..2000 {
        for fps in [24.0, 29.97, 50.0] {
            let ((t1, t2), last) = (seeks(n, fps), (n - 1) as f64 / fps);
            assert!(
                0.0 <= t1 && t2 <= last && t2 <= 5.5,
                "{n} at {fps}: {t1} {t2}"
            );
            assert!(
                (t2 - t1) * fps > 0.999,
                "{n} at {fps}: {t1} {t2} not frames apart"
            );
        }
    }
    let d = std::env::temp_dir().join(format!("x5win-trailer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let file = |len: u32, version: u32, magic: &[u8]| {
        let p = d.join(format!("{len}-{version}-{}", magic.len()));
        let mut b = vec![7u8; 200];
        b.extend(len.to_le_bytes());
        b.extend(version.to_le_bytes());
        b.extend(magic);
        std::fs::write(&p, b).unwrap();
        p
    };
    let m = b"8db42d694ccc418790edff439fe026bf";
    assert_eq!(trailer_len(&file(120, 3, m)), Some(120));
    assert_eq!(trailer_len(&file(120, 2, m)), None, "another version");
    assert_eq!(
        trailer_len(&file(120, 3, b"8db42d694ccc418790edff439fe026bX")),
        None
    );
    assert_eq!(trailer_len(&file(999, 3, m)), None, "longer than the file");
    std::fs::write(d.join("small"), b"8db42d694ccc418790edff439fe026bf").unwrap();
    assert_eq!(trailer_len(&d.join("small")), None);
    std::fs::remove_dir_all(&d).unwrap();
}

//! The headless host: the camera worker of `cam` (USB followed, never connected on hotplug, never the camera clock)
//! and its capture worker on the same session, the download queue and the jobs, mounted cards watched, and the state
//! the tools read. A pump thread owns the camera worker and turns its reports into [`State`], waking whoever waits on
//! it; a capture thread does the same for the capture worker, which it keeps on the camera worker's session (`Tap`),
//! and records the outcome of every command a tool asked it for by number. Tools send the workers commands and wait
//! with timeouts; camera-writing tools take turns ([`Shared::act`]). The camera is released after [`IDLE`] without a
//! tool call (not while a call runs, a download runs or can start, or the camera captures), and on
//! [`Host::shutdown`] (stdin's end, a signal: the process side calls it), which first cancels this host's renders
//! (settled by identity within [`RENDERS`]; [`Host::closing`] cancels them earlier, at the hosting client's end) and
//! stops a recording this host started ([`Rec`], within [`STOPPING`]: on the session directly, not behind the capture
//! worker's queue). A poller follows the renders while any runs ([`poll`]).
//!
//! The queue and the jobs are kept in the config dir (`mcp-downloads`, cam's queue file, `mcp-jobs`, see [`job`], and
//! `mcp-renders`, see [`crate::renders`]), the app's own queue apart, under a lock (`mcp-downloads.lock`) a host holds
//! from its start until its worker is gone and they are saved the last time (a worker a camera call holds up past
//! [`ENDING`] is left behind); a host that starts while the one before it ends waits up to [`HANDOVER`] for it. What it
//! takes is checked: downloads into the agent folder, from a camera or a card; renders into it. So a later host goes
//! on with what an earlier one left: the downloads that waited or ran (`camera_release` and the shutdown leave them so)
//! run once the camera is connected (a card import at once), the jobs keep their handles, and a cancelled download, its
//! `.part` kept, resumes under its name when its item is downloaded again. Renders never carry over: one left
//! unfinished is settled by its `.part`'s identity. A host whose lock stays another's (another endpoint's host) keeps
//! its queue in memory, and says so in the log.
//!
//! The enabled tiers are re-read every 2 s; a change tells every client (`notifications/tools/list_changed`, on
//! 2026-07-28 to its `subscriptions/listen` streams). Each connection is one rmcp service over the shared host
//! ([`Host::serve`]), its output scrubbed ([`crate::scrub::Writer`]).
//!
//! x5desk's window runs a host of [`Kind::Window`] over its own camera and capture workers instead ([`Host::attach`]):
//! copies of their reports feed the pump and the capture thread, the capture worker follows the camera's session
//! without reloading it, and the agents' queue runs on the window's camera worker beside the window's own (cam's
//! `Cmd::Lane`), its finished files never in the window's reports. The camera stays the window's: never released
//! when idle, released by `camera_release` only while nothing of the window's uses it, and the host's end leaves the
//! window's session and workers alone: it lets go of the agents' queue (acked) before the kept files. Only the
//! agents' downloads and the outcomes of agents' commands reach the log, never the window's; asked commands are
//! numbered across the process's hosts ([`ASKS`]), so an earlier host's outcome the window's workers keep is never
//! taken for this one's. The window can pause agents, stop their jobs, list the recent calls, and has a connection of
//! its own whose job tools no tier turns off ([`Host::serve_window`]). Its renders go to the backend the window hands
//! it (`Opts::backend`: `remote::Remote`, a helper child of the window's, never its GPU), which the host's end ends
//! ([`Render::end`], within [`WORKER`], 2 s more when a killed child is not reaped). While the window encodes (a live
//! output, the user's export: [`Attach::encoding`]) an export waits before its lane ([`LiveSt::Waiting`]:
//! `window_encoding`, never stuck), stills don't. The player tools drive the window's Viewer through the player it
//! hands in ([`Attach::player`], `server::player`); a headless host lists them and refuses them.
//!
//! A headless host yields the endpoint to x5desk's window when the window asks (`x5desk/yield`, the server's
//! `takeover`): at once when idle or asked with `force` ([`Shared::yielding`]: every call refused, then its serving
//! ends and its front shuts it down), else once its jobs end, the window's wait ([`Lease`]) keeping new renders and
//! recordings off and the camera perhaps lent meanwhile; the timer ends a wait no ask renews.

use crate::{
    config::{self, Source, Tiers},
    job::{self, Jobs},
    log::Log,
    paths,
    render::{
        Backend, CONCEALED, GpuSt, Kind as RKind, Lane, Phase, Plan, Render, Req, Run, RunSt,
    },
    renders::{ENDED, End, Renders, Snap, frames, render_secs, searched},
    scrub::{self, Secrets},
    server::{
        Conn,
        render::{blocking, caught, gpu_st, keep_preview, preview, sink},
    },
    sim::{self, Sim},
};
use cam::{
    album::{self, Cache, Item},
    camera::{Acted, Cmd, Conn as Link, Info, Taps, Up, Worker},
    capture::{self, Out},
    conf::{self, Shot},
    disk, dl,
};
use link::{Plug, pb};
use rmcp::ServiceExt;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, TryLockError,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::watch,
};
use tokio_util::sync::CancellationToken;

/// How long the camera stays connected without a tool call.
pub const IDLE: Duration = Duration::from_secs(300);

/// How often the tiers file is looked at.
pub const RELOAD: Duration = Duration::from_secs(2);

/// How long a host waits for the one before it (ending: it stops its recording, then saves the queue and the jobs once
/// its worker is gone) to let go of them: more than [`STOPPING`] and [`ENDING`] together.
pub const HANDOVER: Duration = Duration::from_secs(15);

/// How long a host's end waits for its worker (a camera call can hold it up for 30 s) before it saves the queue and
/// the jobs and lets go of them without it: well within [`HANDOVER`].
pub const ENDING: Duration = Duration::from_secs(5);

/// How long a host's end tries to stop a recording it started (its start's outcome first) before the session closes.
pub const STOPPING: Duration = Duration::from_secs(5);

/// How long a host's end waits for its renders, from its sweep, before it settles what is left by identity (a writer
/// still in the driver then writes into an orphan inode and publishes nothing): the whole end stays within
/// [`HANDOVER`].
#[cfg(not(test))]
pub const RENDERS: Duration = Duration::from_secs(8);
#[cfg(test)]
pub const RENDERS: Duration = Duration::from_secs(1);

/// How often the poller reads the runs.
const POLL: Duration = Duration::from_millis(200);

/// A run that does not move this long is stuck (making frames; in its blur pass, setting up or compiling the first
/// RAFT flow; never while it finishes its file): cancelled whatever the GPU's state. One not ended [`GRACE`] after a
/// cancel of the watchdog's (or of a lost device's) is settled failed, its lane wedged when it was stuck.
const QUIET: [Duration; 2] = [Duration::from_secs(120), Duration::from_secs(180)];
/// In this crate's tests, for the jobs a test watches ([`Shared::quick`]): any other render may go a second without a
/// step its host sees under load (its worker, the pipe, the reader each held up), which made a healthy one stuck.
#[cfg(test)]
const QUICK: Duration = Duration::from_secs(1);
#[cfg(not(test))]
const GRACE: Duration = Duration::from_secs(15);
#[cfg(test)]
const GRACE: Duration = Duration::from_secs(1);

/// With no unfinished render this long, the GPU's idle memory is freed (once per idle spell); a render worker with no
/// run and no request this long ends (`worker`).
#[cfg(not(test))]
pub(crate) const TRIM: Duration = Duration::from_secs(300);
#[cfg(test)]
pub(crate) const TRIM: Duration = Duration::from_secs(1);

/// A suspect GPU (an uncaptured error, cubecl's loss line) is probed at most this often.
const PROBE: Duration = Duration::from_secs(30);

/// What an export failed at a picture that could not be decoded ([`CONCEALED`]) adds: the way out.
#[cfg(target_os = "macos")]
pub(crate) const FROZEN: &str = "; pass allow_frozen: true to export it with repeated frames";
#[cfg(not(target_os = "macos"))]
pub(crate) const FROZEN: &str = "; pass allow_frozen: true to export it with the damaged frames";

/// How long an attached host's end waits for the window's camera worker to let go of the agents' queue (its running
/// download's end, up to 2 s there) before it hands the queue on without it.
pub const LANE: Duration = Duration::from_secs(3);

/// How long an attached host's end tries to stop a recording it started, the stop's answer included ([`STOPPING`]
/// and [`STOP_ANSWER`] for a host of its own; a window's stop under way waited for within it, [`stop_own`]). Its whole
/// end: this, the capture thread's (100 ms) and [`LANE`] in turn (about 6.1 s at most), while the renders wind down
/// from its start: in the window's render worker, ended within [`WORKER`] beside these (2 s more when a killed one is
/// not reaped: about 3 s; an in-process backend's: [`RENDERS`], [`wind`]); then the saves.
pub const WINDOW_STOPPING: Duration = Duration::from_secs(3);

/// How long the end's stop waits for the camera's answer to a stop past its bound.
const STOP_ANSWER: Duration = Duration::from_millis(500);

/// How long a host's end gives a backend with a process of its own (the window's render worker, `remote::Remote`) to
/// end once its stdin is closed, before it is killed ([`Render::end`]; 2 s more for a killed one to be reaped): from
/// the sweep on, beside the end's other waits, so a render running there adds nothing past them. A retired worker
/// (its device lost, a lane wedged) is killed this long after its stdin closed too.
pub const WORKER: Duration = Duration::from_secs(1);

/// Why an attached host's renders end with it.
pub const CLOSED: &str = "x5desk's window closed";

/// What an attached host's end says of the window's camera worker gone before it let go of the agents' queue.
const GONE: &str =
    "x5desk's window's camera worker is gone: its end stopped and saved the agents' queue";

/// A camera write refused once the host's end began ([`Shared::ending`]).
pub(crate) const SHUTTING: &str = "the host is shutting down: nothing sent to the camera";

/// How long x5desk's window's wait to take over a busy host lasts without another ask of its ([`Lease`]). The test
/// build's leaves its window's asks ([`RETRY`]) 3 s for a delay, as a stall of the whole test process under load took
/// 2 s (the app's leaves 10 s).
#[cfg(not(test))]
pub const LEASE: Duration = Duration::from_secs(15);
#[cfg(test)]
pub const LEASE: Duration = Duration::from_secs(4);

/// How often a waiting window asks a busy host again (its answer says so): well within [`LEASE`].
#[cfg(not(test))]
pub const RETRY: Duration = Duration::from_secs(5);
#[cfg(test)]
pub const RETRY: Duration = Duration::from_secs(1);

/// How long a host that yields, or lends the camera, waits for a camera write in flight ([`Shared::act`]) before it
/// goes on, so none is cut in half.
#[cfg(not(test))]
pub const ACT: Duration = Duration::from_secs(10);
#[cfg(test)]
pub const ACT: Duration = Duration::from_millis(1800);

/// Why a host's renders end when x5desk's window took over with `force` ("Take over now").
pub const TOOK: &str = "x5desk's window took over";

/// What a host that yields to x5desk's window answers every call ([`Shared::yielding`]).
pub const YIELDING: &str = "x5desk moves into its window; call again in a few seconds";

/// What the window's host answers every call once its end began (the window closes).
pub const CLOSING: &str =
    "x5desk's window is closing; call again in a few seconds (an agent's x5desk mcp takes over)";

/// What a host waiting for x5desk's window refuses new renders and recordings with ([`Lease`]).
pub const LEASED: &str =
    "x5desk's window is taking over once the running jobs end; try again shortly";

/// What a host that lent x5desk's window the camera refuses camera calls with ([`Lease::lent`]).
pub const LENT: &str = "x5desk's window is taking the camera over";

/// x5desk's window waiting to take over this host, which finishes its jobs first: whose wait it is (the first asker's
/// token), until when (renewed by each of its asks, [`LEASE`]), whether the camera was lent it, and whether this host
/// had a session then (it connects again, without the clock, when the wait lapses). New renders and recordings are
/// refused meanwhile ([`LEASED`]); with the camera lent, camera calls too ([`LENT`]). Kept while the host yields.
#[derive(Clone, Debug)]
pub struct Lease {
    pub token: String,
    pub until: Instant,
    pub lent: bool,
    pub had: bool,
}

/// Outcomes of asked capture commands kept.
const OUTS: usize = 32;

/// Outcomes of asked camera commands (deletes, favourite flags) kept.
const ACTED: usize = 16;

/// The numbers of commands the hosts of this process asked the workers for, capture and camera ones alike: one
/// counter for all of them, so a host attached to the window's workers never takes an earlier host's outcome (the
/// workers keep theirs across hosts) for one of its own.
static ASKS: AtomicU64 = AtomicU64::new(0);

/// A camera command asked ([`Shared::ask_cam`]): a delete of so many files, or so many favourite flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Delete(usize),
    Fav(usize),
}

/// The outcome `r` of camera command `a` in the words of the worker's note for that command unasked (deleted, failed:
/// a request, the listing after a round; stopped; refused; flags set or refused), and whether an error: what
/// `camera_status`'s notes, the log and the tool's answer say.
pub(crate) fn said(a: Asked, r: &Result<Acted, String>) -> (String, bool) {
    // cam's words for the answered files of a delete's round whose listing failed (`Acted::failed`)
    const UNREAD: &str = "its delete was answered; the listing after it failed: ";
    let x = match r {
        Ok(x) => x,
        Err(w) => return (w.clone(), true),
    };
    let done = x.done.len();
    match (a, &x.stopped, x.failed.first()) {
        (Asked::Fav(k), None, _) => (format!("favorite flag set on {k} files"), false),
        (Asked::Fav(_), Some(w), _) => (w.clone(), true),
        // a request failed: the file it failed on, the rest not tried
        (Asked::Delete(_), Some(w), Some(_)) => (w.clone(), true),
        (Asked::Delete(all), Some(w), None) => (
            format!("delete: stopped after {done} of {all} files: {w}"),
            true,
        ),
        (Asked::Delete(_), None, Some((_, w))) if w.starts_with(UNREAD) => {
            (format!("delete: {}", &w[UNREAD.len()..]), true)
        }
        (Asked::Delete(all), None, _) => (format!("deleted {done} of {all} files"), false),
    }
}

/// Thumbnails kept for `album_thumbnail` (320 × 160 RGBA, 200 kB each).
const THUMBS: usize = 32;

/// Worker notes kept for `camera_status` and the connect's outcome.
const NOTES: usize = 64;

/// How a host is made.
#[derive(Clone, Debug)]
pub struct Opts {
    /// `--sim`: the simulated camera and temp dirs instead of USB and the user's folders
    pub sim: Option<sim::Opts>,
    /// narrows the enabled set for every connection (`x5desk mcp` leaves it unset: its `--tiers` narrow only its own
    /// client, through [`Host::serve`])
    pub narrow: Option<Tiers>,
    /// `--allow-dir`s: more read roots; each must exist
    pub allow: Vec<PathBuf>,
    /// where the tiers come from; none: `<config>/x5desk/mcp`, under `--sim` or `dir` `X5DESK_MCP_TIERS` (a comma
    /// list), else `read,local,camera` ([`Tiers::SIM`]); a `dir`'s at most `read,local` ([`Tiers::FILES`])
    pub tiers: Option<Source>,
    /// [`IDLE`]
    pub idle: Duration,
    /// a real camera, but the agent folder (`agent`) and the log under this dir instead of the user's, no thumbnail
    /// cache, nothing of the user's config read, a Wi-Fi client id of its own, the tiers as under `--sim` (tests on
    /// a camera, `X5DESK_TEST`)
    pub dir: Option<PathBuf>,
    /// with `dir`: no real camera either: the bus not followed, no mount table, a connect fails
    /// ([`cam::camera::NOREAL`]: `X5DESK_TEST` without `realcam`)
    pub nocam: bool,
    /// the GPU tools' backend; none: catalog, render_still and export are not listed
    pub backend: Backend,
    /// the executable the backend's GPU self-test runs as `<exe> mcp gpu-check`; none: in process
    pub gpu_child: Option<PathBuf>,
}

impl Default for Opts {
    fn default() -> Opts {
        Opts {
            sim: None,
            narrow: None,
            allow: vec![],
            tiers: None,
            idle: IDLE,
            dir: None,
            nocam: false,
            backend: Backend::default(),
            gpu_child: None,
        }
    }
}

/// Who a host runs for: an `x5desk mcp` process, with workers of its own ([`Host::new`]), or x5desk's window, over
/// the window's workers ([`Host::attach`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Headless,
    Window,
}

/// What x5desk's window gives the host it runs ([`Host::attach`]); cloned for each attach of a hosting window.
#[derive(Clone)]
pub struct Attach {
    /// its camera worker's commands (the host sends its tee and the agents' queue there itself, after the kept files)
    pub cam: Sender<Cmd>,
    /// its capture worker's commands (the host's tee, its asks, its following the camera's session)
    pub cap: Sender<capture::Cmd>,
    /// the camera worker's session, which the capture worker is on
    pub tap: Taps,
    /// its own download queue, read only: an agent's delete keeps off what it downloads, and counts what it finished
    pub queue: dl::Ro,
    /// its auto-connect: while on it also reconnects an agent's session after a lost link (off: a lost link ends it)
    pub auto: Arc<AtomicBool>,
    /// its camera is the simulated one: the simulated camera's secrets are added (as `--sim` does)
    pub sim: bool,
    /// whether the window itself uses the camera's session now: its preview on, a live output on the Preview, its
    /// Capture screen shown (`camera_release` leaves the session then, as while its queue downloads from the camera,
    /// and while its camera worker says something of the window's own runs there: a connect, its clock sync, a delete,
    /// cam's `Info::acting`); called on the host's threads, so it reads flags and never waits for the window's frame
    pub uses: Arc<dyn Fn() -> bool + Send + Sync>,
    /// what the window encodes now (a live output, the user's export; none: nothing): agents' exports wait before
    /// their lanes meanwhile ([`LiveSt::Waiting`]), stills don't; read on the host's threads like `uses`
    pub encoding: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    /// whether the window is shown (not minimised, hidden, covered or on another Space, as its passes know it), set
    /// at each of its passes: `status`, and `play` refused while it is not (the player would only play sound)
    pub shown: Arc<AtomicBool>,
    /// its Viewer's player, which the player tools drive ([`crate::player`]); none: they are refused here too
    pub player: Option<Arc<dyn crate::player::Player>>,
}

/// The window's side of an attached host ([`Attach`]).
pub(crate) struct Win {
    pub queue: dl::Ro,
    pub auto: Arc<AtomicBool>,
    pub uses: Arc<dyn Fn() -> bool + Send + Sync>,
    pub encoding: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    pub shown: Arc<AtomicBool>,
    pub player: Option<crate::server::player::Seat>,
}

/// The camera session an agent's `camera_connect` opened, by the camera's serial: its reconnects after a lost link
/// (the same camera, no Disconnect or shutdown between) are its lineage whatever their session numbers; `sid` is the
/// newest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lineage {
    pub serial: String,
    pub sid: u32,
}

/// What a quit would end of an agent's: this host's unfinished render jobs (handle, `still` or `export`, the share of
/// its frames made, 0 to 1, the name of the file it makes), those of them held back while x5desk's window encodes, and
/// a recording it started; and how many agents' downloads are unfinished, which a quit does not end (the next host
/// resumes them).
#[derive(Clone, Debug, Default)]
pub struct Unfinished {
    pub renders: Vec<(String, &'static str, f64, String)>,
    /// the handles of `renders` held back before their lanes while the window encodes ([`LiveSt::Waiting`])
    pub held: Vec<String>,
    pub recording: Option<Recording>,
    pub downloads: usize,
}

impl Unfinished {
    /// Nothing a quit would end (downloads go on later).
    pub fn is_empty(&self) -> bool {
        self.renders.is_empty() && self.recording.is_none()
    }
}

/// A recording this host started ([`Rec`]): how long since its start was asked, and how long until its timed stop
/// ([`Rec::ends_in`]: one the camera has not begun yet, all its seconds, at most until `LATE` and its seconds after
/// the start's answer).
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub since: Duration,
    pub until: Option<Duration>,
}

/// A thumbnail's width, height and RGBA; `None`: the item has none.
pub type Thumb = Option<(u32, u32, Arc<Vec<u8>>)>;

/// What the worker reported, for the tools.
#[derive(Default)]
pub struct State {
    /// the camera worker's newest `Info`
    pub info: Info,
    /// the album of `info.src` (a card) or of the camera; none until listed
    pub album: Option<Vec<Item>>,
    /// the newest thumbnails by item key
    pub thumbs: VecDeque<(String, Thumb)>,
    /// the worker's notes: number, text, whether an error
    pub notes: VecDeque<(u64, String, bool)>,
    /// the newest note's number
    pub seq: u64,
    /// the idle release was sent for this connection
    released: bool,
    /// the capture worker's newest report and its session: the camera's now when `csid == tsid`
    pub cap: capture::St,
    pub csid: u32,
    /// the camera worker's session now (`Tap::sid`: it changes with each connect and each end of one), taken by the
    /// capture thread and by a report of the connection
    pub tsid: u32,
    /// asked capture commands' outcomes by number, the newest [`OUTS`]
    pub outs: VecDeque<(u64, Out)>,
    /// the newest asked capture command: its number and tool
    pub asked: (u64, &'static str),
    /// an agent's `capture_photo` is past its checks, in its self-timer or waiting for its shutter's outcome
    /// ([`Host::shooting`])
    pub photo: bool,
    /// the card this host's `card_open` showed in the album (x5desk's window's Library says so, [`Host::opened`]), and
    /// whether the camera worker reported it shown since; once it reports another source after that, none
    pub opened: Option<(PathBuf, bool)>,
    /// the note number the newest listing came after, whether it listed the camera (not a card), when it began
    pub album_seq: u64,
    pub album_cam: bool,
    pub album_at: Option<Instant>,
    /// a delete of this host's runs: its number as asked (its outcome ends it, [`State::acted`]); how many files it
    /// deletes ([`Host::deleting`])
    pub deleting: Option<u64>,
    pub dels: usize,
    /// asked camera commands' outcomes by number, the newest [`ACTED`], each with the count of albums before it
    pub acted: VecDeque<(u64, Result<Acted, String>, u64)>,
    /// camera commands this host asked whose outcome has not come, by number
    pub asking: VecDeque<(u64, Asked)>,
    /// albums reported so far
    pub albums: u64,
    /// the session an agent's `camera_connect` opened, while it or its reconnects last
    pub agent: Option<Lineage>,
    /// item keys this host deleted
    pub deleted: HashSet<String>,
    /// a recording or timelapse this host started
    pub rec: Option<Rec>,
    /// how the newest one this host started ended: its start's number, the clip a stop of this host's named (none:
    /// it named none), or why it ended without one
    pub ended: Option<(u64, Result<Option<String>, String>)>,
    /// the session whose capture state was read whole once (a report of a load that did not fail)
    judged: u32,
}

/// A recording or timelapse this host started: kept across the sessions of that camera (a link lost while it records
/// leaves it recording), until a stop of this host's, a refused start, or the camera reporting it ended.
#[derive(Clone, Debug)]
pub struct Rec {
    /// the camera's serial
    pub serial: Option<String>,
    /// the start's number; its outcome came and was no refusal; the camera reported capturing since
    pub n: u64,
    pub sent: bool,
    pub seen: bool,
    /// the mode it was started in (the stop's way)
    pub mode: String,
    pub at: Instant,
    /// `capture_record`'s `seconds`: how long the camera records it
    pub secs: Option<f64>,
    /// the host stops it then: `secs` after the camera's capture began as its capture state first shows it (the capture
    /// worker's `since`, never before the start's answer, `sent_at`, else `at`), or when a stop came before that
    /// ([`Rec::due`]); none before, so a camera slow to begin never cuts the clip short
    pub until: Option<Instant>,
    /// a stop came before the camera showed it capturing: the host stops it as soon as it does (as at `until`; no
    /// timed recording for that, so renders go on)
    pub due: bool,
    /// a stop of this host's asked for it: its number (its outcome ends it)
    pub stop: Option<u64>,
    /// when its start's outcome came (it went out, or may have)
    pub sent_at: Option<Instant>,
}

impl Rec {
    /// How long until the host stops it: a timed one the camera captures (or whose stop is due), until `until`; one it
    /// has not begun yet, all its `secs` (they count from then); untimed, none.
    pub fn left(&self) -> Option<Duration> {
        match (self.until, self.secs) {
            (Some(u), _) => Some(u.saturating_duration_since(Instant::now())),
            (None, x) => x.map(Duration::from_secs_f64),
        }
    }

    /// [`Rec::left`] for x5desk's window ([`Host::recording`]: Quit when done, its questions), bounded: a timed one the
    /// camera has not shown capturing counts its seconds from [`LATE`] after its start's answer (else its ask) at the
    /// latest, so it runs out also when the camera went meanwhile and no report says either way (agents' `stops_in_s`
    /// stays [`Rec::left`]).
    pub fn ends_in(&self) -> Option<Duration> {
        let left = self.left()?;
        Some(match (self.until, self.secs) {
            (None, Some(x)) => {
                let last = self.sent_at.unwrap_or(self.at) + LATE + Duration::from_secs_f64(x);
                left.min(last.saturating_duration_since(Instant::now()))
            }
            _ => left,
        })
    }
}

/// How long after its start went out a recording the camera has not shown capturing yet is still waited for (a stop
/// meanwhile is tried again once it shows; a capture state read later that shows none: not begun).
pub const LATE: Duration = Duration::from_secs(10);

impl State {
    /// The thumbnail of item `k` if it is among the newest.
    pub fn thumb(&self, k: &str) -> Option<&Thumb> {
        self.thumbs.iter().find(|t| t.0 == k).map(|t| &t.1)
    }

    /// Notes after number `n`.
    pub fn since(&self, n: u64) -> impl Iterator<Item = &(u64, String, bool)> {
        self.notes.iter().filter(move |x| x.0 > n)
    }
}

/// The part of the host its threads and tasks share.
pub(crate) struct Shared {
    pub id: String,
    pub tx: Mutex<Sender<Cmd>>,
    pub st: Mutex<State>,
    /// bumped after every batch of reports
    pub ver: watch::Sender<u64>,
    pub q: dl::Shared,
    /// locked before `q` where both are
    pub jobs: Mutex<Jobs>,
    /// the lock of the kept queue and jobs, let go once they are saved the last time
    held: Mutex<Option<File>>,
    pub secrets: Secrets,
    pub log: Log,
    pub agent: PathBuf,
    /// the `--allow-dir`s, canonical
    pub allow: Vec<PathBuf>,
    /// the app's download folders are read roots ([`paths::downloads`], looked up at each use); not under `--sim` or
    /// `dir`
    pub downloads: bool,
    pub tiers: watch::Sender<Tiers>,
    pub ct: CancellationToken,
    pub stop: AtomicBool,
    /// tool calls running, the end of the last one
    pub calls: AtomicUsize,
    pub last: Mutex<Instant>,
    pub idle: Duration,
    /// the Wi-Fi client id the camera authorizes, looked up at the first Wi-Fi connect
    wifi: OnceLock<String>,
    pub sim: bool,
    pub conns: AtomicUsize,
    /// the capture worker's commands
    ctx: Mutex<Sender<capture::Cmd>>,
    /// the asked commands' numbers ([`ASKS`]) of hosts before this one go up to this
    base: u64,
    /// camera-writing tools take turns, so each command's outcome is its own and a check holds until it is sent
    pub act: tokio::sync::Mutex<()>,
    /// the camera worker's session, which the capture worker follows
    pub tap: Taps,
    /// the capture thread ends
    cstop: AtomicBool,
    /// the GPU tools' backend ([`Opts::backend`])
    pub render: Option<Arc<dyn Render>>,
    /// the GPU self-test's executable ([`Opts::gpu_child`])
    pub gpu_child: Option<PathBuf>,
    /// this host's unfinished render jobs by handle ([`Live`]); locked after `jobs` and `q`, never across an await or
    /// a backend call
    pub runs: Mutex<HashMap<String, Live>>,
    /// a task starts the GPU and submits the parked jobs (one per host at a time), set and cleared under `runs`
    pub starting: AtomicBool,
    /// set by the host's end: a GPU start under way is halted
    pub halt: Arc<AtomicBool>,
    /// this host's unfinished render jobs, raised under `st`: a timed recording and renders exclude each other (a
    /// crash mid-render would lose the recording's stop, this host's timer)
    pub rendering: AtomicUsize,
    /// a timed `capture_record` start is under way, set under `st`
    pub timed: AtomicBool,
    /// a run its cancel did not end was settled (its thread may still be in a driver call, which may crash this
    /// host), set under `st` before `rendering` is lowered for it: timed recordings are refused until the host ends;
    /// never with a backend whose runs are in a process of its own ([`Render::isolated`]: the window's render worker,
    /// whose crash never ends this host)
    pub wedged: AtomicBool,
    /// the newest previews of done stills, by handle
    pub previews: Mutex<VecDeque<(String, Preview)>>,
    /// the poller runs ([`poll`]), from this host's first render job until it ends
    polling: AtomicBool,
    /// when the end's sweep ran first ([`Shared::sweep`]): the renders' deadline counts from it
    ending: OnceLock<Instant>,
    /// idle system sleep kept off while a render job of this host is unfinished (the poller takes and drops it)
    pub keep: Mutex<Option<cam::awake::Keep>>,
    /// when this host's start task found the GPU up
    pub gpu_at: OnceLock<SystemTime>,
    /// headless, or attached to x5desk's window
    pub kind: Kind,
    /// the window's side, attached
    pub win: Option<Win>,
    /// the window paused agents: new calls refused but status and the job tools ([`Host::pause`])
    pub paused: AtomicBool,
    /// the window quits once its running work ends: new calls refused likewise ([`Host::quitting`])
    pub quitting: AtomicBool,
    /// why the kept queue and jobs stay in memory (their lock another's, a file unreadable); none: kept
    pub memory: Option<String>,
    /// why this host's renders end with it, once its end set it ([`ENDED`] unless): [`CLOSED`], [`TOOK`]
    pub(crate) why: OnceLock<&'static str>,
    /// the capture thread, which an attached host's end waits for (its copy of the window's reports let go of)
    cap: Mutex<Option<JoinHandle<()>>>,
    /// x5desk's window takes over (or, attached, the window closes): every call refused ([`YIELDING`], [`CLOSING`])
    /// and the end follows; set under `jobs` and `st`, where renders, recordings and deletes begin
    pub yielding: AtomicBool,
    /// x5desk's window waits to take over ([`Lease`])
    pub lease: Mutex<Option<Lease>>,
    /// x5desk's window's own connections now ([`Host::serve_window`])
    wins: AtomicUsize,
    /// one [`stop_own`] at a time: another waits for its outcome within its own bound (then nothing more to stop
    /// unless it failed)
    stopping: Mutex<()>,
    /// the jobs a test watches at [`QUICK`] (each other render at the app's [`QUIET`])
    #[cfg(test)]
    pub(crate) quick: Mutex<std::collections::HashSet<String>>,
}

/// A render job of this host while it is unfinished ([`Shared::runs`]): where it publishes and the identity of its
/// reserved `.part` (every outcome is settled by it), its volume and estimate (the free-space check counts what it
/// still needs), whether a cancel came, and the watchdog's cancel or a lost device's.
pub(crate) struct Live {
    pub st: LiveSt,
    pub dst: PathBuf,
    pub id: media::part::Id,
    pub vol: u64,
    pub bytes: u64,
    pub cancel: bool,
    pub stuck: Option<Stuck>,
}

/// Why a run was cancelled for it (it made no frame, or the device was lost), and when: not ended [`GRACE`] later it
/// is settled failed, its lane wedged when `lane` (a decode stuck in a driver call keeps the lane's thread).
#[derive(Clone, Debug)]
pub(crate) struct Stuck {
    pub at: Instant,
    pub why: String,
    pub lane: bool,
}

/// Where a render job is: parked until the GPU is up, an export waiting while x5desk's window encodes
/// ([`Attach::encoding`]: the poller submits it once the window is done, [`crate::server::render::release`]), being
/// submitted, or on its lane.
pub(crate) enum LiveSt {
    Parked(Box<Parked>),
    Waiting(Box<Parked>),
    Submitting,
    Run(Arc<dyn Run>),
}

/// A job parked while the GPU starts: its reserved `.part` and what the backend checked.
pub(crate) struct Parked {
    pub part: media::part::Part,
    pub req: Req,
    pub plan: Plan,
}

/// A done still's preview: the JPEG, its size and quality, and the still's size.
#[derive(Clone, Debug)]
pub(crate) struct Preview {
    pub jpg: Arc<[u8]>,
    pub w: u32,
    pub h: u32,
    pub q: u8,
    pub src: [u32; 2],
}

/// A tool call in progress: the camera is not idle meanwhile, nor the process napping (macOS).
pub(crate) struct Call<'a> {
    sh: &'a Shared,
    _nap: cam::awake::Hold,
}

impl Drop for Call<'_> {
    fn drop(&mut self) {
        *self.sh.last.lock().unwrap() = Instant::now();
        self.sh.calls.fetch_sub(1, Relaxed);
    }
}

impl Shared {
    /// Sends the worker a command.
    pub fn cmd(&self, c: Cmd) {
        let _ = self.tx.lock().unwrap().send(c);
    }

    /// Whether the host's end began ([`Host::shutdown`], its drop, the window's camera worker gone, a yield to
    /// x5desk's window): camera writes are refused from then on ([`SHUTTING`]), also those of calls that were waiting
    /// for their turn (the window's workers outlive an attached host).
    pub fn ending(&self) -> bool {
        self.stop.load(Relaxed) || self.ct.is_cancelled() || self.yielding.load(Relaxed)
    }

    /// What x5desk's window encodes now ([`Attach::encoding`]); none headless.
    pub fn encoding(&self) -> Option<String> {
        self.win.as_ref().and_then(|w| (w.encoding)())
    }

    /// x5desk's window's player ([`Attach::player`]), its calls under way counted; none headless.
    pub(crate) fn player(&self) -> Option<crate::server::player::Seat> {
        self.win.as_ref().and_then(|w| w.player.clone())
    }

    /// What every call gets once the host yields ([`Shared::yielding`]): headless, it moves into the window; attached,
    /// the window closes.
    pub fn gone(&self) -> &'static str {
        match self.kind {
            Kind::Headless => YIELDING,
            Kind::Window => CLOSING,
        }
    }

    /// x5desk's window's wait, while it lasts ([`Lease`]).
    pub fn leased(&self) -> Option<Lease> {
        let l = self.lease.lock().unwrap();
        l.clone().filter(|l| l.until > Instant::now())
    }

    /// The window's wait lapsed (no ask for [`LEASE`]; not while the host yields): ended, and with the camera lent,
    /// the camera this host's again: connected again (without the clock) when it had a session then.
    pub(crate) fn lapse(&self) {
        if self.yielding.load(Relaxed) {
            return;
        }
        let gone = {
            let mut l = self.lease.lock().unwrap();
            match &*l {
                Some(x) if x.until <= Instant::now() => l.take(),
                _ => None,
            }
        };
        let Some(x) = gone else { return };
        self.log.line(match x.lent {
            true => "x5desk's window no longer waits to take over: the camera is this host's again",
            false => "x5desk's window no longer waits to take over",
        });
        if x.lent && x.had && self.st.lock().unwrap().info.conn == Link::Off {
            self.cmd(Cmd::Connect { clock: false })
        }
        self.bump()
    }

    /// Sends the capture worker command `c` as asked by `tool` (`seen`: the camera as it was checked against); its
    /// number, under which its outcome comes ([`State::outs`]). Refused once the host's end began.
    pub fn ask(
        &self,
        tool: &'static str,
        c: capture::Cmd,
        seen: Option<capture::Seen>,
    ) -> Result<u64, String> {
        self.ask_with(tool, c, seen, |_, _| Ok(()))
    }

    /// [`Shared::ask`], with `f` given the state and the number before the command goes (its outcome cannot come
    /// before what `f` sets); `f` may refuse it (nothing goes then). The end's check is made under the state's lock, as
    /// `f`'s are: the end's stop ([`stop_own`]) reads a recording `f` started, or this sees the end begun (and the
    /// window's Disconnect, which pauses agents before its stop, likewise).
    pub fn ask_with(
        &self,
        tool: &'static str,
        c: capture::Cmd,
        seen: Option<capture::Seen>,
        f: impl FnOnce(&mut State, u64) -> Result<(), String>,
    ) -> Result<u64, String> {
        let n = {
            let mut s = self.st.lock().unwrap();
            if self.ending() {
                return Err(SHUTTING.into());
            }
            let n = ASKS.fetch_add(1, Relaxed) + 1;
            f(&mut s, n)?;
            s.asked = (n, tool);
            n
        };
        let c = capture::Cmd::Ask {
            n,
            c: Box::new(c),
            seen,
        };
        let _ = self.ctx.lock().unwrap().send(c);
        Ok(n)
    }

    /// The Wi-Fi client id (a secret from then on).
    pub fn wifi(&self) -> String {
        let id = self
            .wifi
            .get_or_init(|| if self.sim { sim::ID.into() } else { wifi_id() });
        self.secrets.add(id);
        id.clone()
    }

    /// Marks a tool call running until the guard drops, App Nap off meanwhile (a hidden window's host too).
    pub fn call(&self) -> Call<'_> {
        self.calls.fetch_add(1, Relaxed);
        *self.last.lock().unwrap() = Instant::now();
        Call {
            sh: self,
            _nap: cam::awake::hold(),
        }
    }

    /// Sends the camera worker command `c` (a delete or favourite flags) as asked: its number, under which its
    /// outcome comes ([`State::acted`]; the pump notes and logs it in the worker's words, [`said`]); `f` sets the
    /// state first. Refused once the host's end began.
    pub fn ask_cam(&self, c: Cmd, f: impl FnOnce(&mut State, u64)) -> Result<u64, String> {
        let a = match &c {
            Cmd::Delete(u) => Asked::Delete(u.len()),
            Cmd::Fav(v) => Asked::Fav(v.len()),
            _ => unreachable!("only deletes and favourite flags are asked"),
        };
        let n = {
            let mut s = self.st.lock().unwrap();
            if self.ending() {
                return Err(SHUTTING.into());
            }
            let n = ASKS.fetch_add(1, Relaxed) + 1;
            if s.asking.len() >= ACTED {
                s.asking.pop_front();
            }
            s.asking.push_back((n, a));
            f(&mut s, n);
            n
        };
        self.cmd(Cmd::Ask { n, c: Box::new(c) });
        Ok(n)
    }

    /// Why this host's renders end with it: [`ENDED`], or what its end set ([`CLOSED`] for the window's).
    pub fn ended(&self) -> &'static str {
        self.why.get().copied().unwrap_or(ENDED)
    }

    /// Writes the queue and the jobs after a change: the queue first, so a kept job has its files in it.
    pub fn save(&self, jobs: &mut Jobs, q: &mut dl::Queue) {
        q.save();
        if let Err(e) = jobs.save() {
            self.log.line(&format!("the jobs file: {e}"))
        }
    }

    /// Ends render job `h` of this host: its [`Live`] taken out of `runs` (`rendering` lowered with it), its `.part`
    /// settled by identity ([`media::part::settle`]), and its record's end written, `end` as the file says it (a
    /// publish that landed after all is done, a done file gone failed; the time since it was made when `end` has
    /// none), the finished records pruned ([`Renders::end`]); saved. False when it had ended already.
    pub fn end_render(&self, h: &str, end: End) -> bool {
        let mut jobs = self.jobs.lock().unwrap();
        let Some(l) = self.runs.lock().unwrap().remove(h) else {
            return false;
        };
        self.settle_render(&mut jobs, h, l, end);
        true
    }

    /// [`Shared::end_render`] of `l`, job `h`'s, taken out of `runs` already; the caller holds `jobs`.
    pub(crate) fn settle_render(&self, jobs: &mut Jobs, h: &str, l: Live, end: End) {
        use media::part::Settled;
        self.rendering.fetch_sub(1, Relaxed);
        // a parked job's file closed before its name goes
        drop(l.st);
        let r = jobs.r.v.iter().find(|r| r.h == h);
        // a run settled before it ended (stuck, the host's end) made and searched the frames its last reading says
        let (had, sought) =
            (r.and_then(|r| r.live.as_ref())).map_or((0, 0), |s| (frames(&s.st), searched(&s.st)));
        let secs = match end.secs > 0.0 {
            true => end.secs,
            false => r.map_or(0.0, |r| {
                SystemTime::now()
                    .duration_since(r.at)
                    .map_or(0.0, |d| d.as_secs_f64())
            }),
        };
        let done = end.state == "done";
        let end = match media::part::settle(&media::part::of(&l.dst), &l.dst, &l.id) {
            Settled::Done(bytes) if done => End { bytes, secs, ..end },
            Settled::Done(b) => End::done(r.map_or(0, |r| r.frames), secs, b, 0),
            Settled::Gone if done => End::failed(&format!(
                "{}: removed before it was settled",
                paths::shown(&l.dst)
            )),
            Settled::Gone => End {
                secs,
                frames: end.frames.max(had),
                searched: end.searched.max(sought),
                ..end
            },
        };
        let kind = r.map_or("render", |r| r.kind.name());
        let name = l.dst.file_name().unwrap_or_default().to_string_lossy();
        // the GUI note's words
        let blur = end.found.map_or(String::new(), |f| {
            format!(
                "; blur: {} face and {} plate detections, {} and {} tracks, on {} of {} frames, pass {:.1} s",
                f.faces, f.plates, f.face_tracks, f.plate_tracks, f.blurred, f.frames, f.secs
            )
        });
        // the frames' rate without the blur pass
        let rate = render_secs(&end).map_or(String::new(), |s| {
            format!(" ({:.1} frames/s)", end.frames as f64 / s)
        });
        self.log.line(&match (end.state.as_str(), kind) {
            ("done", "still") => format!("still {h} done in {:.1} s → {name}{blur}", end.secs),
            ("done", _) => format!(
                "{kind} {h} done: {} frames in {:.1} s{rate} → {name}{blur}",
                end.frames, end.secs
            ),
            ("failed", _) => format!("{kind} {h} failed: {}", end.err),
            _ if end.err.is_empty() => format!("{kind} {h} cancelled"),
            _ => format!("{kind} {h} cancelled: {}", end.err),
        });
        jobs.r.end(h, end);
        if let Err(e) = jobs.r.save() {
            self.log.line(&format!("the renders file: {e}"))
        }
    }

    /// Job `j` (its handle as a tool says it) watched at the test period [`QUICK`], or (`on` false) no longer.
    #[cfg(test)]
    pub(crate) fn watch_quick(&self, j: &serde_json::Value, on: bool) {
        let (mut q, h) = (
            self.quick.lock().unwrap(),
            j.as_str().expect("a job's handle"),
        );
        match on {
            true => q.insert(h.into()),
            false => q.remove(h),
        };
    }

    /// The end's sweep (also [`Host::closing`] at the hosting client's end, before the front's drain): no render job
    /// is reserved any more (`closing`, set under `jobs`, which every reservation checks under it, `runs` filled under
    /// it too), every unfinished one of this host cancelled: a parked or waiting one settled at once, a run told to
    /// stop (no lock held), a GPU start under way halted. Never waits; a second sweep finds nothing more to do.
    pub(crate) fn sweep(&self) {
        let v: Vec<Arc<dyn Run>> = {
            let mut jobs = self.jobs.lock().unwrap();
            jobs.r.closing = true;
            let _ = self.ending.set(Instant::now());
            let mut runs = self.runs.lock().unwrap();
            let parked: Vec<String> = (runs.iter())
                .filter(|(_, l)| matches!(l.st, LiveSt::Parked(_) | LiveSt::Waiting(_)))
                .map(|(h, _)| h.clone())
                .collect();
            let v = (runs.values_mut())
                .filter_map(|l| {
                    l.cancel = true;
                    match &l.st {
                        LiveSt::Run(r) => Some(r.clone()),
                        _ => None,
                    }
                })
                .collect();
            let parked: Vec<(String, Live)> = (parked.into_iter())
                .filter_map(|h| runs.remove_entry(&h))
                .collect();
            drop(runs);
            for (h, l) in parked {
                self.settle_render(&mut jobs, &h, l, End::cancelled(self.ended()))
            }
            v
        };
        for r in v {
            let _ = caught(|| r.cancel());
        }
        self.halt.store(true, Relaxed)
    }

    /// One look at this host's runs (the poller's every [`POLL`], the end's every 50 ms): their states read with no
    /// lock held (the only caller of [`Run::state`]), each written into its record ([`Snap`]); those that ended
    /// returned with their end. With `watch` the watchdog too: a run that does not move for [`QUIET`] is cancelled
    /// whatever the GPU's state (a decode wedged on its own queue passes a probe), and one still not ended [`GRACE`]
    /// after such a cancel is returned to be settled failed.
    fn look(&self, watch: bool) -> Look {
        let runs: Vec<(String, Arc<dyn Run>)> = (self.runs.lock().unwrap().iter())
            .filter_map(|(h, l)| match &l.st {
                LiveSt::Run(r) => Some((h.clone(), r.clone())),
                _ => None,
            })
            .collect();
        let seen: Vec<(String, Arc<dyn Run>, RunSt)> = (runs.into_iter())
            .map(|(h, r)| {
                let st = caught(|| r.state()).unwrap_or_else(RunSt::Failed);
                (h, r, st)
            })
            .collect();
        let (now, mut k, mut stop) = (Instant::now(), Look::default(), vec![]);
        {
            let mut jobs = self.jobs.lock().unwrap();
            let closing = jobs.r.closing;
            let mut live = self.runs.lock().unwrap();
            for (h, run, st) in seen {
                // ended meanwhile
                let (Some(l), Some(r)) = (live.get_mut(&h), jobs.r.v.iter_mut().find(|r| r.h == h))
                else {
                    continue;
                };
                // the frames it made and searched, which a failed or cancelled reading does not say
                let (had, sought) =
                    (r.live.as_ref()).map_or((0, 0), |p| (frames(&p.st), searched(&p.st)));
                let s = Snap::after(r.live.as_ref(), st, now, r.at);
                let end = match &s.st {
                    RunSt::Done {
                        frames,
                        secs,
                        bytes,
                        concealed,
                        found,
                    } => Some(End {
                        found: *found,
                        ..End::done(*frames, *secs, *bytes, *concealed)
                    }),
                    RunSt::Failed(e) => {
                        // a device loss says so: the probe tells a lost GPU from a failed job
                        k.probe |= e.to_ascii_lowercase().contains("lost");
                        let e = match r.kind == RKind::Export && e.contains(CONCEALED) {
                            true => format!("{e}{FROZEN}"),
                            false => e.clone(),
                        };
                        Some(End::failed(&e))
                    }
                    RunSt::Cancelled => Some(match (&l.stuck, r.cancelled) {
                        (Some(x), false) => End::failed(&x.why),
                        (None, false) if closing => End::cancelled(self.ended()),
                        _ => End::cancelled(""),
                    }),
                    _ => None,
                }
                .map(|e| match e.state == "done" {
                    true => e,
                    false => End {
                        frames: had,
                        searched: sought,
                        ..e
                    },
                });
                // the faststart rewrite makes no frames, and reads its stop per chunk; a held-back export never ran
                let quiet = match &s.st {
                    RunSt::Running { phase, .. } => match phase {
                        Phase::Waiting => None,
                        // a searched frame counts as a move (`Snap::after`); the first loads the detectors
                        Phase::Detecting => Some(("detecting", QUIET[1])),
                        Phase::Frames => Some(("frames", QUIET[0])),
                        Phase::Setup => Some(("setup", QUIET[1])),
                        Phase::Compiling => Some(("compiling", QUIET[1])),
                        Phase::Finishing => None,
                    },
                    _ => None,
                };
                #[cfg(test)]
                let quiet = quiet.map(|(p, q)| match self.quick.lock().unwrap().contains(&h) {
                    true => (p, QUICK),
                    false => (p, q),
                });
                match (end, &l.stuck) {
                    (Some(end), _) => {
                        let still = r.kind == RKind::Still && end.state == "done";
                        k.ended.push(Ended {
                            h: h.clone(),
                            end,
                            preview: still.then(|| (l.dst.clone(), l.id)),
                        })
                    }
                    (None, Some(x)) if watch && now.duration_since(x.at) >= GRACE => {
                        k.stuck.push((h.clone(), r.lane, x.clone()))
                    }
                    (None, None)
                        if let Some((p, q)) = quiet
                            && watch
                            && now.duration_since(s.moved) >= q =>
                    {
                        let why = format!("stuck in {p}: nothing for {} s", q.as_secs());
                        self.log
                            .line(&format!("{} {h} {why}: cancelled", r.kind.name()));
                        l.stuck = Some(Stuck {
                            at: now,
                            why,
                            lane: true,
                        });
                        k.probe = true;
                        stop.push(run.clone())
                    }
                    _ => {}
                }
                r.live = Some(s)
            }
        }
        for r in stop {
            let _ = caught(|| r.cancel());
        }
        k
    }

    /// GPU device `dev` ([`Render::epoch`]) was lost (`why`): every run of this host on it ([`Run::epoch`]: the
    /// in-process engine's one device, all of them) cancelled, each settled failed once it ends, or [`GRACE`] after;
    /// headless, one being submitted is marked too (its submit cancels the run it gets back, settled likewise). A run
    /// on another device goes on (the window's render worker: a retired one finishing its renders beside its stuck
    /// lane). A parked or waiting job never touched it: it is submitted once the GPU reads up again (the window's
    /// render worker: a new one's device), else refused then. On a host of x5desk's window a submit under way is left
    /// too: its render worker, retired, fails what it takes itself, else the submit goes to the next worker.
    pub(crate) fn lost(&self, why: &str, dev: u64) {
        let win = self.win.is_some();
        self.log.line(&match win {
            false => format!("the GPU device was lost ({why}): this host's renders stop"),
            true => format!(
                "the GPU device was lost ({why}): the renders of x5desk's GPU worker for agents that had it stop"
            ),
        });
        let now = Instant::now();
        let mark = |l: &mut Live| {
            l.stuck.get_or_insert_with(|| Stuck {
                at: now,
                why: format!("the GPU device was lost ({why})"),
                lane: false,
            });
        };
        let runs: Vec<(String, Arc<dyn Run>)> = {
            let mut live = self.runs.lock().unwrap();
            if !win {
                (live.values_mut())
                    .filter(|l| matches!(l.st, LiveSt::Submitting))
                    .for_each(mark)
            }
            (live.iter())
                .filter_map(|(h, l)| match &l.st {
                    LiveSt::Run(r) => Some((h.clone(), r.clone())),
                    _ => None,
                })
                .collect()
        };
        // each run's device asked with no lock held
        let v: Vec<(String, Arc<dyn Run>)> = (runs.into_iter())
            .filter(|(_, r)| caught(|| r.epoch()).unwrap_or(dev) == dev)
            .collect();
        {
            // one that ended meanwhile is gone; a run stays the job's until it ends
            let mut live = self.runs.lock().unwrap();
            for (h, _) in &v {
                if let Some(l) = live.get_mut(h) {
                    mark(l)
                }
            }
        }
        for (_, r) in v {
            let _ = caught(|| r.cancel());
        }
    }

    /// Whether a download runs or can start ([`busy`]).
    pub fn busy(&self) -> bool {
        busy(&self.q.lock().unwrap())
    }

    /// Waits up to `secs` for `f` to find what it wants in the state, looking again after every report. None on
    /// timeout or shutdown (`f`'s last answer).
    pub async fn until<T>(&self, secs: f64, mut f: impl FnMut(&State) -> Option<T>) -> Option<T> {
        let mut rx = self.ver.subscribe();
        let end = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        loop {
            if let Some(t) = f(&self.st.lock().unwrap()) {
                return Some(t);
            }
            if self.ct.is_cancelled() {
                return None;
            }
            tokio::select! {
                r = tokio::time::timeout_at(end, rx.changed()) => {
                    if !matches!(r, Ok(Ok(()))) {
                        return f(&self.st.lock().unwrap());
                    }
                }
                _ = self.ct.cancelled() => return None,
            }
        }
    }

    /// All read roots now, canonicalised: the agent folder, the `--allow-dir`s, the app's download folders (where it
    /// downloads now), the mounted cards.
    pub fn read_roots(&self) -> Vec<PathBuf> {
        let cards: Vec<PathBuf> = (self.st.lock().unwrap().info.disk.iter())
            .map(|v| v.root.clone())
            .collect();
        let dl = match self.downloads {
            true => paths::downloads(),
            false => vec![],
        };
        paths::canon(
            [self.agent.clone()]
                .into_iter()
                .chain(self.allow.iter().cloned())
                .chain(dl)
                .chain(cards),
        )
    }

    fn apply(&self, u: Up) {
        if let Up::Done(p) = &u {
            return self.fetched(p);
        }
        // the camera worker's session, which it moves on before reporting a connection gone (the tap is never locked
        // under the state)
        let tsid = matches!(u, Up::Info(_)).then(|| self.tap.lock().unwrap().sid);
        let mut s = self.st.lock().unwrap();
        match u {
            Up::Info(i) => {
                if let Some((_, pw)) = &i.wifi {
                    self.secrets.add(pw)
                }
                // another camera: a recording this host started is that one's
                if let (Some(r), Some(id)) = (&s.rec, &i.id)
                    && r.serial.as_ref().is_some_and(|x| *x != id.serial)
                {
                    s.rec = None
                }
                // the card this host's card_open showed: until the album shows another source (the window's pick, its
                // card_close, the card gone)
                let gone = match &mut s.opened {
                    Some((c, seen)) if i.src.as_ref() == Some(c) => {
                        *seen = true;
                        false
                    }
                    Some((_, seen)) => *seen,
                    None => false,
                };
                if gone {
                    s.opened = None
                }
                // a new source, or the camera's session come or gone: the album is listed again
                if i.src != s.info.src || (i.src.is_none() && i.conn != s.info.conn) {
                    s.album = None;
                    s.thumbs.clear();
                }
                if i.conn != s.info.conn {
                    s.released = false;
                    // the capture state of the session before is not the camera's now, also before the capture
                    // thread looks (every 100 ms) and sends the new one
                    if let Some(n) = tsid {
                        s.tsid = s.tsid.max(n)
                    }
                }
                // an agent's session reconnected (the same camera after a lost link) goes on as that one; another
                // camera's is not
                if let (Link::On, Some(id)) = (i.conn, &i.id) {
                    let sid = s.tsid;
                    match &mut s.agent {
                        Some(l) if l.serial == id.serial => l.sid = sid,
                        Some(_) => s.agent = None,
                        None => {}
                    }
                }
                s.info = i
            }
            Up::Album(v, t) => {
                (s.album_seq, s.album_cam) = (s.seq, s.info.src.is_none());
                (s.album, s.album_at) = (Some(v), Some(t));
                s.albums += 1
            }
            Up::Thumb(k, t) => {
                s.thumbs.retain(|x| x.0 != k);
                if s.thumbs.len() >= THUMBS {
                    s.thumbs.pop_front();
                }
                s.thumbs.push_back((k, t))
            }
            Up::Note(n, e) => {
                // the window's notes are its own (its deletes, favourites, format, time sync): an attached host's
                // tools log the outcomes of agents' commands themselves
                if self.kind == Kind::Headless {
                    self.log.line(&format!("camera: {n}"))
                }
                // a session closed on purpose, or the camera gone: an agent's session ends with it (a lost link's
                // reconnect goes on as it)
                if [
                    "disconnected",
                    "connection canceled",
                    "the camera shut down",
                ]
                .contains(&n.as_str())
                {
                    s.agent = None
                }
                // x5desk's window's own connect sets the camera's clock (an agent's and its reconnects never do): the
                // session is the window's from then on
                if n.starts_with("connected") && n.contains("camera clock set to") {
                    s.agent = None
                }
                // a camera that shut down records nothing: a recording this host started ended with it
                if n == "the camera shut down"
                    && let Some(r) = s.rec.take()
                    && s.ended.as_ref().is_none_or(|e| e.0 != r.n)
                {
                    s.ended = Some((r.n, Err(n.clone())))
                }
                s.note(n, e)
            }
            Up::Acted(n, r) => {
                // only this host's (an earlier host's on the window's worker comes through the copy too)
                let Some(i) = s.asking.iter().position(|x| x.0 == n) else {
                    return;
                };
                let a = s.asking.remove(i).unwrap().1;
                // a delete of this host's ended (this host sends no other camera write while `deleting` is set:
                // `free`, `act`)
                if s.deleting == Some(n) {
                    s.deleting = None
                }
                // noted and logged in the words of the worker's note for it unasked, also when no call waits for it
                let (t, e) = said(a, &r);
                self.log.line(&format!("camera: {t}"));
                s.note(t, e);
                if s.acted.len() >= ACTED {
                    s.acted.pop_front();
                }
                let k = s.albums;
                s.acted.push_back((n, r, k))
            }
            Up::Done(_) => {}
            Up::Stats(_) => {}
        }
    }

    pub(crate) fn bump(&self) {
        self.ver.send_modify(|v| *v += 1)
    }

    /// A download into `p` finished: logged, and the bytes the camera sent kept with the jobs' files (what
    /// `camera_delete` checks a local copy against, in later hosts too). Not one of this host's queue: the window's
    /// own (an attached host gets those reports too), left alone.
    fn fetched(&self, p: &Path) {
        let (mut jobs, mut q) = (self.jobs.lock().unwrap(), self.q.lock().unwrap());
        let Some((u, n)) = (q.v.iter())
            .find(|d| d.dst == p && d.st == dl::St::Done)
            .map(|d| (d.uri.clone(), d.prog.total.load(Relaxed)))
        else {
            return;
        };
        self.log.line(&format!("downloaded {}", p.display()));
        if n == 0 {
            return;
        }
        let mut hit = false;
        for f in jobs.v.iter_mut().flat_map(|j| j.files.iter_mut()) {
            if f.dst == p && f.uri == u {
                (f.size, hit) = (Some(n), true)
            }
        }
        if hit {
            self.save(&mut jobs, &mut q)
        }
    }

    /// A capture worker's report (`sid`: its session): every asked command's outcome taken, the rest only of the
    /// camera's session now. A recording this host started: its start's outcome, the camera capturing, and its end:
    /// its stop's outcome when this host asked for one, else the camera saying it stopped, the capture state back to
    /// idle in a session that showed it capturing, or a new session (the link was lost meanwhile) that shows it idle
    /// from its start. A report without a camera (the link gone) says nothing of it.
    fn apply_cap(&self, sid: u32, st: capture::St) {
        let mut s = self.st.lock().unwrap();
        // an outcome of this host's (the window's worker keeps an earlier host's: its number is below this one's): the
        // note beside it is its command's
        let mut ours = false;
        if let Some((k, o)) = st.out.clone()
            && k > self.base
            && !s.outs.iter().any(|x| x.0 == k)
        {
            ours = true;
            if let Some(r) = s.rec.clone() {
                if r.n == k {
                    match &o {
                        Out::No(why) => {
                            s.ended = Some((k, Err(why.clone())));
                            s.rec = None
                        }
                        // a failure after the start went out (a timeout): it may have begun
                        Out::Sent(_) | Out::Failed(_) => {
                            let r = s.rec.as_mut().unwrap();
                            (r.sent, r.sent_at) = (true, Some(Instant::now()))
                        }
                    }
                } else if r.stop == Some(k) {
                    match &o {
                        Out::Sent(u) => {
                            s.ended = Some((r.n, Ok(u.clone())));
                            s.rec = None
                        }
                        // a start the camera has not shown capturing yet: stopped once it does (its stop due now; one
                        // with seconds is timed until then)
                        Out::No(t)
                            if t.contains("nothing to stop")
                                && !r.seen
                                && r.sent_at.is_none_or(|t| t.elapsed() < LATE) =>
                        {
                            let r = s.rec.as_mut().unwrap();
                            (r.stop, r.due) = (None, true);
                            // a timed one's stop due now, begun or not
                            let now = Instant::now();
                            r.until = r.secs.map(|_| r.until.map_or(now, |u| u.min(now)))
                        }
                        Out::No(t) if t.contains("nothing to stop") => {
                            s.ended = Some((r.n, Err("it had ended".into())));
                            s.rec = None
                        }
                        _ => s.rec.as_mut().unwrap().stop = None,
                    }
                }
            }
            if s.outs.len() >= OUTS {
                s.outs.pop_front();
            }
            s.outs.push_back((k, o))
        }
        // a report of the newest one's session also once a connection's report moved on (one on its way then): its
        // stop notes still end this host's recording, and the readers take it as the camera's only while csid == tsid
        if sid != s.tsid && sid != s.csid {
            return;
        }
        // its notes with the camera worker's
        if let Some((t, e)) = &st.note
            && (sid != s.csid || s.cap.note != st.note)
        {
            // the window's own capture notes stay out of the log
            if self.kind == Kind::Headless || ours {
                self.log.line(&format!("capture: {t}"))
            }
            s.note(format!("capture: {t}"), *e);
        }
        let run = capture::running(st.cap);
        // a session's capture state read whole (its load did not fail: no default state taken for the camera's), the
        // first time
        let read = st.on && st.mode.is_some() && st.vals == st.mode;
        let (first, was) = (
            read && s.judged != sid,
            sid == s.csid && s.cap.on && capture::running(s.cap.cap),
        );
        if read {
            s.judged = sid
        }
        let stopped = (st.note.as_ref())
            .filter(|n| s.cap.note.as_ref() != Some(n) || sid != s.csid)
            .map(|n| n.0.clone())
            .filter(|n| {
                [
                    "capture stopped",
                    "the SD card is full",
                    "the camera shuts down",
                ]
                .iter()
                .any(|w| n.starts_with(w))
            });
        if let Some(r) = s.rec.as_mut().filter(|_| st.on && st.mode.is_some()) {
            if run {
                r.seen = true;
                // a timed one's `seconds` of the camera's capture, from its start as the camera's capture state first
                // shows it (when the report came less the camera's capture time), never from before the camera
                // answered the start (one not answered yet: asked)
                if let (None, Some(x)) = (r.until, r.secs) {
                    let t0 = st
                        .since
                        .unwrap_or_else(Instant::now)
                        .max(r.sent_at.unwrap_or(r.at));
                    r.until = Some(t0 + Duration::from_secs_f64(x))
                }
            }
            // a stop of this host's on its way: its outcome says how it ended
            let late = r.sent_at.is_some_and(|t| t.elapsed() > LATE);
            let why = match (
                stopped,
                !run && (was || first && r.sent) && r.stop.is_none(),
            ) {
                (Some(n), _) if r.stop.is_none() => Some(n),
                (None, true) => Some("the camera stopped capturing".to_string()),
                // gone out, and a capture state read since LATE passed shows none: not begun
                (None, false)
                    if r.sent
                        && !r.seen
                        && !run
                        && read
                        && late
                        && r.stop.is_none()
                        && st.cap_at.zip(r.sent_at).is_some_and(|(a, s)| a > s + LATE) =>
                {
                    Some("the camera did not begin capturing".to_string())
                }
                _ => None,
            };
            if let Some(w) = why {
                let n = r.n;
                if s.ended.as_ref().is_none_or(|e| e.0 != n) {
                    s.ended = Some((n, Err(w)))
                }
                s.rec = None
            }
        }
        (s.cap, s.csid) = (st, sid)
    }

    /// Releases the camera after [`Shared::idle`] without a call, unless a call runs, a download runs or can start
    /// ([`busy`]), a delete runs (a Disconnect would stop it), or the camera captures (or this host started a
    /// recording).
    fn idle_check(&self) {
        let on = {
            let s = self.st.lock().unwrap();
            let free = s.deleting.is_none() && !capturing(&s) && s.rec.is_none();
            s.info.conn == Link::On && !s.released && free
        };
        if !on
            || self.calls.load(Relaxed) > 0
            || self.last.lock().unwrap().elapsed() < self.idle
            || self.busy()
        {
            return;
        }
        self.st.lock().unwrap().released = true;
        self.log.line(&format!(
            "released the camera after {} s without a call",
            self.idle.as_secs()
        ));
        self.cmd(Cmd::Disconnect)
    }
}

impl State {
    /// A note of the workers: numbered, the newest [`NOTES`] kept.
    fn note(&mut self, n: String, e: bool) {
        self.seq += 1;
        let k = self.seq;
        if self.notes.len() >= NOTES {
            self.notes.pop_front();
        }
        self.notes.push_back((k, n, e))
    }
}

/// Whether the camera captures: a recording (the camera worker's word) or any capture the capture worker reported on
/// the session now (a timelapse, interval or starlapse too).
pub fn capturing(s: &State) -> bool {
    s.info.busy || (s.csid == s.tsid && s.cap.on && capture::running(s.cap.cap))
}

/// Where a host's capture reports come from: its own capture worker, or a copy of the window's ([`Host::attach`]).
enum CapFeed {
    Own(capture::Worker),
    Tee(Receiver<(u32, capture::St)>),
}

/// The capture thread: the capture worker kept on the camera worker's session (a new one sent as it comes, `None`
/// when it ends; the window's worker only follows it, never reloading the session it has), its reports into the
/// state, until the host stops; then its own worker dropped (its pending calls fail once the session closed) and the
/// camera's notes no longer passed on to it, or the copy of the window's let go of (the window's notes go on).
fn cap_pump(sh: Arc<Shared>, w: CapFeed) {
    let rx = match &w {
        CapFeed::Own(w) => &w.rx,
        CapFeed::Tee(r) => r,
    };
    let mut sid = None;
    while !sh.cstop.load(Relaxed) {
        let (n, c) = {
            let t = sh.tap.lock().unwrap();
            (t.sid, t.cam.clone())
        };
        if sid != Some(n) {
            sid = Some(n);
            {
                let mut s = sh.st.lock().unwrap();
                s.tsid = n;
                // an agent's session goes on in a reconnect: the newest session of its camera
                if c.is_some()
                    && let Some(l) = &mut s.agent
                {
                    l.sid = n
                }
            }
            let _ = match &w {
                CapFeed::Own(w) => w.tx.send(capture::Cmd::Cam(n, c)),
                CapFeed::Tee(_) => sh.ctx.lock().unwrap().send(capture::Cmd::Follow(n, c)),
            };
            sh.bump()
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((n, st)) => {
                sh.apply_cap(n, st);
                while let Ok((n, st)) = rx.try_recv() {
                    sh.apply_cap(n, st)
                }
                sh.bump()
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if let CapFeed::Own(_) = w {
        sh.tap.lock().unwrap().notes = None
    }
}

/// The stops of recordings this host started with `seconds` (`capture_record`; due `seconds` after the camera began
/// capturing, [`Rec::until`]), or stopped before they began ([`Rec::due`]): once one is due and its start went out, its
/// stop, again every 5 s while it fails (the link lost meanwhile, or the camera not capturing yet: once it is), until
/// the host ends. x5desk's window's wait lapsing too ([`Shared::lapse`]).
async fn timer(h: std::sync::Weak<Host>) {
    let mut t = tokio::time::interval(Duration::from_millis(250));
    let mut next = None;
    loop {
        t.tick().await;
        let Some(h) = h.upgrade() else { break };
        if h.sh.ct.is_cancelled() {
            break;
        }
        h.sh.lapse();
        let due = {
            let s = h.sh.st.lock().unwrap();
            (s.rec.as_ref())
                .filter(|r| r.sent && (r.due || r.until.is_some_and(|u| u <= Instant::now())))
                .map(|r| r.n)
        };
        let Some(n) = due else {
            next = None;
            continue;
        };
        if next.is_some_and(|t| Instant::now() < t) {
            continue;
        }
        let c = Conn::new(h.clone(), "timer", None);
        match c.timed_stop(n).await {
            Ok(()) => next = None,
            Err(e) => {
                if next.is_none() {
                    h.sh.log.line(&format!(
                        "the timed stop of capture {n} failed: {e}; again every 5 s"
                    ))
                }
                next = Some(Instant::now() + Duration::from_secs(5))
            }
        }
    }
}

/// What the end's stop came to.
enum Stopped {
    /// it stopped the camera's capture of recording `n` (its start's number): the clip
    Clip(u64, String),
    /// the recording had ended (`n`: the camera showed it capturing, now no more), or its start was refused
    Ended(Option<u64>),
    /// the camera did not capture until the end: its start went out (it may begin yet), or was not answered
    Never(bool),
}

/// At the host's end (and the window's Disconnect, [`Host::stop_own`]): a recording this host started stopped on the
/// camera's session directly (a stop behind the capture worker's queue could come after the session closed). The
/// camera's capture state is read until it shows the capture (then stopped), or the recording is known to have ended
/// or been refused, or `bound` passed (a start still on its way, or the camera slow to begin), the stop's answer
/// waited for [`STOP_ANSWER`] more. What came of it goes to the log, and is returned: a recording that may still run
/// is said so. One it stopped or saw end is this host's no more ([`State::rec`]: the session may close before the
/// camera's capture report comes). None: this host started none. One at a time ([`Shared::stopping`]): a stop under
/// way is waited for within `bound` (then nothing left to stop unless it failed; still under way then, this one gives
/// up and sends none), and this one tries only for what is left of `bound`, so every call returns within `bound` and
/// [`STOP_ANSWER`].
fn stop_own(sh: &Arc<Shared>, bound: Duration) -> Option<String> {
    let end = Instant::now() + bound;
    let may = "the recording this host started may still run";
    sh.st.lock().unwrap().rec.as_ref()?;
    // a stop under way (the window's Stop agents' jobs, its Disconnect question, the end): its outcome waited for
    let _one = loop {
        match sh.stopping.try_lock() {
            Ok(g) => break g,
            Err(TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(TryLockError::WouldBlock) if Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(TryLockError::WouldBlock) => {
                sh.st.lock().unwrap().rec.as_ref()?;
                let l = format!(
                    "{may}: an earlier stop of it had no outcome within {} s",
                    secs(bound)
                );
                sh.log.line(&l);
                return Some(l);
            }
        }
    };
    sh.st.lock().unwrap().rec.as_ref()?;
    let Some(cam) = sh.tap.lock().unwrap().cam.clone() else {
        let l = "the camera's session is gone: the recording this host started may still run";
        sh.log.line(l);
        return Some(l.into());
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let s2 = sh.clone();
    let r = std::thread::Builder::new()
        .name("x5-mcp-stop".into())
        .spawn(move || {
            let r = (|| -> link::Result<Stopped> {
                loop {
                    let x = cam.capture_status().wait()?;
                    let Some(rec) = s2.st.lock().unwrap().rec.clone() else {
                        return Ok(Stopped::Ended(None));
                    };
                    if capture::running(x.state) {
                        let v = match conf::shot(&rec.mode) {
                            Shot::Lapse(x) => cam.stop_timelapse(x).wait()?,
                            Shot::Rec(x) => cam.stop_capture(x).wait()?,
                            _ => cam.stop_capture(pb::RecordMode::Normal).wait()?,
                        };
                        return Ok(Stopped::Clip(rec.n, v.uri));
                    }
                    if rec.seen {
                        return Ok(Stopped::Ended(Some(rec.n)));
                    }
                    if Instant::now() + Duration::from_millis(300) >= end {
                        return Ok(Stopped::Never(rec.sent));
                    }
                    std::thread::sleep(Duration::from_millis(300))
                }
            })();
            let _ = tx.send(r);
        });
    let w = end.saturating_duration_since(Instant::now()) + STOP_ANSWER;
    let r = r.map(|_| rx.recv_timeout(w));
    // the recording it stopped, or saw end, ended (unless a stop of a tool's or the camera's report took it first)
    let gone = match &r {
        Ok(Ok(Ok(Stopped::Clip(n, u)))) => Some((*n, Ok(Some(u.clone())))),
        Ok(Ok(Ok(Stopped::Ended(Some(n))))) => {
            Some((*n, Err("the camera stopped capturing".to_string())))
        }
        _ => None,
    };
    if let Some((n, e)) = gone {
        let mut s = sh.st.lock().unwrap();
        if s.rec.as_ref().is_some_and(|r| r.n == n) {
            s.rec = None;
            if s.ended.as_ref().is_none_or(|e| e.0 != n) {
                s.ended = Some((n, e))
            }
        }
        drop(s);
        sh.bump()
    }
    let l = match r {
        Ok(Ok(Ok(Stopped::Clip(_, u)))) => format!("stopped the recording this host started: {u}"),
        Ok(Ok(Ok(Stopped::Ended(_)))) => "the recording this host started had ended".into(),
        Ok(Ok(Ok(Stopped::Never(true)))) => format!(
            "{may}: its start went out, but the camera did not capture within {} s",
            secs(bound)
        ),
        Ok(Ok(Ok(Stopped::Never(false)))) => format!("{may}: its start was not answered"),
        Ok(Ok(Err(e))) => format!("{may}: its stop failed: {e}"),
        Ok(Err(_)) => format!("{may}: no answer to its stop within {} s", secs(bound)),
        Err(e) => format!("{may}: {e}"),
    };
    sh.log.line(&l);
    Some(l)
}

/// `d` in seconds as the log says it: whole ones bare (5), else to a tenth (2.5).
fn secs(d: Duration) -> String {
    let x = d.as_secs_f64();
    match x.fract() == 0.0 {
        true => format!("{x:.0}"),
        false => format!("{x:.1}"),
    }
}

/// Whether a download of `q` runs or can start: a queued card import whose file is there, any queued camera
/// download (the idle check runs only while the camera is on). An import whose card went never starts, so it does not
/// keep the camera.
fn busy(q: &dl::Queue) -> bool {
    q.v.iter().any(|d| match d.st {
        dl::St::Running => true,
        dl::St::Queued => dl::local(&d.uri).is_none_or(Path::exists),
        _ => false,
    })
}

/// What a look at the runs found ([`Shared::look`]).
#[derive(Default)]
struct Look {
    /// the runs that ended, to be settled
    ended: Vec<Ended>,
    /// those a cancel for them did not end within [`GRACE`]: handle, lane, why
    stuck: Vec<(String, Lane, Stuck)>,
    /// a job failed as a lost device fails one, or the watchdog cancelled one: the GPU is probed
    probe: bool,
}

/// A run that ended: its handle, its end, and for a done still its file and identity (its preview made first).
struct Ended {
    h: String,
    end: End,
    preview: Option<(PathBuf, media::part::Id)>,
}

/// The poller's own state between its looks.
#[derive(Default)]
struct Poller {
    /// since when no render job of this host is unfinished, and whether the GPU was trimmed since
    idle: Option<Instant>,
    trimmed: bool,
    /// a probe under way (of device [`Render::epoch`] then), and when the last one began
    probe: Option<(tokio::task::JoinHandle<Result<(), String>>, u64)>,
    probed: Option<Instant>,
    /// the device whose loss was handled (the window's render worker: a new one's device is another)
    lost: Option<u64>,
}

/// Starts this host's poller unless it runs (with the host's first render job; it runs until the host ends).
pub(crate) fn poll(sh: &Arc<Shared>) {
    if !sh.polling.swap(true, Relaxed) {
        tokio::spawn(poller(sh.clone()));
    }
}

/// The poller, one task per host from its first render job until `sh.ct`: every [`POLL`] the runs' states into their
/// records, each one that ended settled by identity (a done still once its preview is kept, so a waiting call never
/// reads it done without an image); the watchdog; idle system sleep kept off while a render job of this host is
/// unfinished; a suspect GPU probed (at most every [`PROBE`]) and a lost one's runs stopped; after [`TRIM`] with no
/// unfinished job the GPU's idle memory freed, once per idle spell.
async fn poller(sh: Arc<Shared>) {
    let Some(r) = sh.render.clone() else { return };
    let mut t = tokio::time::interval(POLL);
    t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut p = Poller::default();
    loop {
        tokio::select! {
            _ = t.tick() => {}
            _ = sh.ct.cancelled() => break,
        }
        tick(&sh, &r, &mut p).await
    }
}

/// One round of the poller.
async fn tick(sh: &Arc<Shared>, r: &Arc<dyn Render>, p: &mut Poller) {
    crate::server::render::release(sh, r);
    let k = sh.look(true);
    for e in k.ended {
        if let Some((dst, id)) = e.preview {
            match blocking(move || preview(&dst, &id)).await.and_then(|x| x) {
                Ok(v) => keep_preview(sh, &e.h, v),
                Err(w) => sh.log.line(&format!("still {}: no preview: {w}", e.h)),
            }
        }
        sh.end_render(&e.h, e.end);
    }
    // the window's renders run in its render worker, which a stuck lane retires (the next GPU call starts another)
    let win = sh.win.is_some();
    for (h, lane, x) in k.stuck {
        let n = lane.name();
        let why = match (x.lane, win) {
            (true, false) => format!(
                "{}; the GPU's {n} lane is off until this MCP server restarts",
                x.why
            ),
            (true, true) => format!(
                "{}; x5desk's GPU worker for agents that ran it ends, the next GPU call starts another",
                x.why
            ),
            (false, _) => x.why.clone(),
        };
        // its thread may be in a driver call still: no timed recording relies on this host's timer from now on (D23);
        // not when it is in a process of the backend's own (the window's render worker), whose crash spares this host
        if !caught(|| r.isolated()).unwrap_or(false) {
            let _s = sh.st.lock().unwrap();
            sh.wedged.store(true, Relaxed)
        }
        // a decode stuck in a driver call keeps its lane's thread: its queued jobs fail, new ones are refused
        if sh.end_render(&h, End::failed(&why)) && x.lane {
            let w = match win {
                false => format!(
                    "the GPU's {n} lane is stuck ({}): this MCP server must restart to use it",
                    x.why
                ),
                true => format!(
                    "the GPU's {n} lane is stuck ({}) in x5desk's GPU worker for agents, which ends: the next GPU \
                     call starts another",
                    x.why
                ),
            };
            sh.log.line(&w);
            let r = r.clone();
            tokio::spawn(blocking(move || r.wedge(lane, &w)));
        }
    }
    let st = gpu_st(&**r);
    // a backend that started another device since (the window's render worker): that one's loss is handled too
    let dev = caught(|| r.epoch()).unwrap_or(0);
    if p.lost.is_some_and(|d| d != dev) {
        (p.lost, p.probed) = (None, None)
    }
    let suspect = matches!(&st, GpuSt::Ready(i) if i.suspect);
    if (k.probe || suspect && p.probed.is_none_or(|t| t.elapsed() >= PROBE))
        && p.probe.is_none()
        && p.lost.is_none()
    {
        let r = r.clone();
        let t = tokio::spawn(async move { blocking(move || r.probe()).await.and_then(|x| x) });
        p.probe = Some((t, dev));
        p.probed = Some(Instant::now())
    }
    if let Some((t, d)) = p.probe.take_if(|t| t.0.is_finished()) {
        // read once it ended: at least the number of the device it reached, which may be newer than `dev` (read before)
        let now = caught(|| r.epoch()).unwrap_or(0);
        match t.await.map_err(|e| e.to_string()).and_then(|x| x) {
            Ok(()) => sh.log.line("the GPU's probe passed"),
            // of the device it began under, in use still (a newer one's loss is its own: its runs are not this one's)
            Err(w) if d == now && p.lost.is_none() => {
                p.lost = Some(d);
                sh.lost(&w, d)
            }
            Err(_) => {}
        }
    }
    if let GpuSt::Dead(w) = &st
        && p.lost.is_none()
    {
        p.lost = Some(dev);
        sh.lost(w, dev)
    }
    let busy = !sh.runs.lock().unwrap().is_empty();
    {
        let mut g = sh.keep.lock().unwrap();
        if busy != g.is_some() {
            *g = busy.then(cam::awake::keep)
        }
    }
    if busy {
        (p.idle, p.trimmed) = (None, false)
    } else if !p.trimmed
        && p.idle.get_or_insert_with(Instant::now).elapsed() >= TRIM
        && matches!(st, GpuSt::Ready(_))
    {
        p.trimmed = true;
        sh.log.line(&format!(
            "no render for {} s: the GPU's idle decoders and RAFT models freed",
            TRIM.as_secs()
        ));
        let r = r.clone();
        tokio::spawn(blocking(move || r.trim()));
    }
}

/// The end's wait for this host's renders, which its sweep cancelled: every 50 ms each one that ended settled, until
/// none is left or [`RENDERS`] after the sweep; then the rest settled as they are, by identity (a writer still in the
/// driver writes into an orphan inode and publishes nothing; a publish that landed meanwhile reads done).
fn wind(sh: &Shared) {
    let end = *sh.ending.get_or_init(Instant::now) + RENDERS;
    loop {
        for e in sh.look(false).ended {
            sh.end_render(&e.h, e.end);
        }
        if sh.runs.lock().unwrap().is_empty() || Instant::now() >= end {
            break;
        }
        std::thread::sleep(Duration::from_millis(50))
    }
    let left: Vec<String> = sh.runs.lock().unwrap().keys().cloned().collect();
    for h in left {
        let was = {
            let j = sh.jobs.lock().unwrap();
            (j.r.v.iter().position(|r| r.h == h))
                .map(|i| (j.r.v[i].kind.name(), j.r.prog(i).phase.unwrap_or("?")))
        };
        if let Some((k, p)) = was {
            sh.log.line(&format!(
                "{k} {h} still in {p} at the host's end, {} s after its cancel",
                RENDERS.as_secs()
            ))
        }
        sh.end_render(&h, End::cancelled(sh.ended()));
    }
}

/// Where a host's camera reports come from: its own camera worker, or a copy of the window's ([`Host::attach`]).
enum Feed {
    Own(Worker),
    Tee(Receiver<Up>),
}

/// The pump: the worker's reports into the state until the host stops, then the host's end. Its own worker: the
/// renders swept, a recording it started stopped, the session closed and the worker gone (its drop quits it cleanly;
/// a running download keeps its `.part`). The window's: the renders swept ([`CLOSED`]), the recording stopped, the
/// copies of the window's reports let go of and the agents' queue too ([`detach`]); the window's session, workers and
/// camera notes go on. Then [`finish`].
fn pump(sh: Arc<Shared>, f: Feed) {
    {
        let rx = match &f {
            Feed::Own(w) => &w.rx,
            Feed::Tee(r) => r,
        };
        while !sh.stop.load(Relaxed) {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(u) => {
                    sh.apply(u);
                    while let Ok(u) = rx.try_recv() {
                        sh.apply(u)
                    }
                    sh.bump()
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    // the window's: this host serves no more (its queue closes, its kept files go to the next host)
                    if sh.kind == Kind::Window {
                        sh.log.line("x5desk's window's camera worker ended");
                        sh.stop.store(true, Relaxed);
                        sh.ct.cancel()
                    }
                    break;
                }
            }
            sh.idle_check()
        }
    }
    let (stuck, gone) = match f {
        Feed::Own(w) => {
            // the renders cancelled first: they wind down while the recording stops and the worker ends
            sh.sweep();
            let gone = end_backend(&sh);
            stop_own(&sh, STOPPING);
            let _ = w.tx.send(Cmd::Disconnect);
            // the capture worker ends on its own thread: its calls fail once the session closed
            sh.cstop.store(true, Relaxed);
            // its end puts the running download back in the queue, stopped, and saves the queue; one held up by a
            // camera call past ENDING is left to the process's end, and the queue handed on without it
            let (tx, rx) = mpsc::channel();
            let r = std::thread::Builder::new()
                .name("x5-mcp-end".into())
                .spawn(move || {
                    drop(w);
                    let _ = tx.send(());
                });
            let stuck = r.is_ok() && rx.recv_timeout(ENDING) == Err(RecvTimeoutError::Timeout);
            let stuck = stuck.then(|| {
                format!(
                    "the camera worker did not end within {} s: its queue goes to the next host without it",
                    ENDING.as_secs()
                )
            });
            (stuck, gone)
        }
        Feed::Tee(rx) => {
            let _ = sh.why.set(CLOSED);
            sh.sweep();
            let gone = end_backend(&sh);
            stop_own(&sh, WINDOW_STOPPING.saturating_sub(STOP_ANSWER));
            // the copy of the capture worker's reports let go of with the capture thread's end (within 100 ms)
            sh.cstop.store(true, Relaxed);
            if let Some(t) = sh.cap.lock().unwrap().take() {
                let _ = t.join();
            }
            (detach(&sh, rx), gone)
        }
    };
    // the backend's process gone (within WORKER, 2 s more when a killed one is not reaped): its runs read ended, and
    // the renders settle at once
    if let Some(t) = gone {
        let _ = t.join();
    }
    finish(&sh, stuck)
}

/// The end of the backend's process of its own, if it has one ([`Render::end`]: the window's render worker), within
/// [`WORKER`] (2 s more when a killed one is not reaped) on a thread of its own, the renders swept first, then the
/// backend's hold on this host's log let go of ([`Render::log`]); the thread, for the end to wait for.
fn end_backend(sh: &Shared) -> Option<JoinHandle<()>> {
    let r = sh.render.clone()?;
    std::thread::Builder::new()
        .name("x5-mcp-backend".into())
        .spawn(move || {
            let _ = caught(|| r.end(WORKER));
            let _ = caught(|| r.log(None));
        })
        .ok()
}

/// An attached host's end: the window's camera worker lets go of the agents' queue (`Cmd::Lane(None)`, its running
/// download stopped back into it, saved; acked within [`LANE`]), the copy of its reports read meanwhile (a file the
/// detach finished is this host's), then let go of. Not acked in time, or the worker gone (its own end stopped and
/// saved the queue): what [`finish`] logs, the queue handed on as from a worker that did not end.
fn detach(sh: &Shared, rx: Receiver<Up>) -> Option<String> {
    let (tx, ack) = mpsc::channel();
    sh.cmd(Cmd::Lane(None, tx));
    let end = Instant::now() + LANE;
    let r = loop {
        match ack.recv_timeout(Duration::from_millis(20)) {
            Ok(()) => break Ok(()),
            Err(RecvTimeoutError::Timeout) if Instant::now() < end => {}
            Err(e) => break Err(e),
        }
        while let Ok(u) = rx.try_recv() {
            sh.apply(u)
        }
    };
    while let Ok(u) = rx.try_recv() {
        sh.apply(u)
    }
    drop(rx);
    sh.bump();
    match r {
        Ok(()) => None,
        Err(RecvTimeoutError::Timeout) => Some(format!(
            "x5desk's window's camera worker did not let go of the agents' queue within {} s: it goes to the next \
             host without it",
            LANE.as_secs()
        )),
        Err(RecvTimeoutError::Disconnected) => Some(GONE.into()),
    }
}

/// An attached host's start not come to its end ([`Host::attach`]): the window's camera worker took the agents' queue,
/// whose kept files' lock `held` is; dropped while `on` (the start's future dropped), [`let_go`].
struct Unlane {
    cam: Sender<Cmd>,
    q: dl::Shared,
    held: Option<File>,
    on: bool,
}

impl Drop for Unlane {
    fn drop(&mut self) {
        if self.on {
            let_go(&self.cam, &self.q, self.held.take())
        }
    }
}

/// An attached host that does not run after all lets go of the agents' queue `q` before its kept files' lock `held`:
/// its running download stopped back into it, saved and closed (the worker's later saves write nothing), nothing
/// queued started any more, the camera worker told to let go of it; `held` dropped on a thread of its own once the
/// worker acked that (or is gone), [`LANE`] at most, as an attached host's end does (the caller does not wait).
fn let_go(cam: &Sender<Cmd>, q: &dl::Shared, held: Option<File>) {
    {
        let mut q = q.lock().unwrap();
        q.quit();
        q.close();
        for d in q.v.iter_mut().filter(|d| d.st == dl::St::Queued) {
            d.st = dl::St::Paused
        }
    }
    let (tx, ack) = mpsc::channel();
    let _ = cam.send(Cmd::Lane(None, tx));
    let Some(f) = held else { return };
    let r = std::thread::Builder::new()
        .name("x5-mcp-unlane".into())
        .spawn(move || {
            let _ = ack.recv_timeout(LANE);
            drop(f)
        });
    // no thread: dropped with the closure here
    drop(r)
}

/// The end both kinds share, once the worker is gone or let go of the agents' queue: every render settled
/// ([`wind`]), the jobs and the queue saved the last time and closed, their lock let go of last. `stuck`: the worker
/// did not end (let go) in time, said so: the queue's running downloads stopped here, and nothing queued starts any
/// more should it come back.
fn finish(sh: &Shared, stuck: Option<String>) {
    // every render settled before the records are saved the last time
    wind(sh);
    drop(sh.keep.lock().unwrap().take());
    {
        let mut j = sh.jobs.lock().unwrap();
        let mut q = sh.q.lock().unwrap();
        if let Some(w) = &stuck {
            sh.log.line(w);
            q.quit()
        }
        if let Err(e) = j.close() {
            sh.log.line(&format!("the jobs files: {e}"))
        }
        q.close();
        // a worker that comes back starts nothing more
        if stuck.is_some() {
            for d in q.v.iter_mut().filter(|d| d.st == dl::St::Queued) {
                d.st = dl::St::Paused
            }
        }
    }
    // the next host takes them from here
    drop(sh.held.lock().unwrap().take());
    sh.log.line("host stopped");
    sh.bump()
}

/// The lock file `p` (owner-only, its dir too; not through a symlink on unix) taken, trying for up to `wait`; none
/// if it stays another's.
async fn lock_wait(p: &Path, wait: Duration) -> io::Result<Option<File>> {
    if let Some(d) = p.parent() {
        cam::dirs::private(d)?
    }
    let f = config::lock_file(p)?;
    let end = tokio::time::Instant::now() + wait;
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(Some(f)),
            Err(std::fs::TryLockError::WouldBlock) if tokio::time::Instant::now() >= end => {
                return Ok(None);
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                tokio::time::sleep(Duration::from_millis(50)).await
            }
            Err(std::fs::TryLockError::Error(e)) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
    }
}

/// The queue and the jobs kept in `dir`, for the agent folder `agent`, with their lock (waited for up to
/// [`HANDOVER`]) and what to log. Kept downloads and jobs a host of that folder cannot have made are left out (a file
/// edited by hand, or forged): a file outside the folder, one whose name is no safe file name, a source that is
/// neither a camera URI nor a card's `DCIM`; a render not from absolute sources to an `.mp4` or `.jpg`. A download
/// whose file is there without its `.part` is done (it finished uncollected); a render left unfinished is settled by
/// identity ([`Renders::settle`]). Then what earlier hosts left is pruned ([`Jobs::prune`], [`Renders::prune`]) and
/// a finished file's size read for the jobs that show it. In memory without a dir, while the lock stays another's, or
/// when a file is there but cannot be read (it is not taken over); a queue file that is no UTF-8 is moved to
/// `mcp-downloads.bad`.
async fn kept(dir: Option<&Path>, agent: &Path) -> (dl::Queue, Jobs, Option<File>, Vec<String>) {
    let mem = |said: Vec<String>| (dl::Queue::load(None), Jobs::new(String::new()), None, said);
    let Some(d) = dir else { return mem(vec![]) };
    let lf = d.join("mcp-downloads.lock");
    let l = match lock_wait(&lf, HANDOVER).await {
        Ok(Some(l)) => l,
        Ok(None) => {
            return mem(vec![format!(
                "{}: another host holds the download queue, so this host's stays in memory",
                lf.display()
            )]);
        }
        Err(e) => {
            return mem(vec![format!(
                "{}: {e}; the download queue stays in memory",
                lf.display()
            )]);
        }
    };
    let (qf, jf, rf) = (
        d.join("mcp-downloads"),
        d.join("mcp-jobs"),
        d.join("mcp-renders"),
    );
    let lost = |f: &Path, e: &dyn std::fmt::Display| {
        vec![format!(
            "{}: {e}; the download queue stays in memory",
            f.display()
        )]
    };
    let mut said = vec![];
    match std::fs::read(&qf) {
        Ok(b) if std::str::from_utf8(&b).is_err() => {
            let bad = d.join("mcp-downloads.bad");
            if let Err(e) = std::fs::rename(&qf, &bad) {
                return mem(lost(&qf, &e));
            }
            said.push(format!(
                "{}: no UTF-8, moved to {}",
                qf.display(),
                bad.display()
            ))
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => return mem(lost(&qf, &e)),
        _ => {}
    }
    let (mut jobs, bad) = match Jobs::load(String::new(), jf.clone()) {
        Ok(j) => j,
        Err(e) => return mem(lost(&jf, &e)),
    };
    let (mut rs, rbad) = match Renders::load(rf.clone()) {
        Ok(r) => r,
        Err(e) => return mem(lost(&rf, &e)),
    };
    for (f, n) in [(&jf, bad), (&rf, rbad)].into_iter().filter(|x| x.1 > 0) {
        said.push(format!(
            "{}: {n} lines that do not parse left out",
            f.display()
        ))
    }
    let mut q = dl::Queue::load(Some(qf));
    let roots = [
        agent.to_path_buf(),
        std::fs::canonicalize(agent).unwrap_or_default(),
    ];
    let inside = |p: &Path| {
        roots
            .iter()
            .any(|r| !r.as_os_str().is_empty() && p.starts_with(r))
            && !(p.components()).any(|c| matches!(c, Component::ParentDir | Component::CurDir))
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(album::safe)
    };
    let from = |u: &str| match dl::local(u) {
        Some(s) => {
            s.is_absolute()
                && s.components().any(|c| c.as_os_str() == "DCIM")
                && !(s.components()).any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        }
        None => u.starts_with('/'),
    } && album::safe(album::name(u));
    let (nq, nj) = (q.v.len(), jobs.v.len());
    q.v.retain(|x| inside(&x.dst) && from(&x.uri));
    jobs.v
        .retain(|j| j.files.iter().all(|f| inside(&f.dst) && from(&f.uri)));
    if q.v.len() < nq || jobs.v.len() < nj {
        said.push(format!(
            "left out, not from a camera or card into {}: {} downloads, {} jobs",
            agent.display(),
            nq - q.v.len(),
            nj - jobs.v.len()
        ))
    }
    let nr = rs.v.len();
    rs.v.retain(|r| {
        r.src.iter().all(|s| s.is_absolute())
            && inside(&r.dst)
            && matches!(
                r.dst.extension().and_then(|e| e.to_str()),
                Some("mp4" | "jpg")
            )
    });
    if rs.v.len() < nr {
        said.push(format!(
            "left out, not from absolute sources into {}: {} render jobs",
            agent.display(),
            nr - rs.v.len()
        ))
    }
    // before the pruning: a record that goes still had its `.part` to remove
    said.extend(rs.settle());
    // a download that finished but was not collected (its host's worker held up at its end), or a file there
    // meanwhile: done, never fetched over it
    for x in q.v.iter_mut().filter(|x| x.st != dl::St::Done) {
        if x.dst.is_file() && !media::part::of(&x.dst).exists() {
            x.st = dl::St::Done
        }
    }
    jobs.prune(&mut q);
    rs.prune();
    for x in q.v.iter().filter(|x| x.st == dl::St::Done) {
        if let Ok(m) = std::fs::metadata(&x.dst) {
            x.prog.total.store(m.len(), Relaxed);
            x.prog.done.store(m.len(), Relaxed)
        }
    }
    q.save();
    if let Err(e) = jobs.save() {
        said.push(format!("the jobs file: {e}"))
    }
    if let Err(e) = rs.save() {
        said.push(format!("the renders file: {e}"))
    }
    if !jobs.v.is_empty() || !q.v.is_empty() || !rs.v.is_empty() {
        said.push(format!(
            "kept from earlier hosts: {} jobs, {} downloads, {} render jobs",
            jobs.v.len(),
            q.v.len(),
            rs.v.len()
        ))
    }
    jobs.r = rs;
    (q, jobs, Some(l), said)
}

/// The `id=` of the app's `<config>/x5desk/settings` (the client id the camera remembers once its user allowed this
/// computer) and its thumbnail cache limit. Nothing else of the GUI's settings reaches agents.
pub(crate) fn app_settings() -> (Option<String>, Option<u64>) {
    let f = cam::dirs::xdg("XDG_CONFIG_HOME", ".config").map(|d| d.join("x5desk").join("settings"));
    let t = f
        .and_then(|f| std::fs::read_to_string(f).ok())
        .unwrap_or_default();
    let v = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
    (
        v("id=").filter(|s| !s.is_empty()).map(String::from),
        v("cache=").and_then(|s| s.parse().ok()),
    )
}

/// A random (version 4) UUID.
fn uuid() -> String {
    let (a, b) = (job::random(), job::random());
    let mut x = [0u8; 16];
    x[..8].copy_from_slice(&a.to_le_bytes());
    x[8..].copy_from_slice(&b.to_le_bytes());
    (x[6], x[8]) = (x[6] & 0x0f | 0x40, x[8] & 0x3f | 0x80);
    let h: String = x.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

/// The Wi-Fi client id: the app's (the camera already knows it if its user allowed x5desk), else one of the agents'
/// own, kept as `id` in `<config>/x5desk/mcp` (looked up or made under the file's lock, so hosts agree on one).
fn wifi_id() -> String {
    if let (Some(id), ..) = app_settings() {
        return id;
    }
    let Some(f) = config::file() else {
        return uuid();
    };
    config::get_or_set(&f, "id", uuid).unwrap_or_else(|e| {
        eprintln!("x5desk mcp: {}: {e}", f.display());
        uuid()
    })
}

/// The `--allow-dir`s, canonical; each must be a directory.
fn allow_dirs(v: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut allow = vec![];
    for d in v {
        let c =
            std::fs::canonicalize(d).map_err(|e| format!("--allow-dir {}: {e}", d.display()))?;
        if !c.is_dir() {
            return Err(format!("--allow-dir {}: not a directory", d.display()));
        }
        allow.push(c)
    }
    Ok(allow)
}

/// Where a host's tiers come from: [`Opts::tiers`]; with a simulated camera or `dir` the environment's
/// (`X5DESK_MCP_TIERS`, else [`Tiers::SIM`]; a real camera's at most [`Tiers::FILES`]); else the user's file.
fn tiers_src(o: &Opts, sim: bool) -> Result<Source, String> {
    Ok(match &o.tiers {
        Some(s) => s.clone(),
        None if sim || o.dir.is_some() => {
            let t = match std::env::var("X5DESK_MCP_TIERS") {
                Ok(v) => Tiers::parse(&v).map_err(|e| format!("X5DESK_MCP_TIERS: {e}"))?,
                Err(_) => Tiers::SIM,
            };
            // `dir` is a real camera: the environment gives it no camera, delete or untested tier
            Source::Fixed(match sim {
                true => t,
                false => t.and(Tiers::FILES),
            })
        }
        None => config::file().map_or(Source::Fixed(Tiers::NONE), Source::File),
    })
}

/// What a host has before its workers run: the tiers' watch, the kept queue and jobs with their lock (or why they
/// stay in memory), its id and its log.
struct Kept {
    tw: config::Watch,
    q: dl::Shared,
    jobs: Jobs,
    held: Option<File>,
    memory: Option<String>,
    id: String,
    log: Log,
}

/// The tiers read, the kept queue and jobs taken ([`kept`]: from `state`, for the agent folder `agent`), an id none
/// of the kept jobs has, the log at `logp` begun (`what`: how the host runs).
async fn keep(
    o: &Opts,
    src: Source,
    state: Option<&Path>,
    agent: &Path,
    logp: Option<PathBuf>,
    secrets: &Secrets,
    what: &str,
) -> Kept {
    let mut tw = config::Watch::host(src, o.narrow);
    let (q, mut jobs, held, said) = kept(state, agent).await;
    let memory = held.is_none().then(|| {
        (said.first().cloned())
            .unwrap_or_else(|| "no config dir: the download queue stays in memory".into())
    });
    // a handle names one job: an id none of the kept jobs has, of either kind
    let mut id = job::host_id();
    let used = |id: &str| {
        let of = |h: &String| h.rsplit_once('-').is_some_and(|(h, _)| h == id);
        jobs.v.iter().any(|j| of(&j.h)) || jobs.r.v.iter().any(|r| of(&r.h))
    };
    while used(&id) {
        id = job::host_id()
    }
    jobs.host = id.clone();
    let log = Log::new(logp, secrets.clone());
    log.line(&format!("host {id} started{what}, tiers {}", tw.tiers()));
    if let Some(w) = tw.skipped() {
        log.line(&w)
    }
    for l in said {
        log.line(&l)
    }
    Kept {
        tw,
        q: Arc::new(Mutex::new(q)),
        jobs,
        held,
        memory,
        id,
        log,
    }
}

/// The rest of what a host is made of: its kind, the workers' commands and session, its folders and secrets.
struct Parts {
    kind: Kind,
    win: Option<Win>,
    tx: Sender<Cmd>,
    ctx: Sender<capture::Cmd>,
    tap: Taps,
    secrets: Secrets,
    agent: PathBuf,
    allow: Vec<PathBuf>,
    downloads: bool,
    idle: Duration,
    wifi: OnceLock<String>,
    sim: bool,
    render: Option<Arc<dyn Render>>,
    gpu_child: Option<PathBuf>,
}

/// A host: the camera worker, the state, the jobs, its connections.
pub struct Host {
    pub(crate) sh: Arc<Shared>,
    pump: Mutex<Option<JoinHandle<()>>>,
    sim: Option<Sim>,
}

impl Host {
    /// Takes the kept queue and jobs (waiting for an ending host to let go of them, [`HANDOVER`]), starts the
    /// worker, its pump and the tiers' watch (a task: call it inside a tokio runtime with time enabled). Fails when an
    /// `--allow-dir` is missing, `X5DESK_MCP_TIERS` does not parse, there is no video folder, or the `--sim` dirs
    /// cannot be made.
    pub async fn new(o: Opts) -> Result<Arc<Host>, String> {
        let rt = tokio::runtime::Handle::try_current()
            .map_err(|_| "Host::new needs a tokio runtime".to_string())?;
        let secrets = Secrets::default();
        let allow = allow_dirs(&o.allow)?;
        let sim = match &o.sim {
            Some(so) => Some(Sim::new(so).map_err(|e| format!("--sim: {e}"))?),
            None => None,
        };
        let (connect, cache, watch, agent, logp, downloads) = match &sim {
            Some(s) => (
                s.connect(),
                Cache::at(None),
                disk::Watch::hook(vec![s.card.clone()]),
                s.agent.clone(),
                Some(s.log.clone()),
                false,
            ),
            None if o.dir.is_some() => {
                let d = o.dir.as_ref().unwrap();
                (
                    match o.nocam {
                        true => cam::camera::none("--sim"),
                        false => Box::new(link::Camera::usb) as cam::camera::Connect,
                    },
                    Cache::at(None),
                    match o.nocam {
                        true => disk::Watch::hook(vec![]),
                        false => disk::Watch::new(vec![]),
                    },
                    d.join("agent"),
                    Some(d.join("mcp.log")),
                    false,
                )
            }
            None => {
                let mut c = Cache::new();
                c.cap = app_settings().1.unwrap_or(c.cap);
                let agent = paths::agent().ok_or("no video folder (HOME not set)")?;
                (
                    Box::new(link::Camera::usb) as cam::camera::Connect,
                    c,
                    disk::Watch::new(vec![]),
                    agent,
                    crate::log::file(),
                    true,
                )
            }
        };
        // the simulated camera's access-point password is not among them: the host learns it from the camera
        if sim.is_some() {
            secrets.add(sim::MARKER);
            secrets.add(sim::ID)
        }
        let src = tiers_src(&o, sim.is_some())?;
        // the queue and the jobs are kept in the config dir; under `--sim` and `dir` in theirs
        let state = match (&sim, &o.dir) {
            (Some(s), _) => Some(s.dir.clone()),
            (None, Some(d)) => Some(d.clone()),
            (None, None) => config::file().and_then(|f| f.parent().map(Path::to_path_buf)),
        };
        let what = match sim {
            Some(_) => " (simulated camera)",
            None => "",
        };
        let k = keep(&o, src, state.as_deref(), &agent, logp, &secrets, what).await;
        let auto = Arc::new(AtomicBool::new(false));
        // the capture worker on the camera worker's session, the camera's notifications passed on to it (under the
        // tap's lock: a send only)
        let tap = Taps::default();
        let cw = capture::Worker::spawn(|| {});
        let ctx = cw.tx.clone();
        let t2 = ctx.clone();
        tap.lock().unwrap().notes = Some(Box::new(move |n: &link::Note| {
            drop(t2.send(capture::Cmd::Note(n.clone())))
        }));
        // the bus is followed (the camera's plug state; not with `nocam`) but never connected on its own; the
        // simulated camera is "plugged in" instead
        let w = Worker::spawn(
            connect,
            k.q.clone(),
            cache,
            auto,
            sim.is_none() && !o.nocam,
            tap.clone(),
            || {},
        );
        let _ = w.tx.send(Cmd::Watch(watch));
        if sim.is_some() {
            let _ = w.tx.send(Cmd::Plug(Plug::App));
        }
        let p = Parts {
            kind: Kind::Headless,
            win: None,
            tx: w.tx.clone(),
            ctx,
            tap,
            secrets,
            agent,
            allow,
            downloads,
            idle: o.idle,
            wifi: match o.dir {
                Some(_) => OnceLock::from(uuid()),
                None => OnceLock::new(),
            },
            sim: sim.is_some(),
            render: o.backend.render.clone(),
            gpu_child: o.gpu_child.clone(),
        };
        Host::launch(&rt, k, p, Feed::Own(w), CapFeed::Own(cw), sim)
    }

    /// A host of x5desk's window ([`Kind::Window`]) over its workers (`a`), with `o`'s tiers, folders (`dir`: the
    /// agent folder, log and kept files under it, as for [`Host::new`]; else the user's), allowed dirs and render
    /// backend. In this order: the kept queue and jobs taken (waiting up to [`HANDOVER`] for a host that ends; still
    /// another's: in memory, [`Host::memory`]), copies of both workers' reports asked for, the agents' queue handed
    /// to the camera worker (acked within [`LANE`], else taken once it gets to it); the caller serves after. Given up
    /// before (this future dropped, a thread not started), the camera worker lets go of the agents' queue, closed
    /// first, before the kept files go ([`let_go`]). Never connects, follows the bus, watches cards, sets the camera's
    /// clock or releases the camera when idle; its end leaves the window's session and workers ([`pump`]); the window's
    /// camera worker ending first ends it too. Fails as [`Host::new`] does, and with `o.sim` (the window has the
    /// camera).
    pub async fn attach(o: Opts, a: Attach) -> Result<Arc<Host>, String> {
        let rt = tokio::runtime::Handle::try_current()
            .map_err(|_| "Host::attach needs a tokio runtime".to_string())?;
        if o.sim.is_some() {
            return Err("Host::attach: the window has the camera, so no --sim".into());
        }
        let secrets = Secrets::default();
        let allow = allow_dirs(&o.allow)?;
        let (agent, logp, downloads) = match &o.dir {
            Some(d) => (d.join("agent"), Some(d.join("mcp.log")), false),
            None => (
                paths::agent().ok_or("no video folder (HOME not set)")?,
                crate::log::file(),
                true,
            ),
        };
        if a.sim {
            secrets.add(sim::MARKER);
            secrets.add(sim::ID)
        }
        let src = tiers_src(&o, a.sim)?;
        let state = match &o.dir {
            Some(d) => Some(d.clone()),
            None => config::file().and_then(|f| f.parent().map(Path::to_path_buf)),
        };
        let what = match a.sim {
            true => " in x5desk's window (simulated camera)",
            false => " in x5desk's window",
        };
        let mut k = keep(&o, src, state.as_deref(), &agent, logp, &secrets, what).await;
        // the copies of the window's workers' reports (not before the kept files: they would pile up while a host
        // that ends lets go of them), then the agents' queue beside the window's
        let (ut, ur) = mpsc::channel();
        let _ = a.cam.send(Cmd::Tee(ut));
        let (ct, cr) = mpsc::channel();
        let _ = a.cap.send(capture::Cmd::Tee(ct));
        let (lt, lr) = mpsc::channel();
        let _ = a.cam.send(Cmd::Lane(Some(k.q.clone()), lt));
        // until the host runs (this future dropped meanwhile, a thread not started), the lane let go of and the queue
        // closed before the kept files
        let mut g = Unlane {
            cam: a.cam.clone(),
            q: k.q.clone(),
            held: k.held.take(),
            on: true,
        };
        let took = tokio::task::spawn_blocking(move || lr.recv_timeout(LANE)).await;
        match took {
            Ok(Ok(())) => {}
            // its commands' channel closed: a host on it would serve nothing (the queue let go of by `g`)
            Ok(Err(RecvTimeoutError::Disconnected)) => {
                let e = "x5desk's window's camera worker is gone: no host attached";
                k.log.line(e);
                return Err(e.into());
            }
            _ => k.log.line(&format!(
                "x5desk's window's camera worker did not take the agents' queue within {} s: their downloads start \
                 once it does",
                LANE.as_secs()
            )),
        }
        let p = Parts {
            kind: Kind::Window,
            win: Some(Win {
                queue: a.queue,
                auto: a.auto,
                uses: a.uses,
                encoding: a.encoding,
                shown: a.shown,
                player: a.player.map(crate::server::player::Seat::new),
            }),
            tx: a.cam,
            ctx: a.cap,
            tap: a.tap,
            secrets,
            agent,
            allow,
            downloads,
            idle: Duration::MAX,
            wifi: match o.dir {
                Some(_) => OnceLock::from(uuid()),
                None => OnceLock::new(),
            },
            sim: a.sim,
            render: o.backend.render.clone(),
            gpu_child: o.gpu_child.clone(),
        };
        // from here `launch` lets go of them should it fail
        g.on = false;
        k.held = g.held.take();
        Host::launch(&rt, k, p, Feed::Tee(ur), CapFeed::Tee(cr), None)
    }

    /// The shared state made of `k` and `p`, the capture thread and the pump started on their feeds, the tiers'
    /// watch and the timer.
    fn launch(
        rt: &tokio::runtime::Handle,
        k: Kept,
        p: Parts,
        feed: Feed,
        cf: CapFeed,
        sim: Option<Sim>,
    ) -> Result<Arc<Host>, String> {
        let Kept {
            mut tw,
            q,
            jobs,
            held,
            memory,
            id,
            log,
        } = k;
        let sh = Arc::new(Shared {
            jobs: Mutex::new(jobs),
            held: Mutex::new(held),
            id,
            tx: Mutex::new(p.tx),
            st: Mutex::default(),
            ver: watch::Sender::new(0),
            q,
            secrets: p.secrets,
            log,
            agent: p.agent,
            allow: p.allow,
            downloads: p.downloads,
            tiers: watch::Sender::new(tw.tiers()),
            ct: CancellationToken::new(),
            stop: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
            last: Mutex::new(Instant::now()),
            idle: p.idle,
            wifi: p.wifi,
            sim: p.sim,
            conns: AtomicUsize::new(0),
            ctx: Mutex::new(p.ctx),
            base: ASKS.load(Relaxed),
            act: tokio::sync::Mutex::new(()),
            tap: p.tap,
            cstop: AtomicBool::new(false),
            render: p.render,
            gpu_child: p.gpu_child,
            runs: Mutex::default(),
            starting: AtomicBool::new(false),
            halt: Arc::default(),
            rendering: AtomicUsize::new(0),
            timed: AtomicBool::new(false),
            wedged: AtomicBool::new(false),
            previews: Mutex::default(),
            polling: AtomicBool::new(false),
            ending: OnceLock::new(),
            keep: Mutex::default(),
            gpu_at: OnceLock::new(),
            kind: p.kind,
            win: p.win,
            paused: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
            memory,
            why: OnceLock::new(),
            cap: Mutex::default(),
            yielding: AtomicBool::new(false),
            lease: Mutex::default(),
            wins: AtomicUsize::new(0),
            stopping: Mutex::default(),
            #[cfg(test)]
            quick: Mutex::default(),
        });
        // the backend's own lines (the window's render worker: its start, its end, its stderr) into this host's log,
        // before the pump that ends it starts
        if let Some(r) = &sh.render {
            let _ = caught(|| r.log(Some(sink(&sh))));
        }
        // a thread not started: the window's camera worker lets go of the agents' queue before the kept files go
        let fail = |sh: &Shared, e: String| {
            sh.cstop.store(true, Relaxed);
            if let Some(r) = &sh.render {
                let _ = caught(|| r.log(None));
            }
            if sh.kind == Kind::Window {
                let_go(
                    &sh.tx.lock().unwrap(),
                    &sh.q,
                    sh.held.lock().unwrap().take(),
                )
            }
            e
        };
        let s4 = sh.clone();
        // what a tee of the window's holds already, before the host serves: the camera worker put its newest report in
        // when it took the tee, before it acked the lane, so the first call sees the window's camera as it is (not
        // the default's "not connected" until the pump got to it)
        if let Feed::Tee(r) = &feed {
            while let Ok(u) = r.try_recv() {
                sh.apply(u)
            }
        }
        let ch = std::thread::Builder::new()
            .name("x5-mcp-cap".into())
            .spawn(move || cap_pump(s4, cf))
            .map_err(|e| fail(&sh, format!("capture thread: {e}")))?;
        *sh.cap.lock().unwrap() = Some(ch);
        let s2 = sh.clone();
        let th = std::thread::Builder::new()
            .name("x5-mcp-pump".into())
            .spawn(move || pump(s2, feed))
            .map_err(|e| fail(&sh, format!("pump thread: {e}")))?;
        let s3 = sh.clone();
        rt.spawn(async move {
            let mut t = tokio::time::interval(RELOAD);
            loop {
                tokio::select! {
                    _ = t.tick() => {}
                    _ = s3.ct.cancelled() => break,
                }
                let n = tw.poll();
                if let Some(w) = tw.skipped() {
                    s3.log.line(&w)
                }
                if let Some(n) = n {
                    s3.log.line(&format!("tiers now {n}"));
                    s3.tiers.send_replace(n);
                }
            }
        });
        let h = Arc::new(Host {
            sh,
            pump: Mutex::new(Some(th)),
            sim,
        });
        rt.spawn(timer(Arc::downgrade(&h)));
        Ok(h)
    }

    /// This host's id: the prefix of its job handles, and what `status` reports.
    pub fn id(&self) -> &str {
        &self.sh.id
    }

    /// The secrets it knows, for a writer of the process's own around a transport ([`scrub::Writer`]).
    pub fn secrets(&self) -> Secrets {
        self.sh.secrets.clone()
    }

    /// The call log (`<cache>/x5desk/mcp.log`; under `--sim` the temp dir's).
    pub fn log(&self) -> &Log {
        &self.sh.log
    }

    /// Where agents write: `<videos>/x5desk/agent` (under `--sim` the temp dir's).
    pub fn agent(&self) -> &Path {
        &self.sh.agent
    }

    /// The tiers enabled now.
    pub fn tiers(&self) -> Tiers {
        *self.sh.tiers.borrow()
    }

    /// The simulated camera and its dirs (`--sim`).
    pub fn sim(&self) -> Option<&Sim> {
        self.sim.as_ref()
    }

    /// Reads the worker's state as it is now.
    pub fn with<T>(&self, f: impl FnOnce(&State) -> T) -> T {
        f(&self.sh.st.lock().unwrap())
    }

    /// Resolves once the host is shutting down.
    pub async fn closed(&self) {
        self.sh.ct.cancelled().await
    }

    /// Whether it is shutting down.
    pub fn is_closed(&self) -> bool {
        self.sh.ct.is_cancelled()
    }

    /// Headless, or x5desk's window's.
    pub fn kind(&self) -> Kind {
        self.sh.kind
    }

    /// Whether it yielded to x5desk's window (`x5desk/yield`), or, attached, the window's end began: every call is
    /// refused, and the end follows.
    pub fn yielded(&self) -> bool {
        self.sh.yielding.load(Relaxed)
    }

    /// Agents' connections now: every one but x5desk's window's own ([`Host::serve_window`]).
    pub fn clients(&self) -> usize {
        (self.sh.conns.load(Relaxed)).saturating_sub(self.sh.wins.load(Relaxed))
    }

    /// Why the kept queue and jobs stay in memory (another host holds their lock, a file is unreadable): what the
    /// window's Activity says; none while they are kept.
    pub fn memory(&self) -> Option<&str> {
        self.sh.memory.as_deref()
    }

    /// Pauses agents (the window's Pause, while it is open; nothing is written to the config) or lets them on: while
    /// paused, new tool calls are refused but `status`, `job_list`, `job_status`, `job_wait` and `job_cancel`; what
    /// runs goes on.
    pub fn pause(&self, on: bool) {
        if self.sh.paused.swap(on, Relaxed) != on {
            self.sh.log.line(match on {
                true => "x5desk's window paused agents",
                false => "x5desk's window let agents on again",
            })
        }
    }

    pub fn paused(&self) -> bool {
        self.sh.paused.load(Relaxed)
    }

    /// The window quits once its running work ends (its quit question's Quit when done), or stays open after all:
    /// meanwhile new tool calls are refused as while paused, saying why; nothing is written to the config.
    pub fn quitting(&self, on: bool) {
        if self.sh.quitting.swap(on, Relaxed) != on {
            self.sh.log.line(match on {
                true => {
                    "x5desk's window quits once its running work ends: agents' new calls refused"
                }
                false => "x5desk's window stays open: agents' calls answered again",
            })
        }
    }

    /// What a quit would end: this host's unfinished renders (and which of them the window's encoder holds back) and
    /// a recording it started (the quit question); its agents' downloads unfinished, which go on with the next host.
    pub fn unfinished(&self) -> Unfinished {
        let (renders, held, downloads) = {
            let (j, q) = (self.sh.jobs.lock().unwrap(), self.sh.q.lock().unwrap());
            let renders = (0..j.r.v.len())
                .map(|i| (i, j.r.prog(i)))
                .filter(|(_, p)| !p.finished())
                .map(|(i, p)| {
                    let x = match p.total {
                        0 => 0.0,
                        t => (p.done as f64 / t as f64).min(1.0),
                    };
                    let r = &j.r.v[i];
                    let name =
                        (r.dst.file_name()).map_or(String::new(), |n| n.to_string_lossy().into());
                    (r.h.clone(), r.kind.name(), x, name)
                })
                .collect::<Vec<_>>();
            let held = (renders.iter())
                .filter(|r| j.r.waits.contains_key(&r.0))
                .map(|r| r.0.clone())
                .collect();
            let dls = (j.v.iter())
                .filter(|d| !d.cancelled && !d.prog(&q).finished())
                .count();
            (renders, held, dls)
        };
        Unfinished {
            renders,
            held,
            recording: self.recording(),
            downloads,
        }
    }

    /// The recording this host started, if one is on the camera or its start on its way (the window's Disconnect
    /// asks first).
    pub fn recording(&self) -> Option<Recording> {
        let s = self.sh.st.lock().unwrap();
        s.rec.as_ref().map(|r| Recording {
            since: r.at.elapsed(),
            until: r.ends_in(),
        })
    }

    /// Whether an agent's photo is being taken: its `capture_photo` past its checks, in its self-timer or waiting for
    /// its shutter's outcome ([`State::photo`]), or that shutter asked of the capture worker with no outcome yet (the
    /// window's Capture screen says so; the host's own camera writes wait for that as long, [`State::asked`]).
    pub fn shooting(&self) -> bool {
        let s = self.sh.st.lock().unwrap();
        let (n, tool) = s.asked;
        s.photo || (n > 0 && tool == "capture_photo" && !s.outs.iter().any(|x| x.0 == n))
    }

    /// How many files an agent's delete on the camera deletes, while it runs (`album_delete`, until its outcome
    /// came): x5desk's window's Camera place says so.
    pub fn deleting(&self) -> Option<usize> {
        let s = self.sh.st.lock().unwrap();
        s.deleting.map(|_| s.dels)
    }

    /// The card an agent's `card_open` showed in the album (asked of the camera worker, or reported shown since): none
    /// once the album showed another source after it. x5desk's window's Library says so while its album shows it.
    pub fn opened(&self) -> Option<PathBuf> {
        self.sh
            .st
            .lock()
            .unwrap()
            .opened
            .as_ref()
            .map(|o| o.0.clone())
    }

    /// Stops the recording this host started on the camera's session directly, trying up to [`STOPPING`] (blocking:
    /// the window's Disconnect, before it disconnects; it does not take the camera writes' turn, so an agent may start
    /// another before the Disconnect: pause agents first). One it stopped, or saw end, is this host's no more at once.
    /// One at a time: a call while another runs waits for it within its own bound (then none, unless that stop
    /// failed; one still under way then is said, and this call sends no stop). What came of it, as logged; none: this
    /// host started none.
    pub fn stop_own(&self) -> Option<String> {
        stop_own(&self.sh, STOPPING)
    }

    /// Cancels every unfinished agents' download and render of this host, as `job_cancel` would one by one (a
    /// download's partial file kept, a render's removed), without waiting for them to stop: the window's Stop. How
    /// many jobs it cancelled.
    pub fn stop_jobs(&self) -> usize {
        let sh = &self.sh;
        let (dls, rs) = {
            let (jobs, q) = (sh.jobs.lock().unwrap(), sh.q.lock().unwrap());
            let dls: Vec<String> = (jobs.v.iter())
                .filter(|j| !j.cancelled && !j.prog(&q).finished())
                .map(|j| j.h.clone())
                .collect();
            let rs: Vec<String> = (0..jobs.r.v.len())
                .filter(|&i| !jobs.r.v[i].cancelled && !jobs.r.prog(i).finished())
                .map(|i| jobs.r.v[i].h.clone())
                .collect();
            (dls, rs)
        };
        let n = dls.len() + rs.len();
        for h in &dls {
            crate::server::cancel_download(sh, h);
        }
        let runs: Vec<Arc<dyn Run>> = (rs.iter())
            .filter_map(|h| crate::server::render::cancel_render(sh, h).ok().flatten())
            .collect();
        for r in runs {
            let _ = caught(|| r.cancel());
        }
        if n > 0 {
            sh.log
                .line(&format!("x5desk's window stopped agents' jobs: {n}"))
        }
        n
    }

    /// The newest tool calls (up to [`crate::log::RING`], oldest first) as the log has them, scrubbed: the window's
    /// recent calls.
    pub fn calls(&self) -> Vec<(SystemTime, String)> {
        self.sh.log.calls()
    }

    /// The hosting client went (its stdin's end): this host's renders are cancelled and no new one is taken, before
    /// the front's drain, so a call waiting for a render answers at once ("the host is shutting down"). Everything
    /// else serves on until [`Host::shutdown`], whose end then finds nothing more to cancel.
    pub fn closing(&self) {
        self.sh.sweep()
    }

    /// Serves one client on `r` / `w` (a stdio pair, a socket's halves, a duplex) with an rmcp service of its own
    /// over this host, until the client goes or the host shuts down. Everything written to `w` is scrubbed. `client`
    /// names it in the log (`stdio`, `endpoint 3`); `narrow`: that client's own `--tiers`, which its `tools/list`,
    /// calls, `status` and instructions follow (the other connections get the host's tiers).
    pub async fn serve<R, W>(
        self: &Arc<Self>,
        r: R,
        w: W,
        client: &str,
        narrow: Option<Tiers>,
    ) -> Result<(), String>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        self.serve_as(r, w, Conn::new(self.clone(), client, narrow))
            .await
    }

    /// Serves x5desk's window's own connection (its Activity pane) as client `window`: as [`Host::serve`], but its
    /// `job_list` and `job_cancel` work whatever the tiers say (turning the tiers off never takes away its Cancel
    /// buttons), and its `job_list` calls are not logged one by one. No other connection can claim this, whatever it
    /// calls itself.
    pub async fn serve_window<R, W>(self: &Arc<Self>, r: R, w: W) -> Result<(), String>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        self.serve_as(r, w, Conn::window(self.clone())).await
    }

    async fn serve_as<R, W>(self: &Arc<Self>, r: R, w: W, conn: Conn) -> Result<(), String>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        if self.sh.ct.is_cancelled() {
            return Err("the host is shutting down".into());
        }
        self.sh.conns.fetch_add(1, Relaxed);
        let win = conn.is_window();
        if win {
            self.sh.wins.fetch_add(1, Relaxed);
        }
        let client = conn.client().to_string();
        let sinks = conn.sinks.clone();
        let w = scrub::Writer::new(w, self.sh.secrets.clone());
        let r = conn.serve_with_ct((r, w), self.sh.ct.child_token()).await;
        let svc = match r {
            Ok(s) => s,
            Err(e) => {
                self.sh.conns.fetch_sub(1, Relaxed);
                if win {
                    self.sh.wins.fetch_sub(1, Relaxed);
                }
                return Err(format!("{client}: {e}"));
            }
        };
        self.sh.log.line(&format!("{client} connected"));
        let peer = svc.peer().clone();
        let mut tiers = self.sh.tiers.subscribe();
        let end = svc.waiting();
        tokio::pin!(end);
        loop {
            tokio::select! {
                _ = &mut end => break,
                r = tiers.changed() => {
                    if r.is_err() {
                        continue;
                    }
                    // a session that began with `initialize` (before 2026-07-28) takes it on the session; later ones
                    // on their subscriptions
                    if peer.peer_info().is_some() {
                        let _ = peer.notify_tool_list_changed().await;
                    }
                    let v: Vec<_> = sinks.lock().unwrap().clone();
                    for s in v {
                        let _ = s.notify_tool_list_changed().await;
                    }
                }
            }
        }
        self.sh.conns.fetch_sub(1, Relaxed);
        if win {
            self.sh.wins.fetch_sub(1, Relaxed);
        }
        self.sh.log.line(&format!("{client} gone"));
        Ok(())
    }

    /// Stops serving (every connection ends), releases the camera and ends the worker; a running download goes back
    /// to the queue with its `.part`, for the next host. Returns once the worker is gone and the queue and the jobs
    /// are saved (the next host may take them). An attached host neither releases the camera nor ends the window's
    /// workers: it lets go of the agents' queue and of the copies of the workers' reports ([`pump`]).
    pub async fn shutdown(&self) {
        self.sh.ct.cancel();
        self.sh.stop.store(true, Relaxed);
        let h = self.pump.lock().unwrap().take();
        if let Some(h) = h {
            let _ = tokio::task::spawn_blocking(move || h.join()).await;
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.sh.ct.cancel();
        self.sh.stop.store(true, Relaxed);
        if let Some(h) = self.pump.lock().unwrap().take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a later host takes: the downloads and jobs into the agent folder from a camera or a card (a finished
    /// file's size read), not those a forged or hand-edited file adds; a queue file that is no UTF-8 is moved aside;
    /// a jobs file there but unreadable is left alone, the queue in memory and the lock let go.
    #[tokio::test]
    // the hold of `remote::FORKS` spans `kept` on purpose: only other threads' spawns take it, never this runtime's
    #[allow(clippy::await_holding_lock)]
    async fn taken() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-taken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let agent = d.join("agent");
        std::fs::create_dir_all(&agent).unwrap();
        let (qf, jf) = (d.join("mcp-downloads"), d.join("mcp-jobs"));
        let (vid, img, lrv) = (
            agent.join("VID_20260116_152935_00_603.insv"),
            agent.join("IMG_20260116_174103_00_620.jpg"),
            agent.join("LRV_20260116_152935_01_603.lrv"),
        );
        std::fs::write(&img, b"12345").unwrap();
        std::fs::write(&lrv, b"123").unwrap();
        let line = |st: &str, u: &str, p: &Path| format!("{st}\t{u}\t\t{}\n", p.display());
        let q = [
            line(
                "queued",
                "/DCIM/Camera01/VID_20260116_152935_00_603.insv",
                &vid,
            ),
            line("queued", "/DCIM/Camera01/IMG_1.jpg", &d.join("zshrc")),
            line("queued", "file:///etc/passwd", &agent.join("passwd")),
            line(
                "queued",
                "/DCIM/Camera01/a.insv",
                &agent.join("..").join("a.insv"),
            ),
            line(
                "done",
                "/DCIM/Camera01/IMG_20260116_174103_00_620.jpg",
                &img,
            ),
            // unsafe names, sources no camera or card has
            line("queued", "/DCIM/Camera01/b.insv", &agent.join("CON")),
            line("queued", "/DCIM/Camera01/c.insv", &agent.join("a:b")),
            line("queued", "/DCIM/Camera01/CON.lrv", &agent.join("d.lrv")),
            line("queued", "DCIM/Camera01/e.insv", &agent.join("e.insv")),
            line(
                "queued",
                "file:///v/X5/DCIM/../../etc/f.insv",
                &agent.join("f.insv"),
            ),
            // finished, but its host did not collect it: done (then pruned, no job has it)
            line(
                "queued",
                "/DCIM/Camera01/LRV_20260116_152935_01_603.lrv",
                &lrv,
            ),
        ];
        std::fs::write(&qf, q.concat()).unwrap();
        let f = |u: &str, p: &Path| job::File::new(u.into(), p.to_path_buf());
        let (mut j, _) = Jobs::load("old".into(), jf.clone()).unwrap();
        j.add(
            vec![],
            vec![
                f("/DCIM/Camera01/VID_20260116_152935_00_603.insv", &vid),
                f("/DCIM/Camera01/IMG_20260116_174103_00_620.jpg", &img),
            ],
        );
        j.add(
            vec![],
            vec![f("/DCIM/Camera01/IMG_1.jpg", &d.join("zshrc"))],
        );
        j.save().unwrap();
        let (q, j, l, said) = kept(Some(&d), &agent).await;
        let v: Vec<(&Path, dl::St)> = q.v.iter().map(|x| (x.dst.as_path(), x.st)).collect();
        assert_eq!(
            v,
            [
                (vid.as_path(), dl::St::Queued),
                (img.as_path(), dl::St::Done)
            ]
        );
        assert_eq!(q.v[1].prog.total.load(Relaxed), 5);
        assert_eq!((j.v.len(), j.v[0].h.as_str()), (1, "old-1"));
        assert!(l.is_some());
        assert!(
            said.iter()
                .any(|s| s.contains("left out") && s.contains("8 downloads, 1 jobs")),
            "{said:?}"
        );
        drop((q, j, l));
        // an unreadable queue file: not taken over, left as it is
        #[cfg(unix)]
        if unsafe { libc::geteuid() } != 0 {
            use std::os::unix::fs::PermissionsExt;
            let t = std::fs::read(&qf).unwrap();
            std::fs::set_permissions(&qf, std::fs::Permissions::from_mode(0o000)).unwrap();
            let (q, _, l, said) = kept(Some(&d), &agent).await;
            assert!(
                q.v.is_empty() && l.is_none() && said[0].contains("stays in memory"),
                "{said:?}"
            );
            std::fs::set_permissions(&qf, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(std::fs::read(&qf).unwrap(), t);
        }
        // a queue file that is no UTF-8: moved aside
        std::fs::write(&qf, b"queued\t/DCIM/x\t\t\xff\n").unwrap();
        let (q, _, l, said) = kept(Some(&d), &agent).await;
        assert!(
            q.v.is_empty() && l.is_some() && d.join("mcp-downloads.bad").exists(),
            "{said:?}"
        );
        drop(l);
        // an unreadable jobs file: not taken over
        #[cfg(unix)]
        if unsafe { libc::geteuid() } != 0 {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&jf, std::fs::Permissions::from_mode(0o000)).unwrap();
            // no child starts while the lock is open (`remote::FORKS`): one being started holds a copy of every
            // descriptor until past its exec, the lock's too, which then stays its after `kept` let go of it
            let _f = crate::remote::no_forks();
            let (_, _, l, said) = kept(Some(&d), &agent).await;
            assert!(
                l.is_none() && said[0].contains("stays in memory"),
                "{said:?}"
            );
            let lf = d.join("mcp-downloads.lock");
            assert!(
                lock_wait(&lf, Duration::ZERO).await.unwrap().is_some(),
                "let go"
            );
            std::fs::set_permissions(&jf, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// What a later host takes of the render jobs: those into the agent folder from absolute sources, to an `.mp4`
    /// or `.jpg`; one left unfinished settled by its `.part`'s identity (its own removed, another's at the name left),
    /// a finished one as it ended; the file saved so. An unreadable renders file is not taken over.
    #[tokio::test]
    async fn renders() {
        use crate::renders::{End, GONE, tests::rjob};
        let d = std::env::temp_dir().join(format!("x5desk-mcp-renders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let agent = d.join("agent");
        std::fs::create_dir_all(&agent).unwrap();
        let rf = d.join("mcp-renders");
        let at = |n: &str| agent.join(n).display().to_string();
        let (mut r, _) = Renders::load(rf.clone()).unwrap();
        let a = agent.join("VID_20260117_141148_00_635_pano57.mp4");
        let id = media::part::create(&a).unwrap().id;
        let mut x = rjob(&at("VID_20260117_141148_00_635_pano57.mp4"));
        x.part = Some(id);
        r.add("old-1".into(), x);
        // the name another's now
        std::fs::write(media::part::of(&agent.join("b.mp4")), b"theirs").unwrap();
        let mut x = rjob(&at("b.mp4"));
        x.part = Some(id);
        r.add("old-2".into(), x);
        // left out: outside the folder, a relative source, no render's extension
        r.add("old-3".into(), rjob(&d.join("x.mp4").display().to_string()));
        let mut x = rjob(&at("c.mp4"));
        x.src = vec!["rel/VID_20260117_141148_00_635.insv".into()];
        r.add("old-4".into(), x);
        r.add("old-5".into(), rjob(&at("d.insv")));
        let mut x = rjob(&at("e.jpg"));
        x.end = Some(End::done(1, 3.0, 9, 0));
        r.add("old-6".into(), x);
        r.save().unwrap();
        let (_, j, l, said) = kept(Some(&d), &agent).await;
        let st: Vec<(&str, &str, &str)> = (j.r.v.iter())
            .map(|r| (r.h.as_str(), r.end.as_ref().unwrap()))
            .map(|(h, e)| (h, e.state.as_str(), e.err.as_str()))
            .collect();
        assert_eq!(
            st,
            [
                ("old-1", "cancelled", GONE),
                ("old-2", "cancelled", GONE),
                ("old-6", "done", "")
            ]
        );
        assert!(!media::part::of(&a).exists() && media::part::of(&agent.join("b.mp4")).exists());
        let has = |t: &str| said.iter().any(|s| s.contains(t));
        assert!(
            has("not from absolute sources") && has(": 3 render jobs"),
            "{said:?}"
        );
        assert!(has("left unfinished: 0 done, 2 cancelled"), "{said:?}");
        assert!(
            has("kept from earlier hosts: 0 jobs, 0 downloads, 3 render jobs"),
            "{said:?}"
        );
        assert_eq!((l.is_some(), j.r.file()), (true, Some(rf.as_path())));
        let (k, bad) = Renders::load(rf.clone()).unwrap();
        assert_eq!((k.v.len(), bad), (3, 0));
        assert!(k.v.iter().all(|r| r.end.is_some()), "saved settled");
        drop(l);
        // an unreadable renders file: not taken over, the jobs in memory
        #[cfg(unix)]
        if unsafe { libc::geteuid() } != 0 {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&rf, std::fs::Permissions::from_mode(0o000)).unwrap();
            let (_, j, l, said) = kept(Some(&d), &agent).await;
            assert!(
                l.is_none() && j.r.file().is_none() && said[0].contains("stays in memory"),
                "{said:?}"
            );
            std::fs::set_permissions(&rf, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A lock another holds is waited for up to the wait, and taken once let go; owner-only, its dir too.
    #[tokio::test]
    async fn handover() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("state").join("mcp-downloads.lock");
        let a = lock_wait(&p, Duration::ZERO).await.unwrap().unwrap();
        let t = Instant::now();
        assert!(
            lock_wait(&p, Duration::from_millis(300))
                .await
                .unwrap()
                .is_none()
        );
        assert!(t.elapsed() >= Duration::from_millis(300));
        let w = tokio::spawn({
            let p = p.clone();
            async move { lock_wait(&p, Duration::from_secs(5)).await }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!w.is_finished());
        drop(a);
        assert!(w.await.unwrap().unwrap().is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((m(&p), m(p.parent().unwrap())), (0o600, 0o700));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A report of the session just gone, come after the connection's report moved `tsid` on (a battery's capture
    /// stop, then the shutdown), still ends this host's recording with the camera's reason, and is not taken as the
    /// camera's now; one of an older session is not applied.
    #[tokio::test(flavor = "multi_thread")]
    async fn late_report() {
        let h = Host::new(Opts {
            sim: Some(crate::sim::Opts {
                rate: 50_000_000,
                size: 1000,
                dir: None,
                share: false,
            }),
            tiers: Some(Source::Fixed(Tiers::parse("read").unwrap())),
            ..Default::default()
        })
        .await
        .unwrap();
        // the host's threads gone (the capture thread within 100 ms): only this test touches the state
        h.shutdown().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        use pb::CaptureState as C;
        let st = |c: C, note: Option<&str>| capture::St {
            on: true,
            mode: Some("VIDEO_NORMAL".into()),
            vals: Some("VIDEO_NORMAL".into()),
            cap: c as i32,
            note: note.map(|n| (n.to_string(), true)),
            ..Default::default()
        };
        let rec = Rec {
            serial: None,
            n: 3,
            sent: true,
            seen: true,
            mode: "VIDEO_NORMAL".into(),
            at: Instant::now(),
            secs: None,
            until: None,
            due: false,
            stop: None,
            sent_at: Some(Instant::now()),
        };
        let set = |rec: &Rec| {
            let mut s = h.sh.st.lock().unwrap();
            (s.cap, s.csid, s.judged) = (st(C::Recording, None), 7, 7);
            // the connection's report: the session gone
            (s.tsid, s.rec, s.ended) = (8, Some(rec.clone()), None);
        };
        set(&rec);
        let stop = "capture stopped: LowBattery";
        h.sh.apply_cap(6, st(C::Idle, Some(stop)));
        assert!(
            h.with(|s| s.rec.is_some() && s.csid == 7),
            "an older session's"
        );
        h.sh.apply_cap(7, st(C::Idle, Some(stop)));
        h.with(|s| {
            assert!(s.rec.is_none() && !capturing(s));
            assert_eq!(s.ended, Some((3, Err(stop.to_string()))));
        });
        // nor taken as the camera's now
        set(&rec);
        h.sh.apply_cap(7, st(C::Recording, None));
        assert!(h.with(|s| s.rec.is_some() && s.csid == 7 && !capturing(s)));
    }

    /// A timed recording the camera has not shown capturing: x5desk's window's view of it (Quit when done's wait) runs
    /// out at most `LATE` and its seconds after its start's answer (else its ask), also with no camera to say more,
    /// while agents' `stops_in_s` (`Rec::left`) keeps all its seconds; one begun counts to its stop; untimed, none.
    #[tokio::test(flavor = "multi_thread")]
    async fn recording_bound() {
        let h = Host::new(Opts {
            sim: Some(crate::sim::Opts {
                rate: 50_000_000,
                size: 1000,
                dir: None,
                share: false,
            }),
            tiers: Some(Source::Fixed(Tiers::parse("read").unwrap())),
            ..Default::default()
        })
        .await
        .unwrap();
        // the host's threads gone: only this test touches the state
        h.shutdown().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let ago = |s: u64| Instant::now().checked_sub(Duration::from_secs(s)).unwrap();
        let rec = |sent_at: Option<Instant>, until: Option<Instant>| Rec {
            serial: None,
            n: 1,
            sent: sent_at.is_some(),
            seen: until.is_some(),
            mode: "VIDEO_NORMAL".into(),
            at: ago(80),
            secs: Some(60.0),
            until,
            due: false,
            stop: None,
            sent_at,
        };
        let shown = |r: Rec| {
            h.sh.st.lock().unwrap().rec = Some(r);
            h.recording()
                .unwrap()
                .until
                .map(|d| d.as_secs_f64().round())
        };
        assert_eq!(
            shown(rec(Some(Instant::now()), None)),
            Some(60.0),
            "answered now"
        );
        // answered 30 s ago, the camera gone since: LATE + 60 - 30
        let r = rec(Some(ago(30)), None);
        assert_eq!(
            r.left(),
            Some(Duration::from_secs(60)),
            "agents' stops_in_s"
        );
        assert_eq!(shown(r), Some(40.0));
        assert_eq!(shown(rec(Some(ago(71)), None)), Some(0.0), "run out");
        assert_eq!(shown(rec(None, None)), Some(0.0), "no answer: from its ask");
        let soon = Instant::now() + Duration::from_secs(20);
        assert_eq!(shown(rec(Some(ago(71)), Some(soon))), Some(20.0), "begun");
        let mut r = rec(Some(ago(71)), None);
        r.secs = None;
        assert_eq!(shown(r), None, "untimed");
    }

    /// A delete running keeps the camera from the idle release (its Disconnect would stop the delete after the pass
    /// running); once it ended, the camera goes.
    #[tokio::test(flavor = "multi_thread")]
    async fn idle_delete() {
        let h = Host::new(Opts {
            sim: Some(crate::sim::Opts {
                rate: 50_000_000,
                size: 1000,
                dir: None,
                share: false,
            }),
            tiers: Some(Source::Fixed(Tiers::parse("read").unwrap())),
            idle: Duration::from_millis(300),
            ..Default::default()
        })
        .await
        .unwrap();
        let on = || h.with(|s| s.info.conn == Link::On);
        let until = async |want: bool| {
            let end = Instant::now() + Duration::from_secs(5);
            while on() != want && Instant::now() < end {
                tokio::time::sleep(Duration::from_millis(20)).await
            }
            on() == want
        };
        h.sh.st.lock().unwrap().deleting = Some(0);
        h.sh.cmd(Cmd::Connect { clock: false });
        assert!(until(true).await, "connected");
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert!(on(), "kept while the delete runs");
        h.sh.st.lock().unwrap().deleting = None;
        assert!(until(false).await, "released once it ended");
        h.shutdown().await;
    }

    /// A queued import whose card went does not keep the camera; one that can start, a camera download or a running
    /// one does.
    #[test]
    fn busy() {
        let d = std::env::temp_dir().join(format!("x5desk-mcp-busy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("card.insv");
        std::fs::write(&src, b"x").unwrap();
        let mut q = dl::Queue::default();
        assert!(!super::busy(&q));
        q.add(
            &format!("file://{}", d.join("gone.insv").display()),
            d.join("a"),
        );
        assert!(!super::busy(&q), "its card went: it never starts");
        for st in [dl::St::Paused, dl::St::Done, dl::St::Failed] {
            q.v[0].st = st;
            assert!(!super::busy(&q), "{st:?}");
        }
        q.v[0].st = dl::St::Running;
        assert!(super::busy(&q), "running");
        q.v[0].st = dl::St::Queued;
        q.add(&format!("file://{}", src.display()), d.join("b"));
        assert!(super::busy(&q), "an import that can start");
        q.v.pop();
        assert!(!super::busy(&q));
        q.add(
            "/DCIM/Camera01/VID_20260116_152935_00_603.insv",
            d.join("c"),
        );
        assert!(super::busy(&q), "a camera download");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

//! Copyright 2026 Andreas Monitzer. Licensed under the GNU General Public License, version 2 or (at your option) any
//! later version (`LICENSE` beside `Cargo.toml`), unlike the rest of x5desk: it runs inside OBS and links libobs.
//!
//! OBS source plugin (PLAN.md §3.1): "X5 Camera (X5Desk)" shows one source of the running app (360, reframed,
//! lens, …), imported without a copy from the buffers the app exports, plus its audio. The protocol is crate live's
//! `obs.rs` with its transport (`obs_unix.rs` on Linux, `obs_mach.rs` on macOS, `obs_win.rs` on Windows), compiled
//! into this library.
//!
//! Per OBS source a receive thread runs the protocol client. It queues each frame (at most [`QUEUE`]; a full queue
//! drops its oldest) and passes audio with its timestamps to `obs_source_output_audio`. Each OBS tick (`video_tick`)
//! lets `video_render` (graphics thread) take one queued frame: with the app's frame clock in phase with OBS's, frames
//! often arrive two per tick and one per tick later, and showing only the newest dropped about 15 %. `video_render`
//! imports each buffer once (cached per buffer index and buffer identity). A hidden source (`hide`) selects no source,
//! so the app stops rendering it; `show` selects it again. Sends never block (a stalled app must not hang OBS's source
//! destroy, which joins the thread): what doesn't go through is retried.
//!
//! Linux: frames are DMA-BUFs over a Unix socket, identified by inode. The receive thread waits for each frame's
//! sync_file on the CPU (so OBS's render thread never stalls on the app's GPU work and keeps drawing the previous frame
//! meanwhile). When `video_render` moves on to a newer frame it fences its draws of the old one: `gs_sync_create`
//! exported into a point of a DRM timeline syncobj. The receive thread sends `done` once that point signalled, so the
//! app only rewrites a buffer after OBS's GPU finished reading it. Without OBS sync support it flushes GL instead and
//! answers right away; the app's `acquire` then waits for OBS's read fences on the DMA-BUF.
//!
//! macOS: frames are BGRA IOSurfaces whose Mach ports come with them, identified by surface ID, and already written:
//! the app sends a frame only once its GPU work is done, so nothing waits. When `video_render` moves on to a newer
//! frame on OpenGL, it fences its draws of the old one (glFenceSync, looked up in OpenGL.framework: [`mac::Gl`]), and
//! `video_tick` reads that fence without waiting: the old frame's `done` goes once it signalled (under load OBS's GPU
//! runs more than a tick behind). On Metal no fence reaches OBS's command buffers: `done` goes [`LAG`] OBS ticks after
//! the replacement (the app's HOLD, 5 on macOS, covers the queue, the frame shown and those two). It draws with OBS's
//! default effect (the RECT one on OpenGL, whose IOSurface textures are rectangle textures).
//!
//! Windows: as on macOS, with shared D3D11 textures, identified by their share handle and the number that comes with
//! it. The fence is a D3D11 event query ([`win::Fences`]); where none can be made `done` goes by ticks. A texture opens
//! only on the GPU it was made on: with OBS on another one (or not on Direct3D 11) every frame goes back at once, and
//! the source's properties and the log say why ([`win::Card`]).
//!
//! Once OBS shuts down no audio goes to it ([`DOWN`]).
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

#[cfg(target_os = "linux")]
mod drm;
mod ffi;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(all(target_os = "macos", debug_assertions))]
mod probe;
#[allow(dead_code, unused_imports)]
#[path = "../../live/src/obs.rs"]
mod proto;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod win;

use ffi::*;
#[cfg(target_os = "macos")]
use mac as os;
use proto::{Client, Format, Frame, Msg};
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, OwnedFd};
#[cfg(not(target_os = "linux"))]
use std::sync::atomic::Ordering::{Acquire, Release};
use std::{
    collections::VecDeque,
    ffi::{CStr, CString, c_char, c_int, c_void},
    mem,
    path::PathBuf,
    ptr,
    sync::{
        Arc, Mutex, PoisonError, RwLock, RwLockReadGuard,
        atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
#[cfg(windows)]
use win as os;

#[cfg(target_os = "linux")]
const AB24: u32 = proto::fourcc(*b"AB24");
const AR24: u32 = proto::fourcc(*b"AR24");
#[cfg(target_os = "linux")]
const NV12: u32 = proto::fourcc(*b"NV12");
#[cfg(target_os = "linux")]
const R8: u32 = proto::fourcc(*b"R8  ");
#[cfg(target_os = "linux")]
const GR88: u32 = proto::fourcc(*b"GR88");
#[cfg(target_os = "linux")]
const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;
/// Buffer indices the import cache takes.
const BUFS: u32 = 64;
/// Frames received and not yet shown.
const QUEUE: usize = 2;
/// macOS and Windows: a `rel` point FENCED | n waits for OBS's fence n ([`Gfx::hold`]); `video_tick` sets it to 0
/// once that signalled. Above any tick.
#[cfg(not(target_os = "linux"))]
const FENCED: u64 = 1 << 63;
/// Without a fence (Metal, or one that failed): the OBS ticks from a frame's replacement to its `done`. The
/// tick after (its last draws were committed at the end of the tick before) proved too soon under load on OpenGL,
/// where a fence could tell.
#[cfg(not(target_os = "linux"))]
const LAG: u64 = 2;
// the queue, the frame shown and those awaiting their release must fit in what the app lets a client hold
#[cfg(not(target_os = "linux"))]
const _: () = assert!(QUEUE + 1 + LAG as usize <= proto::HOLD);

/// NV12 from two textures: luma `image` (R8), chroma `chroma` (GR88, half size); rows of the YUV → RGB matrix as
/// `dot(row.xyz, yuv) + row.w`.
#[cfg(target_os = "linux")]
const EFFECT: &CStr = c"
uniform float4x4 ViewProj;
uniform texture2d image;
uniform texture2d chroma;
uniform float4 yuv_r;
uniform float4 yuv_g;
uniform float4 yuv_b;

sampler_state smp {
	Filter   = Linear;
	AddressU = Clamp;
	AddressV = Clamp;
};

struct V {
	float4 pos : POSITION;
	float2 uv  : TEXCOORD0;
};

V vs(V v)
{
	V o;
	o.pos = mul(float4(v.pos.xyz, 1.0), ViewProj);
	o.uv = v.uv;
	return o;
}

float4 ps(V v) : TARGET
{
	float3 c = float3(image.Sample(smp, v.uv).r, chroma.Sample(smp, v.uv).rg);
	return float4(saturate(float3(dot(yuv_r.xyz, c) + yuv_r.w, dot(yuv_g.xyz, c) + yuv_g.w,
		dot(yuv_b.xyz, c) + yuv_b.w)), 1.0);
}

technique Draw
{
	pass
	{
		vertex_shader = vs(v);
		pixel_shader  = ps(v);
	}
}
";

/// What [`log`] logged, in tests: the receive thread then calls no libobs function.
#[cfg(test)]
static LOG: Mutex<Vec<(c_int, String)>> = Mutex::new(vec![]);
/// The audio the receive thread passed on, in tests: (timestamp, frames, rate, channels).
#[cfg(test)]
static AUDIO: Mutex<Vec<(u64, u32, u32, u32)>> = Mutex::new(vec![]);

/// Set once OBS shuts down. `obs_shutdown` (libobs's obs.c, every OS) frees the source types first
/// (`free_type_data`: [`down`]), then closes its audio output, and destroys the sources still alive only after its
/// modules (on SIGTERM on macOS it removed none): audio passed on after that close faults in libobs
/// (`copy_audio_data`). Receive threads pass audio under its read lock ([`gate`]).
static DOWN: RwLock<bool> = RwLock::new(false);

/// `free_type_data`, OBS shutting down: no audio goes to it once this returns ([`DOWN`]).
unsafe extern "C" fn down(_: *mut c_void) {
    *DOWN.write().unwrap_or_else(PoisonError::into_inner) = true;
}

/// Some while audio may go to OBS, held through the call: until it shuts down ([`DOWN`]).
fn gate() -> Option<RwLockReadGuard<'static, bool>> {
    DOWN.read().ok().filter(|d| !**d)
}

/// `obs_source_output_audio`, or in tests a push to [`AUDIO`].
unsafe fn output_audio(src: *mut obs_source_t, a: &Audio) {
    #[cfg(not(test))]
    unsafe {
        obs_source_output_audio(src, a)
    };
    #[cfg(test)]
    {
        let _ = src;
        let a = (a.timestamp, a.frames, a.samples_per_sec, a.speakers as u32);
        AUDIO.lock().unwrap().push(a);
    }
}

fn log(level: c_int, m: &str) {
    #[cfg(test)]
    LOG.lock().unwrap().push((level, m.into()));
    #[cfg(not(test))]
    if let Ok(m) = CString::new(format!("[X5Desk] {m}")) {
        unsafe { blog(level, c"%s".as_ptr(), m.as_ptr()) };
    }
}

/// Rows of the YUV → RGB matrix for a `Format::color` ([`proto::BT601`] or else BT.709, | [`proto::FULL`]) on
/// normalised texels.
#[cfg(target_os = "linux")]
fn yuv(color: u32) -> [Vec4; 3] {
    let (kr, kb) = match color & 0xff {
        proto::BT601 => (0.299, 0.114),
        _ => (0.2126, 0.0722),
    };
    let kg = 1. - kr - kb;
    let (ys, yo, cs) = match color & proto::FULL {
        0 => (255. / 219., 16. / 255., 255. / 224.),
        _ => (1., 0., 1.),
    };
    let co = 128. / 255.;
    let row = |u: f32, v: f32| Vec4([ys, u * cs, v * cs, -yo * ys - (u + v) * cs * co]);
    [
        row(0., 2. * (1. - kr)),
        row(-2. * kb * (1. - kb) / kg, -2. * kr * (1. - kr) / kg),
        row(2. * (1. - kb), 0.),
    ]
}

/// A frame from the receive thread, not yet drawn.
struct New {
    f: Frame,
    #[cfg(target_os = "linux")]
    fds: [Option<OwnedFd>; 4],
    #[cfg(not(target_os = "linux"))]
    surf: os::Surf,
    /// the buffer's identity: Linux the DMA-BUF's inode, macOS the IOSurface ID, Windows the share handle
    ino: u64,
    epoch: u64,
}

#[derive(Default)]
struct St {
    /// settings: socket path ("" = the default) and source name ("" = the first)
    socket: String,
    want: String,
    rev: u64,
    /// from the receive thread
    up: bool,
    err: String,
    list: Vec<(u32, String)>,
    id: u32,
    fmt: Option<Format>,
    /// why OBS can't show the source's frames ([`Sh::refuses`])
    #[cfg(windows)]
    why: Option<String>,
    /// shown in some view: only then does it select a source
    shown: bool,
    /// bumps when the selection or the connection changes: frames of an older epoch are gone, without `done`
    epoch: u64,
    q: VecDeque<New>,
    /// (buf, epoch, point): `done` once the point signalled (Linux: the syncobj's; else FENCED | n until OBS's fence
    /// n signalled, else the first tick at which `done` may go); point 0 right away
    rel: VecDeque<(u32, u64, u64)>,
    /// stats: frames dropped from a full queue, frames whose sync_file was pending on arrival (Linux), `done`s held
    /// back by a pending point
    superseded: u32,
    waited: u32,
    deferred: u32,
    /// debug builds with the release probe on (macOS): (buf, epoch, OBS tick) of each `done` sent ([`probe`])
    #[cfg(all(target_os = "macos", debug_assertions))]
    sent: Option<Vec<(u32, u64, u64)>>,
}

impl St {
    fn reset(&mut self) {
        self.epoch += 1;
        self.q.clear();
        self.rel.clear();
    }

    /// `buf` of epoch `ep` was replaced on screen: its `done` goes at point `due` ([`Gfx::hold`]).
    #[cfg(not(target_os = "linux"))]
    fn supersede(&mut self, buf: u32, ep: u64, due: u64) {
        self.rel.push_back((buf, ep, due));
    }

    /// OBS's fence `n` signalled: its frame's `done` goes at point `due` (0: now).
    #[cfg(not(target_os = "linux"))]
    fn signalled(&mut self, n: u64, due: u64) {
        if let Some(r) = self.rel.iter_mut().find(|r| r.2 == FENCED | n) {
            r.2 = due;
        }
    }
}

/// The `rel` point of a frame replaced at OBS tick `tick` when no fence tells: [`LAG`] ticks on.
#[cfg(not(target_os = "linux"))]
fn lagged(tick: u64) -> u64 {
    tick + LAG
}

/// The base effect that draws a surface's texture on device type `dev`: OpenGL imports an IOSurface as a rectangle
/// texture (gs_draw_sprite then takes pixel UVs), and OBS loads the RECT effect on OpenGL only.
#[cfg(not(target_os = "linux"))]
fn base_effect(dev: c_int) -> c_int {
    match dev {
        GS_DEVICE_OPENGL => OBS_EFFECT_DEFAULT_RECT,
        _ => OBS_EFFECT_DEFAULT,
    }
}

/// Shared by an OBS source and its receive thread.
struct Sh {
    st: Mutex<St>,
    quit: AtomicBool,
    /// w << 32 | h
    size: AtomicU64,
    /// OBS ticks so far
    tick: AtomicU64,
    src: *mut obs_source_t,
    /// what OBS imports besides LINEAR: (fourcc, modifiers); Linux's only
    fmts: Vec<(u32, Vec<u64>)>,
    #[cfg(target_os = "linux")]
    obj: Option<drm::Obj>,
    /// macOS and Windows: [`Gfx::pending`], set under `Gfx` in the graphics context: `video_tick` reads it before it
    /// enters that context, so it never locks `Gfx` outside it (a screenshot's render holds the context and waits for
    /// `Gfx`)
    #[cfg(not(target_os = "linux"))]
    pend: AtomicBool,
    /// the GPU OBS draws on
    #[cfg(windows)]
    card: win::Card,
}

#[cfg(windows)]
impl Sh {
    /// Whether OBS can't show frame `f`, on another GPU than its own; the reason goes to the properties and, once per
    /// change, to the log.
    fn refuses(&self, f: &Frame) -> bool {
        let id = proto::luid(f);
        let no = self.card.refuses(id);
        let mut st = self.st.lock().unwrap();
        if no != st.why.is_some() {
            st.why = no.then(|| self.card.why(id));
            if let Some(w) = &st.why {
                log(LOG_WARNING, w);
            }
        }
        no
    }
}

// `src` outlives the thread (destroy joins it first) and obs_source_output_audio is thread-safe
unsafe impl Send for Sh {}
unsafe impl Sync for Sh {}

struct Tex {
    /// the buffer's identity (`New::ino`) and the frame's layout (ts, buf and sync zeroed)
    key: (u64, Frame),
    /// NV12: luma, chroma; else the RGBA texture and null
    t: [*mut gs_texture_t; 2],
    /// the texture's surface: OBS's OpenGL import does not retain it; released after the texture (field drop order)
    #[cfg(target_os = "macos")]
    #[allow(dead_code)]
    surf: mac::Surf,
}

// dropped in the graphics context only
impl Drop for Tex {
    fn drop(&mut self) {
        self.t
            .into_iter()
            .filter(|t| !t.is_null())
            .for_each(|t| unsafe { gs_texture_destroy(t) });
    }
}

struct Cur {
    buf: u32,
    ts: u64,
    drawn: bool,
}

/// Graphics-thread state.
struct Gfx {
    /// imports of the buffers of epoch `ep`
    cache: Vec<Option<Tex>>,
    ep: u64,
    cur: Option<Cur>,
    #[cfg(target_os = "linux")]
    eff: *mut gs_effect_t,
    #[cfg(target_os = "linux")]
    sync: bool,
    #[cfg(target_os = "linux")]
    point: u64,
    /// `gs_get_device_type`, and whether the missing base effect was logged
    #[cfg(not(target_os = "linux"))]
    dev: c_int,
    #[cfg(not(target_os = "linux"))]
    warned: bool,
    /// OpenGL's or Direct3D's fences, and those of replaced frames, oldest first: (number, fence); the last number;
    /// whether a fence that couldn't be made, and one that failed, was logged
    #[cfg(not(target_os = "linux"))]
    fen: Option<os::Fences>,
    #[cfg(not(target_os = "linux"))]
    fences: VecDeque<(u64, os::Fence)>,
    #[cfg(not(target_os = "linux"))]
    seq: u64,
    #[cfg(not(target_os = "linux"))]
    fwarn: [bool; 2],
    /// debug builds: the release probe (OpenGL, `X5_OBS_PROBE=1`)
    #[cfg(all(target_os = "macos", debug_assertions))]
    probe: Option<probe::Probe>,
    failed: bool,
    /// the tick whose frame it took
    tick: u64,
    /// stats since `t0`: frames shown, latency sum and max (ns), ticks that found the queue empty
    t0: u64,
    shown: u32,
    lat: (u64, u64),
    starved: u32,
}

struct Src {
    sh: Arc<Sh>,
    th: Option<JoinHandle<()>>,
    gfx: Mutex<Gfx>,
}

fn pick(list: &[(u32, String)], want: &str) -> u32 {
    list.iter()
        .find(|s| want.is_empty() || s.1 == want)
        .map_or(0, |s| s.0)
}

#[cfg(target_os = "linux")]
fn readable(fd: &OwnedFd, ms: i32) -> bool {
    let mut p = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut p, 1, ms) == 1 }
}

#[cfg(target_os = "linux")]
fn ino(fd: &OwnedFd) -> Option<u64> {
    let mut s: libc::stat = unsafe { mem::zeroed() };
    (unsafe { libc::fstat(fd.as_raw_fd(), &mut s) } == 0).then_some(s.st_ino)
}

/// The receive thread.
fn run(sh: &Sh) {
    let fmts: Vec<(u32, &[u64])> = sh.fmts.iter().map(|(f, m)| (*f, &m[..])).collect();
    let (mut cl, mut rev, mut id, mut retry) = (None::<Client>, u64::MAX, 0, Instant::now());
    let (mut path, mut want, mut on) = (PathBuf::new(), String::new(), false);
    // (src, buf) to hand back, in order; what a full socket refused stays for the next round
    let mut done: Vec<(u32, u32)> = Vec::with_capacity(8);
    let mut held = 0;
    // whether this connection logged a dropped frame
    #[cfg(not(target_os = "linux"))]
    let mut dropped = false;
    while !sh.quit.load(Relaxed) {
        let (busy, sel) = {
            let mut st = sh.st.lock().unwrap();
            if st.rev != rev {
                rev = st.rev;
                want.clone_from(&st.want);
                on = st.shown;
                let p = match st.socket.as_str() {
                    "" => proto::path().unwrap_or_default(),
                    s => s.into(),
                };
                if p != path {
                    (path, retry) = (p, Instant::now());
                    if cl.take().is_some() {
                        (st.up, st.id, id) = (false, 0, 0);
                        st.reset();
                        done.clear();
                    }
                }
            }
            let w = if on { pick(&st.list, &want) } else { 0 };
            (!st.rel.is_empty() || !done.is_empty(), w)
        };
        let Some(c) = cl.as_mut() else {
            if Instant::now() < retry {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            let r = Client::connect(&path, 0, &fmts);
            let mut st = sh.st.lock().unwrap();
            match r {
                Ok(c) => {
                    log(LOG_INFO, &format!("connected to {}", path.display()));
                    (cl, id, st.up, st.err) = (Some(c), 0, true, String::new());
                    #[cfg(not(target_os = "linux"))]
                    {
                        dropped = false;
                    }
                }
                Err(e) => {
                    use std::io::ErrorKind::{ConnectionRefused, NotFound};
                    let e = match e.kind() {
                        // nobody serves it: X5Desk only does while it is live
                        NotFound | ConnectionRefused => format!(
                            "X5Desk isn't live: in its Stream place switch on OBS source and press Go live ({})",
                            path.display()
                        ),
                        _ => format!("{}: {e}", path.display()),
                    };
                    if st.err != e {
                        log(LOG_INFO, &format!("waiting for X5Desk: {e}"));
                        st.err = e;
                    }
                    retry = Instant::now() + Duration::from_millis(500);
                }
            }
            continue;
        };
        let mut lost = false;
        // socket calls wait until the message (which borrows the client) is gone
        match c.recv(Some(Duration::from_millis(if busy { 2 } else { 100 }))) {
            Ok(Msg::Hello(v)) => sh.st.lock().unwrap().list = v,
            Ok(Msg::Format(s, f)) if s == id => {
                sh.size.store((f.w as u64) << 32 | f.h as u64, Relaxed);
                sh.st.lock().unwrap().fmt = Some(f);
            }
            #[cfg(target_os = "linux")]
            Ok(Msg::Frame {
                src,
                f,
                planes,
                sync,
            }) if src == id => {
                // the app's writes, before OBS may sample it
                let w = sync.as_ref().is_some_and(|s| !readable(s, 0));
                let ok = !w || sync.as_ref().is_some_and(|s| readable(s, 1000));
                match planes[0].as_ref().and_then(ino).filter(|_| ok) {
                    Some(ino) => {
                        sh.size.store((f.w as u64) << 32 | f.h as u64, Relaxed);
                        let mut st = sh.st.lock().unwrap();
                        st.waited += w as u32;
                        let epoch = st.epoch;
                        st.q.push_back(New {
                            f,
                            fds: planes,
                            ino,
                            epoch,
                        });
                        if st.q.len() > QUEUE {
                            let o = st.q.pop_front().unwrap();
                            done.push((id, o.f.buf));
                            st.superseded += 1;
                        }
                    }
                    None => {
                        log(
                            LOG_WARNING,
                            "dropped a frame: no plane or its sync_file timed out",
                        );
                        done.push((id, f.buf));
                    }
                }
            }
            #[cfg(windows)]
            Ok(Msg::Frame { src, f, .. }) if src == id && sh.refuses(&f) => done.push((id, f.buf)),
            #[cfg(not(target_os = "linux"))]
            Ok(Msg::Frame { src, f, planes, .. }) if src == id => {
                // macOS: the port rights in `planes` are deallocated when it drops, at the end of this arm; the surface
                // holds its own reference
                match os::Surf::of(&f, &planes) {
                    Some(surf) => {
                        sh.size.store((f.w as u64) << 32 | f.h as u64, Relaxed);
                        let mut st = sh.st.lock().unwrap();
                        let epoch = st.epoch;
                        let ino = surf.id();
                        st.q.push_back(New {
                            f,
                            surf,
                            ino,
                            epoch,
                        });
                        if st.q.len() > QUEUE {
                            let o = st.q.pop_front().unwrap();
                            done.push((id, o.f.buf));
                            st.superseded += 1;
                        }
                    }
                    None => {
                        if !mem::replace(&mut dropped, true) {
                            log(
                                LOG_WARNING,
                                &format!("dropped a frame: not {} of the announced size", os::KIND),
                            );
                        }
                        done.push((id, f.buf));
                    }
                }
            }
            Ok(Msg::Audio {
                src,
                ts,
                rate,
                ch,
                pcm,
            }) if src == id && matches!(ch, 1..=6 | 8) => {
                let mut data = [ptr::null(); 8];
                data[0] = pcm.as_ptr().cast();
                let a = Audio {
                    data,
                    frames: (pcm.len() / ch as usize) as u32,
                    speakers: ch as c_int,
                    format: AUDIO_FORMAT_FLOAT,
                    samples_per_sec: rate,
                    timestamp: ts,
                };
                if let Some(_g) = gate() {
                    unsafe { output_audio(sh.src, &a) };
                }
            }
            Ok(Msg::Bye(0)) => lost = true,
            Ok(Msg::Bye(s)) if s == id => {
                // it selects again once the source comes back in a hello
                id = 0;
                let mut st = sh.st.lock().unwrap();
                (st.id, st.fmt) = (0, None);
                st.list.retain(|x| x.0 != s);
                st.reset();
                done.clear();
            }
            Ok(_) => {}
            Err(e) => lost = e.kind() != std::io::ErrorKind::TimedOut,
        }
        // for the release probe: the tick when the points were read (under `st`, so after the `video_tick` that set any
        // of them to 0), no later than the sends
        #[cfg(all(target_os = "macos", debug_assertions))]
        let at;
        {
            let mut st = sh.st.lock().unwrap();
            #[cfg(all(target_os = "macos", debug_assertions))]
            {
                at = sh.tick.load(Relaxed);
            }
            let ep = st.epoch;
            while let Some(&(b, e, p)) = st.rel.front() {
                #[cfg(target_os = "linux")]
                let wait = e == ep && p != 0 && sh.obj.as_ref().is_some_and(|o| !o.signaled(p));
                #[cfg(not(target_os = "linux"))]
                let wait = e == ep && p != 0 && sh.tick.load(Relaxed) < p;
                if wait {
                    st.deferred += (p != held) as u32;
                    held = p;
                    break;
                }
                st.rel.pop_front();
                if e == ep {
                    done.push((id, b));
                }
            }
        }
        let mut k = 0;
        for &(s, b) in &done {
            match c.done(s, b) {
                Ok(()) => k += 1,
                Err(e) => {
                    lost |= e.kind() != std::io::ErrorKind::WouldBlock;
                    break;
                }
            }
        }
        #[cfg(all(target_os = "macos", debug_assertions))]
        if k > 0 {
            let mut st = sh.st.lock().unwrap();
            let ep = st.epoch;
            if let Some(v) = st.sent.as_mut() {
                v.extend(done[..k].iter().map(|&(_, b)| (b, ep, at)));
            }
        }
        done.drain(..k);
        if sel != id && !lost {
            match c.select(sel) {
                Ok(()) => {
                    id = sel;
                    done.clear();
                    let mut st = sh.st.lock().unwrap();
                    (st.id, st.fmt) = (sel, None);
                    st.reset();
                }
                Err(e) => lost = e.kind() != std::io::ErrorKind::WouldBlock,
            }
        }
        if lost {
            log(LOG_INFO, "X5Desk closed the connection");
            (cl, id, retry) = (None, 0, Instant::now() + Duration::from_millis(500));
            done.clear();
            let mut st = sh.st.lock().unwrap();
            (st.up, st.id, st.fmt) = (false, 0, None);
            st.reset();
        }
    }
}

impl Gfx {
    /// Fences every draw so far; returns its syncobj point, or 0 after a flush (implicit sync).
    #[cfg(target_os = "linux")]
    unsafe fn fence(&mut self, sh: &Sh) -> u64 {
        if let Some(o) = sh.obj.as_ref().filter(|_| self.sync) {
            self.point += 1;
            unsafe {
                let s = gs_sync_create();
                let ok = !s.is_null()
                    && gs_sync_export_syncobj_timeline_point(s, o.fd.as_raw_fd(), self.point);
                if !s.is_null() {
                    gs_sync_destroy(s);
                }
                if ok {
                    return self.point;
                }
            }
            self.sync = false;
            log(
                LOG_WARNING,
                "fence export failed, falling back to implicit sync",
            );
        }
        unsafe { gs_flush() };
        0
    }

    /// Whether `video_tick` has fences to read (the release probe's too).
    #[cfg(not(target_os = "linux"))]
    fn pending(&self) -> bool {
        #[cfg(all(target_os = "macos", debug_assertions))]
        let probe = self.probe.as_ref().is_some_and(|p| p.pending());
        #[cfg(not(all(target_os = "macos", debug_assertions)))]
        let probe = false;
        !self.fences.is_empty() || probe
    }

    /// At a supersede in OBS's graphics context: the `rel` point of the replaced frame. OpenGL and Direct3D: a fence
    /// behind every command so far (its last draws among them), FENCED | its number ([`Gfx::poll`]). Metal, or no
    /// fence made: [`LAG`] ticks on.
    #[cfg(not(target_os = "linux"))]
    unsafe fn hold(&mut self, tick: u64) -> u64 {
        if let Some(x) = self.fen {
            if let Some(f) = unsafe { x.put() } {
                self.seq += 1;
                self.fences.push_back((self.seq, f));
                return FENCED | self.seq;
            }
            if !mem::replace(&mut self.fwarn[0], true) {
                log(
                    LOG_WARNING,
                    &format!("no {} made: replaced frames go back by ticks", os::FENCE),
                );
            }
        }
        lagged(tick)
    }

    /// At OBS tick `tick` in its graphics context: the fences that signalled (in order: none before an
    /// unsignalled one) let their frames' `done`s go; one that failed, [`LAG`] ticks on.
    #[cfg(not(target_os = "linux"))]
    unsafe fn poll(&mut self, st: &mut St, tick: u64) {
        let Some(x) = self.fen else {
            return;
        };
        while let Some(ok) = (self.fences.front()).and_then(|f| unsafe { x.read(&f.1) }) {
            let failed = !ok;
            if failed && !mem::replace(&mut self.fwarn[1], true) {
                log(
                    LOG_WARNING,
                    &format!("{} failed: its frame goes back by ticks", os::FENCE),
                );
            }
            if let Some((n, f)) = self.fences.pop_front() {
                unsafe { x.delete(f) };
                st.signalled(n, if failed { lagged(tick) } else { 0 });
            }
        }
    }

    /// Imports `n` into the cache unless its buffer is there already.
    unsafe fn import(&mut self, n: &New) -> bool {
        let (f, i) = (&n.f, n.f.buf as usize);
        if n.f.buf >= BUFS {
            return false;
        }
        let key = (
            n.ino,
            Frame {
                ts: 0,
                buf: 0,
                sync: 0,
                ..*f
            },
        );
        if self.cache.len() <= i {
            self.cache.resize_with(i + 1, || None);
        }
        if self.cache[i].as_ref().is_some_and(|t| t.key == key) {
            return true;
        }
        self.cache[i] = None;
        #[cfg(target_os = "linux")]
        let fds = n
            .fds
            .each_ref()
            .map(|f| f.as_ref().map_or(-1, |f| f.as_raw_fd()));
        #[cfg(target_os = "linux")]
        let m = [f.modifier; 4];
        #[cfg(target_os = "linux")]
        let t = unsafe {
            match (f.fourcc, f.planes) {
                (NV12, 2) => [
                    gs_texture_create_from_dmabuf(
                        f.w,
                        f.h,
                        R8,
                        GS_R8,
                        1,
                        &fds[0],
                        &f.stride[0],
                        &f.off[0],
                        &m[0],
                    ),
                    gs_texture_create_from_dmabuf(
                        f.w.div_ceil(2),
                        f.h.div_ceil(2),
                        GR88,
                        GS_R8G8,
                        1,
                        &fds[1],
                        &f.stride[1],
                        &f.off[1],
                        &m[1],
                    ),
                ],
                (AB24 | AR24, 1..=4) => [
                    gs_texture_create_from_dmabuf(
                        f.w,
                        f.h,
                        f.fourcc,
                        if f.fourcc == AB24 { GS_RGBA } else { GS_BGRA },
                        f.planes,
                        fds.as_ptr(),
                        f.stride.as_ptr(),
                        f.off.as_ptr(),
                        m.as_ptr(),
                    ),
                    ptr::null_mut(),
                ],
                _ => [ptr::null_mut(); 2],
            }
        };
        #[cfg(target_os = "macos")]
        let t = [
            unsafe { gs_texture_create_from_iosurface(n.surf.raw()) },
            ptr::null_mut(),
        ];
        #[cfg(windows)]
        let t = [unsafe { win::open(n.surf, f) }, ptr::null_mut()];
        let tex = Tex {
            key,
            t,
            #[cfg(target_os = "macos")]
            surf: n.surf.clone(),
        };
        #[cfg(target_os = "linux")]
        let bad = t[0].is_null() || f.fourcc == NV12 && t[1].is_null();
        #[cfg(not(target_os = "linux"))]
        let bad = t[0].is_null();
        if bad {
            drop(tex);
            if !mem::replace(&mut self.failed, true) {
                let c = f.fourcc.to_le_bytes();
                log(
                    LOG_WARNING,
                    &format!(
                        "import failed: {} {}x{} modifier {:#x}, {} planes",
                        String::from_utf8_lossy(&c),
                        f.w,
                        f.h,
                        f.modifier,
                        f.planes
                    ),
                );
            }
            return false;
        }
        self.failed = false;
        self.cache[i] = Some(tex);
        true
    }
}

unsafe extern "C" fn get_name(_: *mut c_void) -> *const c_char {
    c"X5 Camera (X5Desk)".as_ptr()
}

unsafe extern "C" fn get_defaults(d: *mut obs_data_t) {
    unsafe {
        obs_data_set_default_string(d, c"source".as_ptr(), c"".as_ptr());
        obs_data_set_default_string(d, c"socket".as_ptr(), c"".as_ptr());
    }
}

unsafe extern "C" fn update(d: *mut c_void, set: *mut obs_data_t) {
    let s = unsafe { &*(d as *const Src) };
    let get = |k: &CStr| unsafe {
        let v = obs_data_get_string(set, k.as_ptr());
        if v.is_null() {
            "".into()
        } else {
            CStr::from_ptr(v).to_string_lossy()
        }
    };
    let mut st = s.sh.st.lock().unwrap();
    st.want = get(c"source").into_owned();
    st.socket = get(c"socket").into_owned();
    st.rev += 1;
}

unsafe extern "C" fn refresh(
    _: *mut obs_properties_t,
    _: *mut obs_property_t,
    _: *mut c_void,
) -> bool {
    true
}

unsafe extern "C" fn get_properties(d: *mut c_void) -> *mut obs_properties_t {
    let cs = |s: &str| CString::new(s.replace('\0', "")).unwrap_or_default();
    unsafe {
        let p = obs_properties_create();
        let l = obs_properties_add_list(
            p,
            c"source".as_ptr(),
            c"X5Desk source".as_ptr(),
            OBS_COMBO_TYPE_LIST,
            OBS_COMBO_FORMAT_STRING,
        );
        obs_property_list_add_string(l, c"First available".as_ptr(), c"".as_ptr());
        let state = match (d as *const Src).as_ref() {
            None => String::new(),
            Some(s) => {
                let st = s.sh.st.lock().unwrap();
                for (_, n) in &st.list {
                    let n = cs(n);
                    obs_property_list_add_string(l, n.as_ptr(), n.as_ptr());
                }
                if !st.want.is_empty() && !st.list.iter().any(|x| x.1 == st.want) {
                    let w = cs(&st.want);
                    let n = cs(&format!("{} (not available)", st.want));
                    obs_property_list_add_string(l, n.as_ptr(), w.as_ptr());
                }
                let name = st.list.iter().find(|x| x.0 == st.id).map_or("", |x| &x.1);
                match (st.up, st.id, st.fmt) {
                    #[cfg(windows)]
                    (true, 1.., _) if let Some(w) = &st.why => format!("{name}: {w}"),
                    (false, ..) => format!("Not connected: {}", st.err),
                    (true, 0, _) => format!("Connected, {} sources, none selected", st.list.len()),
                    (true, _, None) => format!("Showing {name}, waiting for its format"),
                    // a modifier is Linux's
                    (true, _, Some(f)) => format!(
                        "Showing {name}: {}x{} {} at {}/{} fps{}; audio {} Hz × {}",
                        f.w,
                        f.h,
                        String::from_utf8_lossy(&f.fourcc.to_le_bytes()),
                        f.fps[0],
                        f.fps[1].max(1),
                        if cfg!(target_os = "linux") {
                            format!(", modifier {:#x}", f.modifier)
                        } else {
                            String::new()
                        },
                        f.rate,
                        f.ch
                    ),
                }
            }
        };
        let st = cs(&state);
        obs_properties_add_text(p, c"state".as_ptr(), st.as_ptr(), OBS_TEXT_INFO);
        obs_properties_add_button2(
            p,
            c"refresh".as_ptr(),
            c"Refresh".as_ptr(),
            refresh,
            ptr::null_mut(),
        );
        // the settings key stays "socket" on macOS, where it names a Mach service, and on Windows, where a pipe
        #[cfg(target_os = "linux")]
        let label = c"Socket (empty: $XDG_RUNTIME_DIR/x5desk/obs.sock)";
        #[cfg(target_os = "macos")]
        let label = c"Service (empty: io.github.anlumo.x5desk.obs)";
        #[cfg(windows)]
        let label = c"Pipe (empty: \\\\.\\pipe\\x5desk-obs-<your user's SID>)";
        obs_properties_add_text(p, c"socket".as_ptr(), label.as_ptr(), OBS_TEXT_DEFAULT);
        p
    }
}

/// The modifiers OBS imports `fourcc` with, without INVALID.
#[cfg(target_os = "linux")]
unsafe fn mods(fourcc: u32) -> Vec<u64> {
    let (mut p, mut n) = (ptr::null_mut(), 0);
    unsafe {
        if !gs_query_dmabuf_modifiers_for_format(fourcc, &mut p, &mut n) || p.is_null() {
            return vec![];
        }
        let v = std::slice::from_raw_parts(p, n)
            .iter()
            .copied()
            .filter(|&m| m != MOD_INVALID)
            .collect();
        bfree(p.cast());
        v
    }
}

unsafe extern "C" fn create(set: *mut obs_data_t, src: *mut obs_source_t) -> *mut c_void {
    #[cfg(target_os = "linux")]
    let (fmts, sync, eff) = unsafe {
        obs_enter_graphics();
        let (r8, gr88) = (mods(R8), mods(GR88));
        // NV12 is imported plane by plane
        let nv12 = r8.into_iter().filter(|m| gr88.contains(m)).collect();
        let fmts = vec![(AB24, mods(AB24)), (AR24, mods(AR24)), (NV12, nv12)];
        let sync = gs_query_sync_capabilities();
        let mut err = ptr::null_mut();
        let eff = gs_effect_create(EFFECT.as_ptr(), c"x5desk-nv12.effect".as_ptr(), &mut err);
        obs_leave_graphics();
        if !err.is_null() {
            log(
                LOG_WARNING,
                &format!("NV12 effect: {}", CStr::from_ptr(err).to_string_lossy()),
            );
            bfree(err.cast());
        }
        (fmts, sync, eff)
    };
    #[cfg(target_os = "linux")]
    let obj = sync.then(drm::Obj::new).flatten();
    #[cfg(target_os = "linux")]
    log(
        LOG_INFO,
        &format!(
            "imports {}; explicit release fences: {}",
            fmts.iter()
                .map(|(f, m)| format!("{} {m:x?}", String::from_utf8_lossy(&f.to_le_bytes())))
                .collect::<Vec<_>>()
                .join(", "),
            match (sync, obj.is_some()) {
                (true, true) => "yes",
                (true, false) => "no (no DRM syncobj), implicit sync",
                _ => "no (OBS lacks sync support), implicit sync",
            }
        ),
    );
    // OpenGL or Metal: which base effect draws the surface's texture, and whether a fence holds back the release
    #[cfg(target_os = "macos")]
    let (fmts, dev) = unsafe {
        obs_enter_graphics();
        let dev = gs_get_device_type();
        obs_leave_graphics();
        (vec![], dev)
    };
    #[cfg(target_os = "macos")]
    let fen = os::Fences::load(dev);
    #[cfg(target_os = "macos")]
    log(
        LOG_INFO,
        &format!(
            "imports AR24 IOSurfaces on {} (device type {dev}); a replaced frame goes back {}",
            match dev {
                GS_DEVICE_OPENGL => "OpenGL",
                GS_DEVICE_METAL => "Metal",
                _ => "an unknown renderer",
            },
            match (dev, fen.is_some()) {
                (_, true) => "once OBS's GL fence behind its draws signalled".into(),
                (GS_DEVICE_OPENGL, false) => format!("{LAG} OBS ticks later (no GL fence found)"),
                _ => format!("{LAG} OBS ticks later (no fence reaches OBS's work)"),
            }
        ),
    );
    // which GPU a frame's texture must be on
    #[cfg(windows)]
    let (fmts, dev, card) = unsafe {
        obs_enter_graphics();
        let dev = gs_get_device_type();
        let card = win::Card::obs(dev);
        obs_leave_graphics();
        (vec![], dev, card)
    };
    #[cfg(windows)]
    let fen = os::Fences::load(dev);
    #[cfg(windows)]
    log(
        LOG_INFO,
        &match card.luid {
            Some(id) => format!(
                "imports AR24 shared textures on Direct3D 11 ({}, adapter {id:#x}); a replaced frame goes back once {} \
                 behind its draws signalled",
                card.name,
                os::FENCE
            ),
            None => card.why(0),
        },
    );
    let sh = Arc::new(Sh {
        st: Default::default(),
        quit: AtomicBool::new(false),
        size: AtomicU64::new(0),
        tick: AtomicU64::new(0),
        src,
        fmts,
        #[cfg(target_os = "linux")]
        obj,
        #[cfg(not(target_os = "linux"))]
        pend: AtomicBool::new(false),
        #[cfg(windows)]
        card,
    });
    #[cfg(all(target_os = "macos", debug_assertions))]
    let probe = probe::Probe::new(dev, fen, unsafe { os_gettime_ns() });
    #[cfg(all(target_os = "macos", debug_assertions))]
    if probe.is_some() {
        sh.st.lock().unwrap().sent = Some(vec![]);
    }
    let mut s = Box::new(Src {
        sh: sh.clone(),
        th: None,
        gfx: Mutex::new(Gfx {
            cache: vec![],
            ep: 0,
            cur: None,
            #[cfg(target_os = "linux")]
            eff,
            #[cfg(target_os = "linux")]
            sync: sync && sh.obj.is_some(),
            #[cfg(target_os = "linux")]
            point: 0,
            #[cfg(not(target_os = "linux"))]
            dev,
            #[cfg(not(target_os = "linux"))]
            warned: false,
            #[cfg(not(target_os = "linux"))]
            fen,
            #[cfg(not(target_os = "linux"))]
            fences: VecDeque::new(),
            #[cfg(not(target_os = "linux"))]
            seq: 0,
            #[cfg(not(target_os = "linux"))]
            fwarn: [false; 2],
            #[cfg(all(target_os = "macos", debug_assertions))]
            probe,
            failed: false,
            tick: 0,
            t0: unsafe { os_gettime_ns() },
            shown: 0,
            lat: (0, 0),
            starved: 0,
        }),
    });
    unsafe { update(&mut *s as *mut Src as *mut c_void, set) };
    match thread::Builder::new()
        .name("x5desk-obs".into())
        .spawn(move || run(&sh))
    {
        Ok(t) => s.th = Some(t),
        Err(e) => log(LOG_WARNING, &format!("no receive thread: {e}")),
    }
    Box::into_raw(s).cast()
}

unsafe extern "C" fn destroy(d: *mut c_void) {
    let mut s = unsafe { Box::from_raw(d as *mut Src) };
    s.sh.quit.store(true, Relaxed);
    if let Some(t) = s.th.take() {
        let _ = t.join();
    }
    let g = s.gfx.get_mut().unwrap();
    unsafe {
        obs_enter_graphics();
        g.cache.clear();
        #[cfg(target_os = "linux")]
        if !g.eff.is_null() {
            gs_effect_destroy(g.eff);
        }
        #[cfg(not(target_os = "linux"))]
        if let Some(x) = g.fen {
            g.fences.drain(..).for_each(|(_, f)| x.delete(f));
        }
        #[cfg(all(target_os = "macos", debug_assertions))]
        if let Some(p) = g.probe.as_mut() {
            p.clear();
        }
        obs_leave_graphics();
    }
}

unsafe extern "C" fn get_width(d: *mut c_void) -> u32 {
    (unsafe { &*(d as *const Src) }.sh.size.load(Relaxed) >> 32) as u32
}

unsafe extern "C" fn get_height(d: *mut c_void) -> u32 {
    unsafe { &*(d as *const Src) }.sh.size.load(Relaxed) as u32
}

unsafe extern "C" fn show(d: *mut c_void) {
    let mut st = unsafe { &*(d as *const Src) }.sh.st.lock().unwrap();
    (st.shown, st.rev) = (true, st.rev + 1);
}

unsafe extern "C" fn hide(d: *mut c_void) {
    let mut st = unsafe { &*(d as *const Src) }.sh.st.lock().unwrap();
    (st.shown, st.rev) = (false, st.rev + 1);
}

unsafe extern "C" fn video_tick(d: *mut c_void, _: f32) {
    let s = unsafe { &*(d as *const Src) };
    let _tick = s.sh.tick.fetch_add(1, Relaxed) + 1;
    // the fences read in OBS's graphics context, entered before `gfx` is locked (a screenshot's render holds the
    // context and waits for `gfx`): whether there are any comes from `pend`, never from `gfx`
    #[cfg(not(target_os = "linux"))]
    if s.sh.pend.load(Acquire) {
        unsafe { obs_enter_graphics() };
        {
            let mut g = s.gfx.lock().unwrap();
            let g = &mut *g;
            let mut st = s.sh.st.lock().unwrap();
            unsafe { g.poll(&mut st, _tick) };
            // after the release fences: its own, made before them, then read as signalled too
            #[cfg(all(target_os = "macos", debug_assertions))]
            if let Some(p) = g.probe.as_mut() {
                unsafe { p.read(_tick, &mut st, os_gettime_ns()) };
            }
            s.sh.pend.store(g.pending(), Release);
        }
        unsafe { obs_leave_graphics() };
    }
}

unsafe extern "C" fn video_render(d: *mut c_void, _: *mut gs_effect_t) {
    let s = unsafe { &*(d as *const Src) };
    let mut g = s.gfx.lock().unwrap();
    let g = &mut *g;
    let tick = s.sh.tick.load(Relaxed);
    let (new, ep, color) = {
        let mut st = s.sh.st.lock().unwrap();
        // one frame per OBS tick, however often OBS renders the source in it
        let next = mem::replace(&mut g.tick, tick) != tick;
        let n = next.then(|| st.q.pop_front()).flatten();
        g.starved += (next && n.is_none() && g.cur.is_some()) as u32;
        (n, st.epoch, st.fmt.map_or(0, |f| f.color))
    };
    // another source or connection: the frames and buffers of the old one are gone
    if g.ep != ep {
        (g.ep, g.cur) = (ep, None);
        g.cache.clear();
    }
    if let Some(n) = new.filter(|n| n.epoch == ep) {
        // every draw of the old frame is behind this fence (macOS: OpenGL's; Metal by ticks, Gfx::hold); a gs_flush is
        // Linux's only: on Metal it would commit OBS's command buffer mid-frame
        if let Some(c) = g.cur.take() {
            #[cfg(target_os = "linux")]
            {
                let p = unsafe { g.fence(&s.sh) };
                s.sh.st.lock().unwrap().rel.push_back((c.buf, ep, p));
            }
            #[cfg(not(target_os = "linux"))]
            {
                // the probe's fence first: it signals no later than the release fence after it
                #[cfg(all(target_os = "macos", debug_assertions))]
                if let Some(p) = g.probe.as_mut() {
                    unsafe { p.fence(c.buf, ep, tick) };
                }
                let due = unsafe { g.hold(tick) };
                s.sh.st.lock().unwrap().supersede(c.buf, ep, due);
                s.sh.pend.store(g.pending(), Release);
            }
        }
        if unsafe { g.import(&n) } {
            g.cur = Some(Cur {
                buf: n.f.buf,
                ts: n.f.ts,
                drawn: false,
            });
        } else {
            s.sh.st.lock().unwrap().rel.push_back((n.f.buf, ep, 0));
        }
    }
    let Some(c) = g.cur.as_mut() else {
        return;
    };
    let Some(Some(t)) = g.cache.get(c.buf as usize) else {
        return;
    };
    let t = t.t;
    unsafe {
        #[cfg(not(target_os = "linux"))]
        let e = {
            // the YUV matrix is NV12's
            let _ = color;
            let e = obs_get_base_effect(base_effect(g.dev));
            if e.is_null() {
                if !mem::replace(&mut g.warned, true) {
                    log(
                        LOG_WARNING,
                        &format!("no base effect for device type {}", g.dev),
                    );
                }
                return;
            }
            gs_effect_set_texture(gs_effect_get_param_by_name(e, c"image".as_ptr()), t[0]);
            e
        };
        #[cfg(target_os = "linux")]
        let e = if t[1].is_null() {
            let e = obs_get_base_effect(OBS_EFFECT_DEFAULT);
            gs_effect_set_texture(gs_effect_get_param_by_name(e, c"image".as_ptr()), t[0]);
            e
        } else {
            let e = g.eff;
            if e.is_null() {
                return;
            }
            let p = |n: &CStr| gs_effect_get_param_by_name(e, n.as_ptr());
            gs_effect_set_texture(p(c"image"), t[0]);
            gs_effect_set_texture(p(c"chroma"), t[1]);
            let [r, gr, b] = yuv(color);
            gs_effect_set_vec4(p(c"yuv_r"), &r);
            gs_effect_set_vec4(p(c"yuv_g"), &gr);
            gs_effect_set_vec4(p(c"yuv_b"), &b);
            e
        };
        while gs_effect_loop(e, c"Draw".as_ptr()) {
            gs_draw_sprite(t[0], 0, 0, 0);
        }
    }
    let now = unsafe { os_gettime_ns() };
    if !mem::replace(&mut c.drawn, true) {
        let l = now.saturating_sub(c.ts);
        g.shown += 1;
        g.lat = (g.lat.0 + l, g.lat.1.max(l));
    }
    if now - g.t0 >= 5_000_000_000 {
        let (sup, wait, def) = {
            let st = &mut *s.sh.st.lock().unwrap();
            (
                mem::take(&mut st.superseded),
                mem::take(&mut st.waited),
                mem::take(&mut st.deferred),
            )
        };
        let n = g.shown.max(1) as f64;
        #[cfg(target_os = "linux")]
        let tail =
            format!("{wait} sync_files pending on arrival, {def} releases held for OBS's fence");
        #[cfg(not(target_os = "linux"))]
        let tail = {
            // a sync_file is Linux's: `wait` stays 0
            let _ = wait;
            let by = if g.fen.is_some() {
                os::FENCE
            } else {
                "OBS's ticks"
            };
            format!("{def} releases held for {by}")
        };
        log(
            LOG_INFO,
            &format!(
                "{:.1} fps shown, {sup} dropped from a full queue, {} ticks without a new frame, latency to \
                 first draw avg {:.1} max {:.1} ms; {tail}",
                g.shown as f64 * 1e9 / (now - g.t0) as f64,
                g.starved,
                g.lat.0 as f64 / n / 1e6,
                g.lat.1 as f64 / 1e6
            ),
        );
        (g.t0, g.shown, g.lat, g.starved) = (now, 0, (0, 0), 0);
    }
}

static MODULE: AtomicPtr<obs_module_t> = AtomicPtr::new(ptr::null_mut());

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_set_pointer(m: *mut obs_module_t) {
    MODULE.store(m, Relaxed);
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_current_module() -> *mut obs_module_t {
    MODULE.load(Relaxed)
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_ver() -> u32 {
    LIBOBS_API_VER
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_name() -> *const c_char {
    c"X5Desk".as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_description() -> *const c_char {
    #[cfg(target_os = "linux")]
    let d = c"Insta360 X5 sources from the X5Desk app, zero-copy over DMA-BUF";
    #[cfg(target_os = "macos")]
    let d = c"Insta360 X5 sources from the X5Desk app, zero-copy over IOSurface";
    #[cfg(windows)]
    let d = c"Insta360 X5 sources from the X5Desk app, zero-copy over shared Direct3D 11 textures";
    d.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_load() -> bool {
    let i = SourceInfo {
        id: c"x5desk_source".as_ptr(),
        ty: OBS_SOURCE_TYPE_INPUT,
        output_flags: OBS_SOURCE_VIDEO | OBS_SOURCE_AUDIO | OBS_SOURCE_CUSTOM_DRAW,
        get_name: Some(get_name),
        create: Some(create),
        destroy: Some(destroy),
        get_width: Some(get_width),
        get_height: Some(get_height),
        get_defaults: Some(get_defaults),
        get_properties: Some(get_properties),
        update: Some(update),
        activate: None,
        deactivate: None,
        show: Some(show),
        hide: Some(hide),
        video_tick: Some(video_tick),
        video_render: Some(video_render),
        _b: [None; 11],
        // only for `free_type_data`, which OBS calls only with a non-null `type_data` (`get_name` ignores it)
        type_data: (&raw const DOWN).cast_mut().cast(),
        free_type_data: Some(down),
        _c: [None; 7],
        icon_type: OBS_ICON_TYPE_CAMERA,
    };
    unsafe { obs_register_source_s(&i, mem::size_of::<SourceInfo>()) };
    true
}

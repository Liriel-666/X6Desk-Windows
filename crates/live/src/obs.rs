//! OBS frame protocol between the app (server: several sources, several clients) and our OBS
//! plugin (client). Self-contained, std, libc, (macOS) mach2 and (Windows) windows-sys only, so the plugin can share
//! this file.
//!
//! Copyright 2026 Andreas Monitzer. This file alone is available under the PolyForm Noncommercial License 1.0.0
//! (as all of X5Desk) or, at your option, the GNU General Public License, version 2 or any later version: the GPL'd
//! OBS plugin (`crates/obs`) compiles it in. SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 OR GPL-2.0-or-later
//!
//! The transport is per OS (`wire`): on Linux a Unix socket with file descriptors (`obs_unix.rs`), on macOS Mach
//! messages with port descriptors (`obs_mach.rs`), on Windows a named pipe with share handles, plain numbers
//! (`obs_win.rs`). Each message is a header [`Hdr`], then `len` bytes of payload, native byte order (same host), with
//! its handles.
//!
//! | kind   | from   | payload | handles (fds, port descriptors on macOS, share handles on Windows) |
//! |--------|--------|---------|-----|
//! | hello  | client | the formats it imports, each `fourcc u32, n u32, modifier[n] u64` (none: LINEAR only); `src` = the source to receive, 0 for none; switching drops the frames it holds | |
//! | hello  | server | its sources as `id u32, n u32, name[n]`; the reply to hello, and again on changes | |
//! | format | server | [`Format`] | |
//! | frame  | server | [`Frame`] | one DMA-BUF (macOS: IOSurface port, Windows: D3D11 texture) per plane, then the sync_file if `sync` |
//! | done   | client | `buf u32`: the client no longer reads that buffer of source `src` | |
//! | audio  | server | `ts u64, rate u32, ch u32`, then interleaved f32 | |
//! | bye    | either | none; from the server `src` = the source that ended, 0 = shutting down | |
//!
//! Timestamps are `CLOCK_MONOTONIC` ns on Linux, `CLOCK_UPTIME_RAW` ns on macOS, `QueryPerformanceCounter` in ns
//! on Windows: the clock of OBS's `os_gettime_ns`. A client holds each frame it gets until it answers `done`; one that holds [`HOLD`]
//! frames misses the next ones, so a stalled client pins neither buffers nor handles beyond that, and
//! resumes with the newest frame. A full socket or queue also just misses the message (the server never
//! blocks); only a broken connection or a bad message drops a client. A client's sends don't block either:
//! with the app stalled they return `WouldBlock`, and the client retries.
//!
//! Modifiers: every client takes LINEAR. The app exports a source in a modifier all its clients
//! list ([`Server::modifiers`]) and re-exports when [`Server::poll`] reports a change that alters
//! that list; each [`Frame`] names its modifier. macOS: frames are AR24 (BGRA) IOSurfaces, modifier 0,
//! one plane, no sync; clients send no modifiers. Windows: the same with D3D11 textures; a texture opens only on the
//! GPU it was made on, so `off[..2]` is that adapter's LUID ([`luid`]), and `off[2]` a number no other texture of the
//! app has: the system may give a share handle's number out again.

#[cfg(target_os = "linux")]
#[path = "obs_unix.rs"]
mod wire;
#[cfg(target_os = "macos")]
#[path = "obs_mach.rs"]
mod wire;
#[cfg(windows)]
#[path = "obs_win.rs"]
mod wire;

pub use wire::{Handle, Ref, path};
#[cfg(windows)]
pub use wire::{Kmt, KmtRef};
#[cfg(target_os = "macos")]
pub use wire::{Port, PortRef};

use std::{
    io,
    mem::{self, size_of, size_of_val},
    path::Path,
    slice,
    time::Duration,
};

pub const MAGIC: u32 = u32::from_le_bytes(*b"X5OB");
pub const VERSION: u16 = 1;
pub const HELLO: u8 = 1;
pub const FORMAT: u8 = 2;
pub const FRAME: u8 = 3;
pub const AUDIO: u8 = 4;
pub const BYE: u8 = 5;
pub const DONE: u8 = 6;
/// Frames a client may hold, sent and not yet `done`: our plugin's queue of 2, the frame it shows and the one before
/// until OBS's GPU is done with it. macOS and Windows: one more, as without a fence (Metal; Windows: a query that
/// failed) a replaced frame goes back two OBS ticks later, so two wait for that.
#[cfg(target_os = "linux")]
pub const HOLD: usize = 4;
#[cfg(not(target_os = "linux"))]
pub const HOLD: usize = 5;
/// Largest message, header included. Longer audio is split.
pub const MAX: usize = 65536;
/// Largest client message, header included (a hello with its formats).
pub const MAX_HELLO: usize = 4096;
const HDR: usize = size_of::<Hdr>();

pub const BT601: u32 = 1;
pub const BT709: u32 = 2;
pub const FULL: u32 = 0x100;
pub const MOD_LINEAR: u64 = 0;

pub const fn fourcc(c: [u8; 4]) -> u32 {
    u32::from_le_bytes(c)
}

// The wire structs are repr(C) without padding, and every bit pattern is a valid value.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Hdr {
    pub magic: u32,
    pub ver: u16,
    pub kind: u8,
    /// Handles attached: file descriptors, port descriptors on macOS, share handles on Windows.
    pub fds: u8,
    pub src: u32,
    /// Payload bytes after the header.
    pub len: u32,
}

/// A source's stream; `w` 0 = no video, `rate` 0 = no audio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Format {
    /// DRM format modifier of the frames.
    pub modifier: u64,
    pub w: u32,
    pub h: u32,
    /// DRM fourcc of the frames.
    pub fourcc: u32,
    pub fps: [u32; 2],
    /// YUV matrix ([`BT601`], [`BT709`]) | [`FULL`] range.
    pub color: u32,
    pub rate: u32,
    pub ch: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Frame {
    pub ts: u64,
    pub modifier: u64,
    pub w: u32,
    pub h: u32,
    pub fourcc: u32,
    /// The exporter's buffer index, so a client can cache its import of a recycled buffer.
    pub buf: u32,
    /// Plane handles attached (set by [`Server::frame`]).
    pub planes: u32,
    /// 1 if a sync_file follows the plane handles (set by [`Server::frame`]).
    pub sync: u32,
    pub off: [u32; 4],
    pub stride: [u32; 4],
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Pcm {
    ts: u64,
    rate: u32,
    ch: u32,
}

/// The LUID of the adapter a Windows frame's texture is on, as `(HighPart << 32) | LowPart`.
#[cfg(windows)]
pub fn luid(f: &Frame) -> u64 {
    (f.off[1] as u64) << 32 | f.off[0] as u64
}

fn bytes<T: ?Sized>(t: &T) -> &[u8] {
    unsafe { slice::from_raw_parts((t as *const T).cast(), size_of_val(t)) }
}

fn read<T: Copy>(b: &[u8]) -> io::Result<T> {
    if b.len() < size_of::<T>() {
        return Err(bad("short message"));
    }
    Ok(unsafe { b.as_ptr().cast::<T>().read_unaligned() })
}

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m)
}

/// How long a receive waits: `Now` (nothing there: `WouldBlock`), `For` (nothing by then: `TimedOut`), `Ever`.
#[derive(Clone, Copy)]
enum Wait {
    Now,
    For(Duration),
    Ever,
}

/// Builds the header and sends one message; never blocks. `h.len() <= 5`.
fn send(
    c: &wire::Conn,
    kind: u8,
    src: u32,
    p: &[u8],
    tail: &[u8],
    h: &[Ref<'_>],
) -> io::Result<()> {
    let hdr = Hdr {
        magic: MAGIC,
        ver: VERSION,
        kind,
        fds: h.len() as u8,
        src,
        len: (p.len() + tail.len()) as u32,
    };
    c.send(&[bytes(&hdr), p, tail], h)
}

/// One message into `b`, its handles into `h`; returns the checked header and where the payload starts in `b`.
fn recv(
    c: &wire::Conn,
    b: &mut [u8],
    h: &mut [Option<Handle>; 5],
    w: Wait,
) -> io::Result<(Hdr, usize)> {
    let (r, k) = c.recv(b, h, w)?;
    let n = r.len();
    let m: Hdr = read(&b[r.clone()])?;
    if m.magic != MAGIC || m.ver != VERSION {
        return Err(bad("not X5Desk OBS protocol version 1"));
    }
    // the transport may pad the payload (Mach: to 4 bytes)
    if m.len as usize > n - HDR || n - HDR >= m.len as usize + wire::PAD || m.fds as usize != k {
        return Err(bad("message length or fd count mismatch"));
    }
    Ok((m, r.start + HDR))
}

/// A `u64` buffer as bytes: 8-aligned, as the Mach structs received into it need.
fn as_bytes(b: &mut [u64]) -> &mut [u8] {
    unsafe { slice::from_raw_parts_mut(b.as_mut_ptr().cast::<u8>(), b.len() * 8) }
}

/// A broken connection, unlike a full socket or queue or a transient limit such as `ETOOMANYREFS` (this
/// user's fds in flight on all Unix sockets exceed `RLIMIT_NOFILE`) or a Mach kernel shortage.
fn gone(e: &io::Error) -> bool {
    use io::ErrorKind::*;
    matches!(e.kind(), BrokenPipe | ConnectionReset | NotConnected)
}

struct Cl {
    conn: wire::Conn,
    src: u32,
    /// Buffers of `src` it holds: `held[..n]`.
    held: [u32; HOLD],
    n: usize,
    /// (fourcc, modifiers) it imports besides LINEAR
    mods: Vec<(u32, Vec<u64>)>,
}

struct Src {
    id: u32,
    name: String,
    fmt: Option<Format>,
}

/// The app side. Driven by the caller: [`Server::poll`] accepts clients and reads their messages.
pub struct Server {
    l: wire::Listener,
    cl: Vec<Cl>,
    src: Vec<Src>,
    /// a client came, left, or changed its source or formats since the last poll
    changed: bool,
}

impl Server {
    /// Listens at `p` (Linux: a socket path, replacing a stale socket; macOS: a Mach service name; Windows: a
    /// pipe's name); fails with `AddrInUse` if another server holds it.
    pub fn bind(p: &Path) -> io::Result<Self> {
        Ok(Self {
            l: wire::Listener::bind(p)?,
            cl: vec![],
            src: vec![],
            changed: false,
        })
    }

    /// Accepts clients and answers their messages; never blocks. True when a client came, left, or
    /// changed its source or formats since the last call: check [`Server::modifiers`] then.
    pub fn poll(&mut self) -> bool {
        while let Some(conn) = self.l.accept() {
            self.cl.push(Cl {
                conn,
                src: 0,
                held: [0; HOLD],
                n: 0,
                mods: vec![],
            });
            self.changed = true;
        }
        let (mut b, mut fds) = (
            [0u64; (MAX_HELLO + wire::OVER).div_ceil(8)],
            Default::default(),
        );
        let b = as_bytes(&mut b);
        let mut i = 0;
        while i < self.cl.len() {
            let ok = loop {
                let c = &mut self.cl[i];
                match recv(&c.conn, b, &mut fds, Wait::Now) {
                    Ok((h, o)) if h.kind == HELLO => {
                        let (mut p, mut m) = (&b[o..o + h.len as usize], vec![]);
                        while let Ok([f, n]) = read::<[u32; 2]>(p) {
                            let Some(v) = p.get(8..8 + 8 * n as usize) else {
                                break;
                            };
                            let v = v.as_chunks().0.iter().map(|c| u64::from_ne_bytes(*c));
                            m.push((f, v.collect()));
                            p = &p[8 + 8 * n as usize..];
                        }
                        if !p.is_empty() {
                            break false;
                        }
                        // frames of the source it already has may still be queued for it
                        if h.src != c.src {
                            (c.src, c.n) = (h.src, 0);
                        }
                        c.mods = m;
                        self.changed = true;
                        let f = self.src.iter().find(|s| s.id == h.src).and_then(|s| s.fmt);
                        let (l, c) = (self.list(), &self.cl[i].conn);
                        let r = send(c, HELLO, 0, &l, &[], &[]);
                        if r.and_then(|_| {
                            f.map_or(Ok(()), |f| send(c, FORMAT, h.src, bytes(&f), &[], &[]))
                        })
                        .is_err_and(|e| gone(&e))
                        {
                            break false;
                        }
                    }
                    Ok((h, o)) if h.kind == DONE => {
                        let Ok(buf) = read::<u32>(&b[o..o + h.len as usize]) else {
                            break false;
                        };
                        // a done for a source it switched away from no longer counts
                        if h.src == c.src
                            && let Some(k) = c.held[..c.n].iter().position(|&x| x == buf)
                        {
                            c.n -= 1;
                            c.held[k] = c.held[c.n];
                        }
                    }
                    Ok((h, _)) if h.kind == BYE => break false,
                    Ok(_) => {}
                    Err(e) => break e.kind() == io::ErrorKind::WouldBlock,
                }
            };
            if ok {
                i += 1;
            } else {
                self.cl.swap_remove(i);
                self.changed = true;
            }
        }
        mem::take(&mut self.changed)
    }

    fn list(&self) -> Vec<u8> {
        let mut p = vec![];
        for s in &self.src {
            p.extend_from_slice(&s.id.to_ne_bytes());
            p.extend_from_slice(&(s.name.len() as u32).to_ne_bytes());
            p.extend_from_slice(s.name.as_bytes());
        }
        p
    }

    /// Sends to the clients of `src` (all with `src` 0); returns how many got it. A frame
    /// (`buf` set) skips clients that hold [`HOLD`] frames and counts as held by the others.
    /// Drops clients whose connection broke.
    fn cast(
        &mut self,
        kind: u8,
        src: u32,
        p: &[u8],
        tail: &[u8],
        h: &[Ref<'_>],
        buf: Option<u32>,
    ) -> usize {
        let mut n = 0;
        self.cl.retain_mut(|c| {
            if src != 0 && c.src != src || buf.is_some() && c.n == HOLD {
                return true;
            }
            match send(&c.conn, kind, src, p, tail, h) {
                Ok(()) => {
                    if let Some(b) = buf {
                        c.held[c.n] = b;
                        c.n += 1;
                    }
                    n += 1;
                    true
                }
                Err(e) => {
                    self.changed |= gone(&e);
                    !gone(&e)
                }
            }
        });
        n
    }

    /// Adds or renames source `id` (not 0) and tells every client.
    pub fn add(&mut self, id: u32, name: &str) {
        match self.src.iter_mut().find(|s| s.id == id) {
            Some(s) => s.name = name.into(),
            None => self.src.push(Src {
                id,
                name: name.into(),
                fmt: None,
            }),
        }
        self.cast(HELLO, 0, &self.list(), &[], &[], None);
    }

    /// Ends source `id`: bye to its clients, which then receive nothing until they select again,
    /// and the new list to every client.
    pub fn remove(&mut self, id: u32) {
        self.src.retain(|s| s.id != id);
        self.cast(BYE, id, &[], &[], &[], None);
        self.cl
            .iter_mut()
            .filter(|c| c.src == id)
            .for_each(|c| (c.src, c.n) = (0, 0));
        self.cast(HELLO, 0, &self.list(), &[], &[], None);
    }

    pub fn format(&mut self, id: u32, f: Format) {
        if let Some(s) = self.src.iter_mut().find(|s| s.id == id) {
            s.fmt = Some(f);
        }
        self.cast(FORMAT, id, bytes(&f), &[], &[], None);
    }

    /// Whether any client receives source `id`; without one the app can skip the export.
    pub fn watched(&self, id: u32) -> bool {
        self.cl.iter().any(|c| c.src == id)
    }

    /// How many clients receive source `id`.
    pub fn clients(&self, id: u32) -> usize {
        self.cl.iter().filter(|c| c.src == id).count()
    }

    /// Whether every client of source `id` imports `fourcc` with `modifier`; LINEAR they all do.
    pub fn takes(&self, id: u32, fourcc: u32, modifier: u64) -> bool {
        modifier == MOD_LINEAR
            || self.cl.iter().filter(|c| c.src == id).all(|c| {
                c.mods
                    .iter()
                    .any(|(f, m)| *f == fourcc && m.contains(&modifier))
            })
    }

    /// The modifiers besides LINEAR that every client of source `id` imports `fourcc` with, in the
    /// first client's order: the list for `dmabuf::Ring::new`, which falls back to LINEAR.
    pub fn modifiers(&self, id: u32, fourcc: u32) -> Vec<u64> {
        let Some(c) = self.cl.iter().find(|c| c.src == id) else {
            return vec![];
        };
        let all = c.mods.iter().filter(|m| m.0 == fourcc).flat_map(|m| &m.1);
        all.copied()
            .filter(|&m| m != MOD_LINEAR && self.takes(id, fourcc, m))
            .collect()
    }

    /// Whether a client still reads buffer `buf` of source `id`; the app must not write it then.
    pub fn busy(&self, id: u32, buf: u32) -> bool {
        self.cl
            .iter()
            .any(|c| c.src == id && c.held[..c.n].contains(&buf))
    }

    /// Sends a frame of source `id` with its planes (at most 4; Linux: DMA-BUFs, macOS: IOSurface ports, Windows:
    /// textures' share handles) and the sync_file that signals when they are written; returns how many clients got it.
    /// Those hold `f.buf` until done.
    pub fn frame(
        &mut self,
        id: u32,
        f: &Frame,
        planes: &[Ref<'_>],
        sync: Option<Ref<'_>>,
    ) -> usize {
        assert!(planes.len() <= 4, "{} planes", planes.len());
        let (n, s) = (planes.len(), sync.is_some() as usize);
        let h: Vec<Ref<'_>> = planes.iter().copied().chain(sync).collect();
        let f = Frame {
            planes: n as u32,
            sync: s as u32,
            ..*f
        };
        self.cast(FRAME, id, bytes(&f), &[], &h, Some(f.buf))
    }

    /// Sends interleaved PCM of source `id`, split to fit [`MAX`]; returns how many clients got
    /// the last part. Nothing goes out if one sample per channel doesn't fit (`ch` > 16376).
    pub fn audio(&mut self, id: u32, ts: u64, rate: u32, ch: u32, pcm: &[f32]) -> usize {
        let ch = ch.max(1);
        let k = (MAX - HDR - size_of::<Pcm>()) / 4 / ch as usize * ch as usize;
        if k == 0 {
            return 0;
        }
        let mut n = 0;
        for (i, c) in pcm.chunks(k).enumerate() {
            let t = ts + (i * k / ch as usize) as u64 * 1_000_000_000 / rate.max(1) as u64;
            n = self.cast(
                AUDIO,
                id,
                bytes(&Pcm { ts: t, rate, ch }),
                bytes(c),
                &[],
                None,
            );
        }
        n
    }
}

impl Drop for Server {
    /// Bye to all; then the listener removes the socket file (Linux), the service (macOS) or the pipe (Windows).
    fn drop(&mut self) {
        self.cast(BYE, 0, &[], &[], &[], None);
    }
}

pub enum Msg<'a> {
    /// The server's sources, (id, name).
    Hello(Vec<(u32, String)>),
    Format(u32, Format),
    /// Wait for `sync` (readable = signalled) before reading the planes, and call
    /// [`Client::done`] once no longer reading them.
    Frame {
        src: u32,
        f: Frame,
        planes: [Option<Handle>; 4],
        sync: Option<Handle>,
    },
    Audio {
        src: u32,
        ts: u64,
        rate: u32,
        ch: u32,
        pcm: &'a [f32],
    },
    /// Source `0`: the server shut down.
    Bye(u32),
}

/// The plugin side: `recv` waits, sending never does.
pub struct Client {
    conn: wire::Conn,
    /// the hello payload: the formats it imports
    fmts: Vec<u8>,
    /// u64 so that the PCM after the headers is f32-aligned, and the Mach structs in it are aligned.
    b: Box<[u64]>,
    h: [Option<Handle>; 5],
}

impl Client {
    /// Connects for source `src`, importing the (fourcc, modifiers) in `fmts` besides LINEAR
    /// (e.g. what `gs_query_dmabuf_modifiers_for_format` lists). `WouldBlock` if the server
    /// doesn't accept connections (a full listen backlog or service queue; Windows: every pipe instance taken).
    pub fn connect(p: &Path, src: u32, fmts: &[(u32, &[u64])]) -> io::Result<Self> {
        let mut f = vec![];
        for (fourcc, m) in fmts {
            f.extend_from_slice(&fourcc.to_ne_bytes());
            f.extend_from_slice(&(m.len() as u32).to_ne_bytes());
            m.iter().for_each(|m| f.extend_from_slice(&m.to_ne_bytes()));
        }
        if HDR + f.len() > MAX_HELLO {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "formats exceed MAX_HELLO",
            ));
        }
        let c = Self {
            conn: wire::Conn::connect(p)?,
            fmts: f,
            b: vec![0; (MAX + wire::OVER).div_ceil(8)].into(),
            h: Default::default(),
        };
        c.select(src)?;
        Ok(c)
    }

    /// Asks for source `src` (0: none); the server answers with its sources and that format.
    /// Switching sources drops the frames held so far: stop reading them, and send no `done`.
    /// Never blocks: `WouldBlock` while the server reads nothing (a stalled app); send it again
    /// later.
    pub fn select(&self, src: u32) -> io::Result<()> {
        send(&self.conn, HELLO, src, &self.fmts, &[], &[])
    }

    /// Hands buffer `buf` of source `src` back. Every frame received needs this, or after
    /// [`HOLD`] of them no more arrive. Never blocks: `WouldBlock` as for [`Client::select`],
    /// and the buffer counts as held until a later call gets through.
    pub fn done(&self, src: u32, buf: u32) -> io::Result<()> {
        send(&self.conn, DONE, src, &buf.to_ne_bytes(), &[], &[])
    }

    /// The next message: `TimedOut` after `timeout`, `UnexpectedEof` once the server is gone.
    pub fn recv(&mut self, timeout: Option<Duration>) -> io::Result<Msg<'_>> {
        let w = timeout.map_or(Wait::Ever, Wait::For);
        let b = as_bytes(&mut self.b);
        let (h, o) = recv(&self.conn, b, &mut self.h, w)?;
        let p = &b[o..o + h.len as usize];
        Ok(match h.kind {
            HELLO => {
                let (mut v, mut p) = (vec![], p);
                while p.len() >= 8 {
                    let (id, n): (u32, u32) = (read(p)?, read(&p[4..])?);
                    let s = p
                        .get(8..8 + n as usize)
                        .ok_or_else(|| bad("bad source list"))?;
                    v.push((id, String::from_utf8_lossy(s).into_owned()));
                    p = &p[8 + n as usize..];
                }
                Msg::Hello(v)
            }
            FORMAT => Msg::Format(h.src, read(p)?),
            FRAME => {
                let f: Frame = read(p)?;
                let n = f.planes as usize;
                if n > 4 || n + (f.sync != 0) as usize != h.fds as usize {
                    return Err(bad("frame fd count mismatch"));
                }
                let mut planes: [Option<Handle>; 4] = Default::default();
                planes
                    .iter_mut()
                    .zip(&mut self.h[..n])
                    .for_each(|(d, s)| *d = s.take());
                let sync = if f.sync != 0 { self.h[n].take() } else { None };
                Msg::Frame {
                    src: h.src,
                    f,
                    planes,
                    sync,
                }
            }
            AUDIO => {
                let a: Pcm = read(p)?;
                let s = &p[size_of::<Pcm>()..];
                debug_assert!((s.as_ptr() as usize).is_multiple_of(4));
                let pcm = unsafe { slice::from_raw_parts(s.as_ptr().cast::<f32>(), s.len() / 4) };
                Msg::Audio {
                    src: h.src,
                    ts: a.ts,
                    rate: a.rate,
                    ch: a.ch,
                    pcm,
                }
            }
            BYE => Msg::Bye(h.src),
            _ => return Err(bad("unknown message kind")),
        })
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = send(&self.conn, BYE, 0, &[], &[], &[]);
    }
}

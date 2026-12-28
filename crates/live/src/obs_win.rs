//! The OBS frame protocol's transport on Windows (`wire` in `obs.rs`): a named pipe in message mode, by default
//! `\\.\pipe\x5desk-obs-<user SID>`, one pipe message per protocol message.
//! - Only this user may open it (its DACL), and no remote client. The client checks that the server runs as this user:
//!   pipe names belong to whoever takes them first.
//! - A message is a count `u32`, that many texture handles `u32`, then [`Hdr`] and the payload. The handles are D3D11's
//!   global (KMT) share handles ([`Kmt`]): numbers valid in every process, so nothing is duplicated into the peer.
//! - Every operation is overlapped. A send that doesn't fit the pipe's buffer is taken back whole (`WouldBlock`); a
//!   receive waits on its event. Each one is over before the call returns, so none outlives its buffer.
//! - [`QS`] instances listen, which is the backlog: with all of them taken a connect is `WouldBlock`.
//! - A peer's death closes its handles: `ERROR_BROKEN_PIPE`, after the messages it had sent.
//!
//! Copyright 2026 Andreas Monitzer. This file alone is available under the PolyForm Noncommercial License 1.0.0
//! (as all of X5Desk) or, at your option, the GNU General Public License, version 2 or any later version: the GPL'd
//! OBS plugin (`crates/obs`) compiles it in. SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 OR GPL-2.0-or-later
//!
//! [`Hdr`]: super::Hdr

use super::{Wait, bad};
use std::{
    cell::RefCell,
    ffi::{OsString, c_void},
    io,
    marker::PhantomData,
    ops::Range,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING,
        ERROR_MORE_DATA, ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE,
        INVALID_HANDLE_VALUE, LocalFree, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        EqualSid, GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeServerProcessId, PIPE_READMODE_MESSAGE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
            PeekNamedPipe, SetNamedPipeHandleState, WaitNamedPipeW,
        },
        Threading::{
            CreateEventW, GetCurrentProcess, INFINITE, OpenProcess, OpenProcessToken,
            PROCESS_QUERY_LIMITED_INFORMATION, WaitForSingleObject,
        },
    },
};

/// Pipe instances listening: connects waiting, as the socket's `listen(16)`.
const QS: usize = 16;
/// The pipe's buffers: to a client (over a second of 48 kHz stereo sound, as a Unix socket holds about half of one),
/// and from it.
const OUT: u32 = 512 << 10;
const IN: u32 = 64 << 10;
/// `len` is exact: the payload has no padding.
pub(super) const PAD: usize = 1;
/// The receive buffer beyond the protocol message: the count and 5 handles.
pub(super) const OVER: usize = 4 + 5 * 4;
/// How long `bind` waits for the clients of a server that is gone to let its pipe go: their receive wakes at once.
const LINGER: Duration = Duration::from_millis(100);
const PREFIX: &str = r"\\.\pipe\";

/// A received frame's texture.
pub type Handle = Kmt;
/// A texture to send.
pub type Ref<'a> = KmtRef<'a>;

/// A D3D11 texture's global (KMT) share handle, as `IDXGIResource::GetSharedHandle` gives it: a number, valid in every
/// process while the texture lives. It holds no reference and is never closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kmt(u32);

impl Kmt {
    pub fn from_raw(n: u32) -> Kmt {
        Kmt(n)
    }

    pub fn raw(&self) -> u32 {
        self.0
    }

    pub fn as_ref(&self) -> KmtRef<'_> {
        KmtRef(self.0, PhantomData)
    }
}

/// A borrowed [`Kmt`]: what it names lives as long as the borrow.
#[derive(Clone, Copy)]
pub struct KmtRef<'a>(u32, PhantomData<&'a Kmt>);

fn last() -> io::Error {
    io::Error::last_os_error()
}

fn code(e: &io::Error) -> u32 {
    e.raw_os_error().unwrap_or(0) as u32
}

fn denied(m: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, m)
}

/// The peer is gone (or this end was never connected).
fn broken(e: &io::Error) -> bool {
    matches!(
        code(e),
        ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED
    )
}

/// An overlapped operation's state, at an address of its own: the system writes it until the operation is over.
struct Op {
    o: *mut OVERLAPPED,
    ev: OwnedHandle,
}

impl Op {
    fn new() -> io::Result<Op> {
        // SAFETY: a manual-reset event without a name; the handle returned is ours
        let ev = unsafe {
            let h = CreateEventW(ptr::null(), 1, 0, ptr::null());
            if h.is_null() {
                return Err(last());
            }
            OwnedHandle::from_raw_handle(h)
        };
        let o = OVERLAPPED {
            hEvent: ev.as_raw_handle(),
            ..Default::default()
        };
        Ok(Op {
            o: Box::into_raw(Box::new(o)),
            ev,
        })
    }

    /// The operation's outcome on `h`, waiting until it is over: the bytes moved.
    fn end(&self, h: &OwnedHandle) -> io::Result<u32> {
        let mut n = 0;
        // SAFETY: `o` is this operation's, begun on `h`; `n` a valid out pointer
        match unsafe { GetOverlappedResult(h.as_raw_handle(), self.o, &mut n, 1) } {
            0 => Err(last()),
            _ => Ok(n),
        }
    }

    /// Takes the operation back; its outcome: `ERROR_OPERATION_ABORTED`, or what it did just before.
    fn cancel(&self, h: &OwnedHandle) -> io::Result<u32> {
        // SAFETY: `o` is this operation's, begun on `h`; it fails when the operation is over already
        unsafe { CancelIoEx(h.as_raw_handle(), self.o) };
        self.end(h)
    }
}

impl Drop for Op {
    fn drop(&mut self) {
        // SAFETY: from Box::into_raw in `new`; whoever began an operation ended it (`Conn`'s calls, `Inst`'s drop)
        drop(unsafe { Box::from_raw(self.o) });
    }
}

/// A process's `TOKEN_USER`, in a buffer aligned for it (the SID it points to is in the same buffer).
fn token_user(process: HANDLE) -> io::Result<Vec<u64>> {
    let mut t: HANDLE = ptr::null_mut();
    // SAFETY: `process` is a valid process handle; `t` receives a token handle we own
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut t) } == 0 {
        return Err(last());
    }
    // SAFETY: `t` was just returned to us open and is closed only by this OwnedHandle
    let t = unsafe { OwnedHandle::from_raw_handle(t) };
    let mut n = 0u32;
    // SAFETY: a size query: it fails with the size in `n`
    unsafe { GetTokenInformation(t.as_raw_handle(), TokenUser, ptr::null_mut(), 0, &mut n) };
    if n == 0 {
        return Err(last());
    }
    let mut b = vec![0u64; (n as usize).div_ceil(8)];
    let p = b.as_mut_ptr().cast();
    // SAFETY: `b` has at least `n` writable bytes, aligned for TOKEN_USER (8)
    match unsafe { GetTokenInformation(t.as_raw_handle(), TokenUser, p, n, &mut n) } {
        0 => Err(last()),
        _ => Ok(b),
    }
}

/// The SID inside a [`token_user`] buffer.
fn sid(b: &[u64]) -> *mut c_void {
    // SAFETY: `b` holds a TOKEN_USER that GetTokenInformation wrote at its start, aligned for it
    unsafe { (*(b.as_ptr().cast::<TOKEN_USER>())).User.Sid }
}

/// This process's user.
fn me() -> io::Result<Vec<u64>> {
    // SAFETY: the pseudo handle needs no closing and is always valid
    token_user(unsafe { GetCurrentProcess() })
}

/// This process's user's SID as text (`S-1-5-21-…`).
fn sid_text() -> io::Result<String> {
    let u = me()?;
    let mut s: *mut u16 = ptr::null_mut();
    // SAFETY: the SID points into `u`, alive for the call; `s` receives a LocalAlloc'd string freed below
    if unsafe { ConvertSidToStringSidW(sid(&u), &mut s) } == 0 {
        return Err(last());
    }
    // SAFETY: `s` is a NUL-terminated UTF-16 string the call allocated; read up to the NUL, then freed once
    Ok(unsafe {
        let n = (0..).take_while(|&i| *s.add(i) != 0).count();
        let t = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
        LocalFree(s.cast());
        t
    })
}

/// `\\.\pipe\x5desk-obs-<user SID>`: pipe names are the machine's, not the session's.
pub fn path() -> io::Result<PathBuf> {
    Ok(format!("{PREFIX}x5desk-obs-{}", sid_text()?).into())
}

/// `p` as a NUL-terminated pipe name. Anything else is refused: opening it would open that file.
fn name(p: &Path) -> io::Result<Vec<u16>> {
    let invalid = |m| Err(io::Error::new(io::ErrorKind::InvalidInput, m));
    let mut n: Vec<u16> = p.as_os_str().encode_wide().collect();
    let pre: Vec<u16> = PREFIX.encode_utf16().collect();
    if !n.starts_with(&pre) || n.len() == pre.len() {
        return invalid(r"not a pipe name (\\.\pipe\…)");
    }
    if n.len() > 256 {
        return invalid("pipe name too long");
    }
    if n.contains(&0) {
        return invalid("NUL in the pipe name");
    }
    n.push(0);
    Ok(n)
}

/// Opens a listening instance of the pipe `n`: `NotFound` while nobody serves it, `WouldBlock` while none is free.
fn open(n: &[u16]) -> io::Result<OwnedHandle> {
    // the server may see who we are, not act as us
    let fl = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
    let rw = GENERIC_READ | GENERIC_WRITE;
    // SAFETY: `n` is NUL-terminated and alive for the call; the handle returned is ours
    let h = unsafe {
        CreateFileW(
            n.as_ptr(),
            rw,
            0,
            ptr::null(),
            OPEN_EXISTING,
            fl,
            ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        let e = last();
        return Err(match code(&e) {
            ERROR_PIPE_BUSY => io::ErrorKind::WouldBlock.into(),
            _ => e,
        });
    }
    // SAFETY: just opened for us, closed only by this OwnedHandle
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

/// Fails unless the process serving `h` runs as this user.
fn ours(h: &OwnedHandle) -> io::Result<()> {
    let mut pid = 0u32;
    // SAFETY: `h` is a connected client end; `pid` a valid out pointer
    if unsafe { GetNamedPipeServerProcessId(h.as_raw_handle(), &mut pid) } == 0 {
        return Err(last());
    }
    let them = || {
        // SAFETY: no pointers; the handle returned, if any, is ours to close
        let p = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if p.is_null() {
            return Err(last());
        }
        // SAFETY: just opened for us, closed only by this OwnedHandle
        token_user(unsafe { OwnedHandle::from_raw_handle(p) }.as_raw_handle())
    };
    let them = them().map_err(|e| match code(&e) {
        ERROR_ACCESS_DENIED => denied(format!(
            "can't check who serves it (process {pid}): if X5Desk runs as administrator, run OBS so too"
        )),
        _ => e,
    })?;
    let us = me()?;
    // SAFETY: both SIDs point into buffers alive for the call
    match unsafe { EqualSid(sid(&them), sid(&us)) } {
        0 => Err(denied(format!("another user serves it (process {pid})"))),
        _ => Ok(()),
    }
}

/// A security descriptor that lets this user in and nobody else.
struct Sd(PSECURITY_DESCRIPTOR);

impl Sd {
    fn new() -> io::Result<Sd> {
        let s: Vec<u16> = OsString::from(format!("D:P(A;;GA;;;{})", sid_text()?))
            .encode_wide()
            .chain([0])
            .collect();
        let (r, mut sd) = (SDDL_REVISION_1, ptr::null_mut());
        // SAFETY: `s` is NUL-terminated and alive for the call; `sd` receives a LocalAlloc'd descriptor, ours to free
        match unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                s.as_ptr(),
                r,
                &mut sd,
                ptr::null_mut(),
            )
        } {
            0 => Err(last()),
            _ => Ok(Sd(sd)),
        }
    }
}

impl Drop for Sd {
    fn drop(&mut self) {
        // SAFETY: allocated by the conversion in `new`, freed once
        unsafe { LocalFree(self.0) };
    }
}

/// A listening pipe instance: its ConnectNamedPipe, over at once (`now`: a client was quicker) or under way.
struct Inst {
    /// None once taken
    h: Option<OwnedHandle>,
    op: Op,
    now: bool,
}

impl Inst {
    /// `first`: `ERROR_ACCESS_DENIED` if the pipe exists.
    fn new(n: &[u16], sd: &Sd, first: bool) -> io::Result<Inst> {
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let one = if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
        let mode =
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        // SAFETY: `n` is NUL-terminated, `sa` and its descriptor alive for the call; the handle returned is ours
        let h = unsafe {
            CreateNamedPipeW(
                n.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | one,
                mode,
                PIPE_UNLIMITED_INSTANCES,
                OUT,
                IN,
                0,
                &sa,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(last());
        }
        // SAFETY: just made for us, closed only by this OwnedHandle
        let h = unsafe { OwnedHandle::from_raw_handle(h) };
        let op = Op::new()?;
        // SAFETY: `op.o` stays where it is until the operation is over (`taken`, or this value's drop)
        let now = unsafe { ConnectNamedPipe(h.as_raw_handle(), op.o) } != 0 || {
            let e = last();
            match code(&e) {
                ERROR_IO_PENDING => false,
                // connected between the two calls, and maybe gone again: its first receive says so
                ERROR_PIPE_CONNECTED | ERROR_NO_DATA => true,
                _ => return Err(e),
            }
        };
        Ok(Inst {
            h: Some(h),
            op,
            now,
        })
    }

    /// The instance's handle once a client connected; never waits.
    fn taken(&mut self) -> Option<OwnedHandle> {
        let h = self.h.as_ref()?;
        let mut n = 0;
        // SAFETY: `op.o` is the connect's, begun on `h`; `n` a valid out pointer
        let on = self.now
            || unsafe { GetOverlappedResult(h.as_raw_handle(), self.op.o, &mut n, 0) } != 0
            || code(&last()) != ERROR_IO_INCOMPLETE;
        on.then(|| self.h.take()).flatten()
    }
}

impl Drop for Inst {
    fn drop(&mut self) {
        if let Some(h) = self.h.as_ref().filter(|_| !self.now) {
            let _ = self.op.cancel(h);
        }
    }
}

/// The listening instances; dropped, the name goes with the last handle on the pipe.
pub(super) struct Listener {
    n: Vec<u16>,
    sd: Sd,
    /// None: couldn't be made, tried again at the next accept
    l: RefCell<Vec<Option<Inst>>>,
}

// SAFETY: the descriptor and the operations' state are plain allocations of its own, the handles the process's
unsafe impl Send for Listener {}

impl Listener {
    /// Makes the pipe `p`; `AddrInUse` while another server holds it.
    pub(super) fn bind(p: &Path) -> io::Result<Self> {
        let (n, sd, t) = (name(p)?, Sd::new()?, Instant::now());
        let first = loop {
            match Inst::new(&n, &sd, true) {
                Err(e) if code(&e) == ERROR_ACCESS_DENIED => {}
                r => break r?,
            }
            // a server that listens has an instance to connect to; what is left of one that is gone, held by its
            // clients, has none. SAFETY: `n` is NUL-terminated and alive for the call, which waits 1 ms at most and
            // connects nothing
            if unsafe { WaitNamedPipeW(n.as_ptr(), 1) } != 0 || t.elapsed() >= LINGER {
                let m = "another X5Desk serves OBS";
                return Err(io::Error::new(io::ErrorKind::AddrInUse, m));
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let mut l = vec![Some(first)];
        l.resize_with(QS, || Inst::new(&n, &sd, false).ok());
        Ok(Self {
            n,
            sd,
            l: RefCell::new(l),
        })
    }

    /// The next waiting connection; never blocks.
    pub(super) fn accept(&self) -> Option<Conn> {
        for s in self.l.borrow_mut().iter_mut() {
            let h = s.as_mut().and_then(Inst::taken);
            if h.is_some() || s.is_none() {
                *s = Inst::new(&self.n, &self.sd, false).ok();
            }
            if let Some(c) = h.and_then(|h| Conn::new(h).ok()) {
                return Some(c);
            }
        }
        None
    }
}

/// One end of a connection, for one thread at a time.
pub(super) struct Conn {
    h: OwnedHandle,
    tx: Op,
    rx: Op,
}

// SAFETY: as Listener's
unsafe impl Send for Conn {}

impl Conn {
    fn new(h: OwnedHandle) -> io::Result<Self> {
        Ok(Self {
            h,
            tx: Op::new()?,
            rx: Op::new()?,
        })
    }

    /// Never waits: `NotFound` while nobody serves the pipe, `WouldBlock` while no instance listens (a hung app).
    pub(super) fn connect(p: &Path) -> io::Result<Self> {
        let h = open(&name(p)?)?;
        ours(&h)?;
        // a client's end starts in byte mode
        let (m, no) = (PIPE_READMODE_MESSAGE, ptr::null());
        // SAFETY: `h` is a pipe opened for writing; `m` alive for the call
        if unsafe { SetNamedPipeHandleState(h.as_raw_handle(), &m, no, no) } == 0 {
            return Err(last());
        }
        Self::new(h)
    }

    /// One message of `parts` with the textures `h`; never blocks (a full pipe: `WouldBlock`, nothing of it sent).
    pub(super) fn send(&self, parts: &[&[u8]; 3], h: &[Ref<'_>]) -> io::Result<()> {
        let mut m =
            Vec::with_capacity(4 + 4 * h.len() + parts.iter().map(|p| p.len()).sum::<usize>());
        m.extend_from_slice(&(h.len() as u32).to_ne_bytes());
        h.iter()
            .for_each(|h| m.extend_from_slice(&h.0.to_ne_bytes()));
        parts.iter().for_each(|p| m.extend_from_slice(p));
        // SAFETY: `m` and `tx.o` outlive the operation: it is over, or taken back below, before this returns
        let ok = unsafe {
            WriteFile(
                self.h.as_raw_handle(),
                m.as_ptr(),
                m.len() as u32,
                ptr::null_mut(),
                self.tx.o,
            )
        };
        let r = match ok {
            0 => {
                let e = last();
                match code(&e) {
                    // it waits for room: not here
                    ERROR_IO_PENDING => self.tx.cancel(&self.h).map(drop),
                    _ => Err(e),
                }
            }
            _ => Ok(()),
        };
        r.map_err(|e| match code(&e) {
            ERROR_OPERATION_ABORTED => io::ErrorKind::WouldBlock.into(),
            _ if broken(&e) => io::ErrorKind::BrokenPipe.into(),
            _ => e,
        })
    }

    /// One message into `b`, its textures into `h`: where `Hdr` and the payload are in `b`, and how many textures
    /// came. `UnexpectedEof` once the peer is gone and all it sent is read.
    pub(super) fn recv(
        &self,
        b: &mut [u8],
        h: &mut [Option<Handle>; 5],
        w: Wait,
    ) -> io::Result<(Range<usize>, usize)> {
        *h = [None; 5];
        let n = self.read(b, w).map_err(|e| match code(&e) {
            _ if broken(&e) => io::ErrorKind::UnexpectedEof.into(),
            ERROR_MORE_DATA => bad("message too large"),
            _ => e,
        })? as usize;
        let u = |i: usize| -> io::Result<u32> { super::read(&b[..n][(4 * i).min(n)..]) };
        let k = u(0)? as usize;
        if k > h.len() {
            return Err(bad("not an X5Desk OBS message"));
        }
        for (i, h) in h.iter_mut().take(k).enumerate() {
            *h = Some(Kmt(u(1 + i)?));
        }
        Ok((4 + 4 * k..n, k))
    }

    /// The next pipe message into `b`: its length.
    fn read(&self, b: &mut [u8], w: Wait) -> io::Result<u32> {
        let h = self.h.as_raw_handle();
        // nothing there: no read begun and taken back at every poll
        if let Wait::Now = w {
            let (mut n, no) = (0, ptr::null_mut());
            // SAFETY: only `n` is written
            if unsafe { PeekNamedPipe(h, ptr::null_mut(), 0, no, &mut n, no) } == 0 {
                return Err(last());
            }
            if n == 0 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        // a deadline past what `Instant` holds is none: wait for ever
        let end = match w {
            Wait::Now => Some(Instant::now()),
            Wait::For(t) => Instant::now().checked_add(t),
            Wait::Ever => None,
        };
        // SAFETY: `b` and `rx.o` outlive the operation: it is over, or taken back below, before this returns
        if unsafe {
            ReadFile(
                h,
                b.as_mut_ptr(),
                b.len() as u32,
                ptr::null_mut(),
                self.rx.o,
            )
        } == 0
        {
            let e = last();
            if code(&e) != ERROR_IO_PENDING {
                return Err(e);
            }
            loop {
                let left = end.map(|e| e.saturating_duration_since(Instant::now()));
                let ms = left.map_or(INFINITE, |t| {
                    t.as_nanos().div_ceil(1_000_000).min(INFINITE as u128 - 1) as u32
                });
                // SAFETY: the read's own event
                if unsafe { WaitForSingleObject(self.rx.ev.as_raw_handle(), ms) } != WAIT_TIMEOUT {
                    break;
                }
                // a wait may end up to a timer tick early
                if ms == 0 {
                    return self.rx.cancel(&self.h).map_err(|e| match (code(&e), w) {
                        (ERROR_OPERATION_ABORTED, Wait::Now) => io::ErrorKind::WouldBlock.into(),
                        (ERROR_OPERATION_ABORTED, _) => io::ErrorKind::TimedOut.into(),
                        _ => e,
                    });
                }
            }
        }
        self.rx.end(&self.h)
    }
}

/// Without GPU textures: a handle here is a number no one opens. This file also goes into the plugin.
#[cfg(test)]
mod obs_win {
    use super::super::{Client, HELLO, Hdr, MAGIC, MAX, Msg, Server, VERSION, as_bytes, bytes};
    use super::*;
    use io::ErrorKind;

    const W: Option<Duration> = Some(Duration::from_millis(500));

    /// A test pipe's name, never the user's.
    fn pipe(what: &str) -> PathBuf {
        format!("{PREFIX}x5desk-test-{what}-{}", std::process::id()).into()
    }

    /// A connection's server and client ends in this process.
    fn pair(l: &Listener, p: &Path) -> (Conn, Conn) {
        let c = Conn::connect(p).unwrap();
        (l.accept().expect("no connect"), c)
    }

    fn hello() -> Hdr {
        Hdr {
            magic: MAGIC,
            ver: VERSION,
            kind: HELLO,
            fds: 0,
            src: 0,
            len: 0,
        }
    }

    /// The error kind of one receive on `c`.
    fn rx_err(c: &Conn, w: Wait) -> Option<ErrorKind> {
        let (mut b, mut h) = ([0u64; 64], Default::default());
        c.recv(as_bytes(&mut b), &mut h, w).err().map(|e| e.kind())
    }

    /// `m` as one pipe message from `c`'s end, whatever it holds.
    fn raw(c: &Conn, m: &[u8]) {
        let mut n = 0;
        let ok = unsafe {
            WriteFile(
                c.h.as_raw_handle(),
                m.as_ptr(),
                m.len() as u32,
                &mut n,
                c.tx.o,
            )
        };
        assert_ne!(ok, 0, "{}", last());
    }

    /// A full pipe refuses a message whole, for as long as it is full, and loses none it took; once read, it takes
    /// messages again. Handles come as they were sent, with their own message.
    #[test]
    fn full_pipe() {
        let p = pipe("full");
        let l = Listener::bind(&p).unwrap();
        let (s, c) = pair(&l, &p);
        let big = vec![7u8; 60_000];
        let msg = |i: u32| {
            let t = [Kmt(i), Kmt(!i)];
            s.send(
                &[&i.to_ne_bytes(), &[0; 12], &big],
                &t.each_ref().map(Kmt::as_ref),
            )
        };
        let mut n = 0;
        let e = loop {
            match msg(n) {
                Ok(()) => n += 1,
                Err(e) => break e,
            }
            assert!(n < 100, "never full");
        };
        assert_eq!(e.kind(), ErrorKind::WouldBlock);
        assert!(n >= OUT / 60_100, "{n} messages");
        for _ in 0..3 {
            assert_eq!(msg(1000).unwrap_err().kind(), ErrorKind::WouldBlock);
        }
        let mut b = vec![0u64; 60_100 / 8 + 1];
        let b = as_bytes(&mut b);
        let mut h = Default::default();
        for i in 0..n {
            let (r, k) = c.recv(b, &mut h, Wait::Now).unwrap();
            assert_eq!((r.len(), k), (16 + big.len(), 2), "message {i}");
            assert_eq!(b[r.start..][..4], i.to_ne_bytes());
            assert_eq!(h[..3], [Some(Kmt(i)), Some(Kmt(!i)), None]);
            assert!(b[r.start + 16..r.end].iter().all(|&x| x == 7));
        }
        assert_eq!(rx_err(&c, Wait::Now), Some(ErrorKind::WouldBlock));
        msg(n).unwrap();
        assert!(c.recv(b, &mut h, Wait::Now).is_ok());
        println!("{n} messages of 60 kB, then WouldBlock");
    }

    /// A peer that went: its last messages still come, then `UnexpectedEof` whatever the wait; a send is `BrokenPipe`.
    #[test]
    fn dead_peer() {
        let p = pipe("dead");
        let l = Listener::bind(&p).unwrap();
        for server in [false, true] {
            let (s, c) = pair(&l, &p);
            let (gone, left) = if server { (s, c) } else { (c, s) };
            gone.send(&[&[1; 16], &[], &[]], &[]).unwrap();
            drop(gone);
            assert_eq!(rx_err(&left, Wait::Now), None);
            for w in [Wait::Now, Wait::For(Duration::from_secs(5)), Wait::Ever] {
                let t = Instant::now();
                assert_eq!(rx_err(&left, w), Some(ErrorKind::UnexpectedEof));
                assert!(t.elapsed() < Duration::from_secs(1));
            }
            let e = left.send(&[&[0; 16], &[], &[]], &[]).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::BrokenPipe, "{e}");
        }
        // one waiting in a receive wakes
        let (s, c) = pair(&l, &p);
        let t = std::thread::spawn(move || rx_err(&c, Wait::For(Duration::from_secs(10))));
        std::thread::sleep(Duration::from_millis(50));
        let t0 = Instant::now();
        drop(s);
        assert_eq!(t.join().unwrap(), Some(ErrorKind::UnexpectedEof));
        assert!(t0.elapsed() < Duration::from_secs(2));
    }

    /// The backlog: [`QS`] connects wait, the next is `WouldBlock`, and an accept makes room. Clients that left before
    /// their accept come as connections that end at once.
    #[test]
    fn connect_full() {
        let p = pipe("backlog");
        assert_eq!(
            Conn::connect(&p).err().map(|e| e.kind()),
            Some(ErrorKind::NotFound)
        );
        let l = Listener::bind(&p).unwrap();
        assert!(l.accept().is_none());
        let q: Vec<_> = (0..QS).map(|_| Conn::connect(&p).unwrap()).collect();
        let busy = || Conn::connect(&p).err().map(|e| e.kind());
        assert_eq!(busy(), Some(ErrorKind::WouldBlock));
        drop(q);
        let s: Vec<_> = std::iter::from_fn(|| l.accept()).collect();
        assert_eq!(s.len(), QS);
        assert!(
            s.iter()
                .all(|s| rx_err(s, Wait::Now) == Some(ErrorKind::UnexpectedEof))
        );
        pair(&l, &p);
        drop((s, l));
        assert_eq!(busy(), Some(ErrorKind::NotFound));
    }

    /// A second server is refused, with instances free and with all taken, and takes none of the first one's clients.
    /// (Wine 11.23 ignores FILE_FLAG_FIRST_PIPE_INSTANCE: this fails there.)
    #[test]
    fn second() {
        let p = pipe("second");
        let l = Listener::bind(&p).unwrap();
        let no = || Listener::bind(&p).err().map(|e| e.kind());
        assert_eq!(no(), Some(ErrorKind::AddrInUse));
        let q: Vec<_> = (0..QS).map(|_| Conn::connect(&p).unwrap()).collect();
        assert_eq!(no(), Some(ErrorKind::AddrInUse));
        assert_eq!(std::iter::from_fn(|| l.accept()).count(), q.len());
        pair(&l, &p);
    }

    /// Killed, not closed: a client process of this test's, ended by TerminateProcess while it holds a frame, leaves
    /// as one that closed; its server sees it at the next poll.
    #[test]
    fn killed() {
        const PIPE: &str = "X5DESK_TEST_KILLED";
        if let Some(p) = std::env::var_os(PIPE) {
            let mut c = Client::connect(Path::new(&p), 1, &[]).unwrap();
            while !matches!(c.recv(W).unwrap(), Msg::Frame { .. }) {}
            println!("got it");
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
        use std::{
            io::{BufRead, BufReader},
            process::{Command, Stdio},
        };
        let p = pipe("killed");
        let mut srv = Server::bind(&p).unwrap();
        srv.add(1, "360");
        let mut kid = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg(std::thread::current().name().unwrap())
            .env(PIPE, &p)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let t = Instant::now();
        while !srv.watched(1) {
            assert!(t.elapsed() < Duration::from_secs(20), "no client");
            srv.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        let f = super::super::Frame::default();
        assert_eq!(srv.frame(1, &f, &[Kmt(7).as_ref()], None), 1);
        let out = BufReader::new(kid.stdout.take().unwrap());
        assert!(out.lines().any(|l| l.unwrap().ends_with("got it")));
        assert!(!srv.poll() && srv.busy(1, 0));
        kid.kill().unwrap();
        kid.wait().unwrap();
        assert!(srv.poll());
        assert!(!srv.watched(1) && !srv.busy(1, 0));
    }

    /// Stop and Go live again at once: the name is free as soon as the server is gone, also while a client still has
    /// its end open for a moment. One that never lets go keeps it, and `bind` says so without waiting long.
    #[test]
    fn rebind() {
        let p = pipe("rebind");
        for i in 0..50 {
            drop(Server::bind(&p).unwrap_or_else(|e| panic!("round {i}: {e}")));
        }
        for i in 0..20 {
            let mut s = Server::bind(&p).unwrap_or_else(|e| panic!("round {i}: {e}"));
            let mut c = Client::connect(&p, 0, &[]).unwrap();
            s.poll();
            // as the plugin's thread: in a receive, and dropped at its end
            let t = std::thread::spawn(move || while c.recv(None).is_ok() {});
            drop(s);
            drop(Server::bind(&p).unwrap_or_else(|e| panic!("round {i}, a client left: {e}")));
            t.join().unwrap();
        }
    }

    /// A message too large for the receiver's buffer, one of no bytes, one shorter than its handles or the header, one
    /// with too many handles or another version: each an error, never a wrong message.
    #[test]
    fn bad_msg() {
        let p = pipe("bad");
        let l = Listener::bind(&p).unwrap();
        let (s, c) = pair(&l, &p);
        let (mut b, mut h) = ([0u64; 64], Default::default());
        let b = as_bytes(&mut b);
        let ok = [&0u32.to_ne_bytes()[..], bytes(&hello())].concat();
        let old = Hdr { ver: 9, ..hello() };
        let long = Hdr { len: 5, ..hello() };
        for (what, m) in [
            ("nothing", vec![]),
            ("half a count", vec![0, 0]),
            ("a count alone", 0u32.to_ne_bytes().to_vec()),
            ("6 handles", [&6u32.to_ne_bytes()[..], &[0; 64]].concat()),
            (
                "fewer than it says",
                [&5u32.to_ne_bytes()[..], &[0; 16]].concat(),
            ),
            ("half a header", ok[..12].to_vec()),
            ("another version", [&[0; 4][..], bytes(&old)].concat()),
            (
                "a length past its end",
                [&[0; 4][..], bytes(&long)].concat(),
            ),
            ("a byte more", [&ok[..], &[0]].concat()),
            ("too large", vec![0; 513]),
        ] {
            raw(&s, &m);
            let w = Wait::For(Duration::from_millis(500));
            let e = super::super::recv(&c, b, &mut h, w).err().map(|e| e.kind());
            assert_eq!(e, Some(ErrorKind::InvalidData), "{what}");
            // what is left of a message cut off comes as an error too: the caller drops the connection
            while c.recv(b, &mut h, Wait::Now).is_ok() {}
        }
        // the server drops a client that sends more than a hello may hold, and keeps the others
        drop((s, c, l));
        let mut srv = Server::bind(&p).unwrap();
        let c = Conn::connect(&p).unwrap();
        let mut d = Client::connect(&p, 0, &[]).unwrap();
        raw(&c, &vec![0; MAX]);
        assert!(srv.poll());
        assert_eq!((srv.cl.len(), srv.clients(0)), (1, 1));
        assert!(matches!(d.recv(W).unwrap(), Msg::Hello(_)));
        assert_eq!(rx_err(&c, Wait::Now), Some(ErrorKind::UnexpectedEof));
    }

    #[test]
    fn wait() {
        let p = pipe("wait");
        let mut srv = Server::bind(&p).unwrap();
        srv.add(1, "360");
        let mut c = Client::connect(&p, 1, &[]).unwrap();
        srv.poll();
        // a deadline past what `Instant` holds: no overflow panic, and the hello waiting comes
        assert!(matches!(
            c.recv(Some(Duration::MAX)).unwrap(),
            Msg::Hello(_)
        ));
        // never early, and a message that comes meanwhile ends it
        for us in [300, 1000, 20_000] {
            let (d, t) = (Duration::from_micros(us), Instant::now());
            let e = c.recv(Some(d)).err().map(|e| e.kind());
            assert_eq!(e, Some(ErrorKind::TimedOut));
            assert!(t.elapsed() >= d);
        }
        let t = std::thread::spawn(move || {
            matches!(
                c.recv(Some(Duration::from_secs(10))),
                Ok(Msg::Audio { ts: 5, .. })
            )
        });
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(srv.audio(1, 5, 48000, 1, &[0.5; 3]), 1);
        assert!(t.join().unwrap());
    }

    /// Only pipe names: a file's path is never opened, nor made.
    #[test]
    fn names() {
        let f = std::env::temp_dir().join(format!("x5desk-obs-win-{}", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        let long = format!("{PREFIX}{}", "a".repeat(256));
        for p in [
            f.as_path(),
            Path::new(""),
            Path::new(PREFIX),
            Path::new("x5desk"),
            Path::new(&long),
            Path::new("\\\\.\\pipe\\x5desk\0x"),
        ] {
            let e = Server::bind(p).err().map(|e| e.kind());
            assert_eq!(e, Some(ErrorKind::InvalidInput), "{p:?}");
            let e = Client::connect(p, 0, &[]).err().map(|e| e.kind());
            assert_eq!(e, Some(ErrorKind::InvalidInput), "{p:?}");
        }
        std::fs::remove_file(&f).unwrap();
        let d = path().unwrap().into_os_string().into_string().unwrap();
        assert!(d.starts_with(r"\\.\pipe\x5desk-obs-S-1-"), "{d}");
        name(Path::new(&d)).unwrap();
    }
}

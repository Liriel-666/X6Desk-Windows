//! The OBS frame protocol's transport on macOS (`wire` in `obs.rs`): Mach messages in the user's bootstrap namespace,
//! by default under the service name `io.github.anlumo.x5desk.obs`.
//! - The app checks the name in and holds the service port S. A client makes its receive port R and the server's
//!   per-client port P (receive and send), and sends CONNECT to S: a send right to R and P's receive right. Then the
//!   server sends to R and receives on P, the client the other way round; R and P are each one connection's own.
//! - Every protocol message is complex: header, body, one port descriptor per handle (sent COPY_SEND, received as an
//!   owned send right, [`Port`]), then [`Hdr`] and the payload, padded to 4 bytes.
//! - Sends never block (timeout 0): a full queue is `WouldBlock`, after the rights the kernel handed back are freed.
//!   Queues hold 16 connects on S, 64 messages on R and on P.
//! - A peer's death is a no-senders notification on the connection's own receive port (R or P), and
//!   `MACH_SEND_INVALID_DEST` on a send to it. No dead-name requests: the clients in one process share S's name.
//!
//! Copyright 2026 Andreas Monitzer. This file alone is available under the PolyForm Noncommercial License 1.0.0
//! (as all of x5desk) or, at your option, the GNU General Public License, version 2 or any later version: the GPL'd
//! OBS plugin (`crates/obs`) compiles it in. SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 OR GPL-2.0-or-later
//!
//! [`Hdr`]: super::Hdr

use super::{MAGIC, Wait, bad};
use mach2::{
    bootstrap::{
        BOOTSTRAP_MAX_NAME_LEN, BOOTSTRAP_NOT_PRIVILEGED, BOOTSTRAP_SERVICE_ACTIVE,
        BOOTSTRAP_UNKNOWN_SERVICE, bootstrap_check_in, bootstrap_look_up, bootstrap_port,
        bootstrap_strerror,
    },
    kern_return::kern_return_t,
    mach_port::{mach_port_construct, mach_port_deallocate, mach_port_mod_refs},
    mach_types::ipc_space_t,
    message::{
        MACH_MSG_MASK, MACH_MSG_PORT_DESCRIPTOR, MACH_MSG_SUCCESS, MACH_MSG_TYPE_COPY_SEND,
        MACH_MSG_TYPE_MAKE_SEND, MACH_MSG_TYPE_MAKE_SEND_ONCE, MACH_MSG_TYPE_MOVE_RECEIVE,
        MACH_MSG_TYPE_MOVE_SEND, MACH_MSGH_BITS, MACH_MSGH_BITS_COMPLEX, MACH_RCV_BODY_ERROR,
        MACH_RCV_HEADER_ERROR, MACH_RCV_MSG, MACH_RCV_TIMED_OUT, MACH_RCV_TIMEOUT,
        MACH_RCV_TOO_LARGE, MACH_SEND_INVALID_DEST, MACH_SEND_MSG, MACH_SEND_TIMED_OUT,
        MACH_SEND_TIMEOUT, mach_msg, mach_msg_body_t, mach_msg_destroy, mach_msg_header_t,
        mach_msg_id_t, mach_msg_port_descriptor_t, mach_msg_return_t, mach_msg_type_name_t,
        mach_msg_type_number_t,
    },
    notify::{MACH_NOTIFY_DEAD_NAME, MACH_NOTIFY_NO_SENDERS, MACH_NOTIFY_SEND_ONCE},
    port::{
        MACH_PORT_DEAD, MACH_PORT_NULL, MACH_PORT_RIGHT_RECEIVE, MPO_INSERT_SEND_RIGHT, MPO_QLIMIT,
        mach_port_limits_t, mach_port_mscount_t, mach_port_name_t, mach_port_options_t,
        mach_port_t, mach_port_type_t,
    },
    traps::mach_task_self,
};
use std::{
    ffi::{CStr, CString, c_int},
    io,
    marker::PhantomData,
    ops::Range,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
    time::{Duration, Instant},
};

// mach2 0.6 lacks these (libSystem, <mach/mach_port.h>)
unsafe extern "C" {
    fn mach_port_set_attributes(
        task: ipc_space_t,
        name: mach_port_name_t,
        flavor: c_int,
        info: *mut c_int,
        count: mach_msg_type_number_t,
    ) -> kern_return_t;
    fn mach_port_request_notification(
        task: ipc_space_t,
        name: mach_port_name_t,
        msgid: mach_msg_id_t,
        sync: mach_port_mscount_t,
        notify: mach_port_t,
        notify_poly: mach_msg_type_name_t,
        previous: *mut mach_port_t,
    ) -> kern_return_t;
    fn mach_port_type(
        task: ipc_space_t,
        name: mach_port_name_t,
        ptype: *mut mach_port_type_t,
    ) -> kern_return_t;
}
const MACH_PORT_LIMITS_INFO: c_int = 1;
const MACH_PORT_TYPE_RECEIVE: mach_port_type_t = 1 << 17;

/// A protocol message's `msgh_id`.
const MSG: mach_msg_id_t = MAGIC as mach_msg_id_t;
/// A client's CONNECT to S: `[R make-send, P move-receive]`, nothing inline.
const CONNECT: mach_msg_id_t = u32::from_le_bytes(*b"X5CN") as mach_msg_id_t;
/// Header and body of a complex message.
const BASE: usize = 28;
/// A port descriptor.
const DESC: usize = 12;
/// Queue limits: S (connects waiting, as the socket's `listen(16)`), R and P (messages).
const QS: u32 = 16;
const QC: u32 = 64;
/// `msgh_size` is a multiple of 4: `len` may be short of the payload by up to 3.
pub(super) const PAD: usize = 4;
/// The receive buffer beyond the protocol message: header and body, 5 descriptors, padding, the largest trailer.
pub(super) const OVER: usize = BASE + 5 * DESC + 3 + 68;

/// A received frame's plane or sync.
pub type Handle = Port;
/// A plane or sync to send.
pub type Ref<'a> = PortRef<'a>;

fn task() -> ipc_space_t {
    unsafe { mach_task_self() }
}

fn err(kr: kern_return_t) -> String {
    let s = unsafe { CStr::from_ptr(libc::mach_error_string(kr)) };
    format!("{} ({kr:#x})", s.to_string_lossy())
}

/// `what` failed with `kr`: not a sign the peer is gone.
fn fail(what: &str, kr: kern_return_t) -> io::Error {
    io::Error::other(format!("{what}: {}", err(kr)))
}

/// A bootstrap call failed with `kr`.
fn bs_fail(what: &str, kr: kern_return_t) -> io::Error {
    let s = unsafe { CStr::from_ptr(bootstrap_strerror(kr)) };
    io::Error::other(format!("{what}: {} ({kr})", s.to_string_lossy()))
}

/// One uref of a send right (or of the dead name it became). Drop: `mach_port_deallocate`.
pub struct Port(mach_port_name_t);

impl Port {
    /// # Safety
    /// `n` is a send right (or dead name) whose uref the caller hands over.
    pub unsafe fn from_raw(n: mach_port_name_t) -> Port {
        Port(n)
    }

    pub fn raw(&self) -> mach_port_name_t {
        self.0
    }

    pub fn as_ref(&self) -> PortRef<'_> {
        PortRef(self.0, PhantomData)
    }

    /// The name, no longer released here.
    fn into_raw(self) -> mach_port_name_t {
        std::mem::ManuallyDrop::new(self).0
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        if self.0 != MACH_PORT_NULL && self.0 != MACH_PORT_DEAD {
            unsafe { mach_port_deallocate(task(), self.0) };
        }
    }
}

/// A borrowed send right, sent COPY_SEND.
#[derive(Clone, Copy)]
pub struct PortRef<'a>(mach_port_name_t, PhantomData<&'a Port>);

impl PortRef<'_> {
    pub fn raw(self) -> mach_port_name_t {
        self.0
    }
}

/// A receive right. Drop: `mach_port_mod_refs(RECEIVE, -1)`; never `mach_port_destruct` with a send delta: in one
/// task (the tests) a peer's send right shares the name.
struct Recv(mach_port_name_t);

impl Drop for Recv {
    fn drop(&mut self) {
        unsafe { mach_port_mod_refs(task(), self.0, MACH_PORT_RIGHT_RECEIVE, -1) };
    }
}

fn qlimit(n: mach_port_name_t, q: u32) -> io::Result<()> {
    let mut v = q as c_int;
    match unsafe { mach_port_set_attributes(task(), n, MACH_PORT_LIMITS_INFO, &mut v, 1) } {
        0 => Ok(()),
        kr => Err(fail("mach_port_set_attributes", kr)),
    }
}

/// A no-senders notification on receive right `n`, sent to `n` itself (id 70). `sync` 0 fires at once if `n` has no
/// senders now; 1 only after a send right was made and all are gone.
fn nosenders(n: mach_port_name_t, sync: u32) -> io::Result<()> {
    let mut prev = MACH_PORT_NULL;
    let kr = unsafe {
        let o = MACH_MSG_TYPE_MAKE_SEND_ONCE;
        mach_port_request_notification(task(), n, MACH_NOTIFY_NO_SENDERS, sync, n, o, &mut prev)
    };
    if kr != 0 {
        return Err(fail("mach_port_request_notification", kr));
    }
    // a request that travelled with a moved receive right: its send-once right comes back
    if prev != MACH_PORT_NULL {
        unsafe { mach_port_deallocate(task(), prev) };
    }
    Ok(())
}

/// A receive right with queue limit `q`, and a send right of the same name if `send`.
fn construct(q: u32, send: bool) -> io::Result<mach_port_name_t> {
    let mut o = mach_port_options_t {
        flags: MPO_QLIMIT | if send { MPO_INSERT_SEND_RIGHT } else { 0 },
        mpl: mach_port_limits_t { mpl_qlimit: q },
        reserved: [0; 2],
    };
    let mut n = MACH_PORT_NULL;
    match unsafe { mach_port_construct(task(), &mut o, 0, &mut n) } {
        0 => Ok(n),
        kr => Err(fail("mach_port_construct", kr)),
    }
}

/// The service name in `p`'s bytes.
fn name(p: &Path) -> io::Result<CString> {
    let b = p.as_os_str().as_bytes();
    let invalid = |m| io::Error::new(io::ErrorKind::InvalidInput, m);
    if b.len() >= BOOTSTRAP_MAX_NAME_LEN as usize {
        return Err(invalid("Mach service name too long"));
    }
    CString::new(b).map_err(|_| invalid("NUL in the Mach service name"))
}

/// A complex message to `to` (COPY_SEND) with the port descriptors `d` (name, disposition) and `parts`, padded to 4.
fn build(
    to: mach_port_name_t,
    id: mach_msg_id_t,
    d: &[(mach_port_name_t, mach_msg_type_name_t)],
    parts: &[&[u8]],
) -> Vec<u32> {
    let size =
        (BASE + DESC * d.len() + parts.iter().map(|p| p.len()).sum::<usize>()).next_multiple_of(4);
    let mut m = vec![0u32; size / 4];
    let b = m.as_mut_ptr().cast::<u8>();
    let h = mach_msg_header_t {
        msgh_bits: MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, 0) | MACH_MSGH_BITS_COMPLEX,
        msgh_size: size as u32,
        msgh_remote_port: to,
        msgh_local_port: MACH_PORT_NULL,
        msgh_voucher_port: MACH_PORT_NULL,
        msgh_id: id,
    };
    let body = mach_msg_body_t {
        msgh_descriptor_count: d.len() as u32,
    };
    unsafe {
        b.cast::<mach_msg_header_t>().write_unaligned(h);
        b.add(24).cast::<mach_msg_body_t>().write_unaligned(body);
        for (i, &(n, disp)) in d.iter().enumerate() {
            let p = b.add(BASE + DESC * i).cast::<mach_msg_port_descriptor_t>();
            p.write_unaligned(mach_msg_port_descriptor_t::new(n, disp));
        }
        let mut o = BASE + DESC * d.len();
        for p in parts {
            ptr::copy_nonoverlapping(p.as_ptr(), b.add(o), p.len());
            o += p.len();
        }
    }
    m
}

/// Sends `m` with timeout 0. The result without the bits the kernel ORs in after a failed send.
fn send(m: &mut [u32]) -> mach_msg_return_t {
    let (h, n) = (m.as_mut_ptr().cast(), m.len() as u32 * 4);
    let o = MACH_SEND_MSG | MACH_SEND_TIMEOUT;
    unsafe { mach_msg(h, o, n, 0, MACH_PORT_NULL, 0, MACH_PORT_NULL) & !MACH_MSG_MASK }
}

/// One message on `port` into `b`; `ms` None waits for ever. The result without the extra bits.
fn rcv(port: mach_port_name_t, b: &mut [u8], ms: Option<u32>) -> mach_msg_return_t {
    debug_assert!((b.as_ptr() as usize).is_multiple_of(8));
    let opt = MACH_RCV_MSG | if ms.is_some() { MACH_RCV_TIMEOUT } else { 0 };
    let (h, n) = (b.as_mut_ptr().cast(), b.len() as u32);
    unsafe { mach_msg(h, opt, 0, n, port, ms.unwrap_or(0), MACH_PORT_NULL) & !MACH_MSG_MASK }
}

fn header(b: &[u8]) -> mach_msg_header_t {
    unsafe { b.as_ptr().cast::<mach_msg_header_t>().read_unaligned() }
}

/// The descriptor count of a received complex message (0 if it is not complex or has no body).
fn count(b: &[u8]) -> usize {
    let m = header(b);
    if m.msgh_bits & MACH_MSGH_BITS_COMPLEX == 0 || (m.msgh_size as usize) < BASE {
        return 0;
    }
    unsafe { b.as_ptr().add(24).cast::<u32>().read_unaligned() as usize }
}

fn desc(b: &[u8], i: usize) -> mach_msg_port_descriptor_t {
    unsafe {
        b.as_ptr()
            .add(BASE + DESC * i)
            .cast::<mach_msg_port_descriptor_t>()
            .read_unaligned()
    }
}

/// Frees every right a received message holds: the header's reply right and its descriptors' rights.
fn destroy(b: &mut [u8]) {
    unsafe { mach_msg_destroy(b.as_mut_ptr().cast()) }
}

/// Whether descriptor `i` of a received message is a port with disposition `disp`.
fn is(b: &[u8], i: usize, disp: mach_msg_type_name_t) -> bool {
    let d = desc(b, i);
    d.type_ as u32 == MACH_MSG_PORT_DESCRIPTOR && d.disposition as u32 == disp
}

/// Whether a live port is registered under `n` (a look-up; the send right it gives is released). Errors other than
/// "unknown" count as alive, so `bind` never waits behind a holder.
fn alive(n: &CStr) -> bool {
    let mut s = MACH_PORT_NULL;
    let kr = unsafe { bootstrap_look_up(bootstrap_port, n.as_ptr(), &mut s) };
    if kr == 0 && s != MACH_PORT_NULL && s != MACH_PORT_DEAD {
        drop(Port(s));
        return true;
    }
    kr != 0 && kr as u32 != BOOTSTRAP_UNKNOWN_SERVICE
}

/// The default service name: the app's bundle identifier plus `.obs`.
pub fn path() -> io::Result<PathBuf> {
    Ok("io.github.anlumo.x5desk.obs".into())
}

/// The service port S; dropped, launchd frees the name.
pub(super) struct Listener {
    s: Recv,
}

impl Listener {
    /// Checks the service name in; `AddrInUse` while another server (this process or another) holds it.
    pub(super) fn bind(p: &Path) -> io::Result<Self> {
        let n = name(p)?;
        let t = Instant::now();
        let s = loop {
            let mut s = MACH_PORT_NULL;
            let kr = unsafe { bootstrap_check_in(bootstrap_port, n.as_ptr(), &mut s) };
            match kr as u32 {
                0 => break s,
                // a holder that died is still listed for a moment: its look-up gives no live port
                BOOTSTRAP_NOT_PRIVILEGED | BOOTSTRAP_SERVICE_ACTIVE => {
                    if alive(&n) || t.elapsed() >= Duration::from_millis(50) {
                        let m = "another x5desk serves OBS";
                        return Err(io::Error::new(io::ErrorKind::AddrInUse, m));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                _ => return Err(bs_fail("bootstrap_check_in", kr)),
            }
        };
        let l = Self { s: Recv(s) };
        // a fresh check-in port takes 2
        qlimit(s, QS)?;
        Ok(l)
    }

    /// The next valid CONNECT waiting on S as a connection; never blocks. Drops invalid messages and connects whose
    /// client died before.
    pub(super) fn accept(&self) -> Option<Conn> {
        let mut b = [0u64; 16];
        let b = super::as_bytes(&mut b);
        loop {
            match rcv(self.s.0, b, Some(0)) {
                MACH_MSG_SUCCESS => {}
                MACH_RCV_BODY_ERROR => {
                    destroy(b);
                    continue;
                }
                // freed by the kernel (too large), or only the header came out
                MACH_RCV_TOO_LARGE | MACH_RCV_HEADER_ERROR => continue,
                _ => return None,
            }
            let m = header(b);
            let ok = m.msgh_id == CONNECT
                && m.msgh_size as usize == BASE + 2 * DESC
                && count(b) == 2
                && is(b, 0, MACH_MSG_TYPE_MOVE_SEND)
                && is(b, 1, MACH_MSG_TYPE_MOVE_RECEIVE)
                && m.msgh_remote_port == MACH_PORT_NULL;
            if !ok {
                destroy(b);
                continue;
            }
            let (r, p) = (Port(desc(b, 0).name), Recv(desc(b, 1).name));
            // R died while CONNECT waited: a dead in-transit send right arrives as MACH_PORT_DEAD
            if r.0 == MACH_PORT_DEAD || r.0 == MACH_PORT_NULL {
                continue;
            }
            // R is P (both rights merged into one name): the server would read its own replies, and an empty HELLO
            // passes for a client's, so `poll` would answer it for ever. Dropped, the send uref and the port go.
            if r.0 == p.0 {
                continue;
            }
            // the client's limit travelled with P; sync 0: a moved receive right's make-send count is 0, so sync 1
            // would never fire for a client that died with nothing queued on P
            if qlimit(p.0, QC).and_then(|_| nosenders(p.0, 0)).is_err() {
                continue;
            }
            return Some(Conn { to: r, from: p });
        }
    }
}

/// One end of a connection: sends to `to`, receives on `from` (server: R and P; client: P and R).
pub(super) struct Conn {
    to: Port,
    from: Recv,
}

impl Conn {
    /// Looks the service up and connects; never waits: `WouldBlock` while S is full (a hung app), `NotFound` while
    /// nobody serves the name.
    pub(super) fn connect(p: &Path) -> io::Result<Self> {
        let n = name(p)?;
        let mut s = MACH_PORT_NULL;
        let kr = unsafe { bootstrap_look_up(bootstrap_port, n.as_ptr(), &mut s) };
        match kr as u32 {
            // right after the server died look-up can give a dead port
            0 if s != MACH_PORT_NULL && s != MACH_PORT_DEAD => {}
            0 | BOOTSTRAP_UNKNOWN_SERVICE => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "x5desk isn't serving OBS",
                ));
            }
            _ => return Err(bs_fail("bootstrap_look_up", kr)),
        }
        let s = Port(s);
        let r = construct(QC, false)?;
        let p = construct(QC, true).inspect_err(|_| drop(Recv(r)))?;
        Self::handshake(s.into_raw(), r, p)
    }

    /// CONNECT over `s` (one send uref, used up): `r` (a receive right, this connection's) and `p` (a receive right
    /// with one send uref: the receive right goes to the server). On failure all three are released.
    fn handshake(
        s: mach_port_name_t,
        r: mach_port_name_t,
        p: mach_port_name_t,
    ) -> io::Result<Self> {
        let (s, r) = (Port(s), Recv(r));
        // `p`'s receive right and send right, when it is still ours
        let drop_p = |recv: bool| unsafe {
            if recv {
                mach_port_mod_refs(task(), p, MACH_PORT_RIGHT_RECEIVE, -1);
            }
            mach_port_deallocate(task(), p);
        };
        // sync 1: fires once CONNECT's send right was made and every send right is gone
        if let Err(e) = nosenders(r.0, 1) {
            drop_p(true);
            return Err(e);
        }
        let d = [
            (r.0, MACH_MSG_TYPE_MAKE_SEND),
            (p, MACH_MSG_TYPE_MOVE_RECEIVE),
        ];
        let mut m = build(s.0, CONNECT, &d, &[]);
        match send(&mut m) {
            MACH_MSG_SUCCESS => Ok(Self {
                to: Port(p),
                from: r,
            }),
            MACH_SEND_TIMED_OUT => {
                // the kernel handed P's receive right and the made R send right back: destroy frees them
                unsafe { mach_msg_destroy(m.as_mut_ptr().cast()) };
                drop_p(false);
                Err(io::ErrorKind::WouldBlock.into())
            }
            // the server died after the look-up: nothing was copied in
            MACH_SEND_INVALID_DEST => {
                drop_p(true);
                Err(io::ErrorKind::ConnectionRefused.into())
            }
            kr => {
                let mut t = 0;
                let recv = unsafe { mach_port_type(task(), p, &mut t) } == 0
                    && t & MACH_PORT_TYPE_RECEIVE != 0;
                drop_p(recv);
                Err(fail("mach_msg", kr))
            }
        }
    }

    /// One message of `parts` with the send rights `h` (COPY_SEND); never blocks.
    pub(super) fn send(&self, parts: &[&[u8]; 3], h: &[Ref<'_>]) -> io::Result<()> {
        let mut d = [(MACH_PORT_NULL, MACH_MSG_TYPE_COPY_SEND); 5];
        d.iter_mut().zip(h).for_each(|(d, r)| d.0 = r.0);
        let mut m = build(self.to.0, MSG, &d[..h.len()], parts);
        match send(&mut m) {
            MACH_MSG_SUCCESS => Ok(()),
            MACH_SEND_TIMED_OUT => {
                // pseudo-received: the destination and every descriptor came back as a uref; destroy gives them back
                unsafe { mach_msg_destroy(m.as_mut_ptr().cast()) };
                Err(io::ErrorKind::WouldBlock.into())
            }
            MACH_SEND_INVALID_DEST => Err(io::ErrorKind::BrokenPipe.into()),
            kr => Err(fail("mach_msg", kr)),
        }
    }

    /// One protocol message into `b` (8-aligned), its send rights into `h`: where `Hdr` and the payload are in `b`,
    /// and how many rights came. A no-senders notification is `UnexpectedEof`.
    pub(super) fn recv(
        &self,
        b: &mut [u8],
        h: &mut [Option<Handle>; 5],
        w: Wait,
    ) -> io::Result<(Range<usize>, usize)> {
        h.iter_mut().for_each(|h| *h = None);
        // a deadline past what `Instant` holds is none: wait for ever
        let end = match w {
            Wait::For(t) => Instant::now().checked_add(t),
            _ => None,
        };
        loop {
            let ms = match (w, end) {
                (Wait::Now, _) => Some(0),
                (_, Some(e)) => {
                    let t = e.saturating_duration_since(Instant::now());
                    Some(t.as_nanos().div_ceil(1_000_000).min(u32::MAX as u128) as u32)
                }
                _ => None,
            };
            match rcv(self.from.0, b, ms) {
                MACH_MSG_SUCCESS => {}
                MACH_RCV_TIMED_OUT if matches!(w, Wait::Now) => {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                MACH_RCV_TIMED_OUT => return Err(io::ErrorKind::TimedOut.into()),
                // the kernel freed it
                MACH_RCV_TOO_LARGE => return Err(bad("message too large")),
                MACH_RCV_BODY_ERROR => {
                    destroy(b);
                    return Err(bad("rights not received"));
                }
                // only the header came out: the rest of `b` is not this message
                MACH_RCV_HEADER_ERROR => return Err(bad("rights not received")),
                kr => return Err(fail("mach_msg", kr)),
            }
            let m = header(b);
            match m.msgh_id {
                MACH_NOTIFY_NO_SENDERS => {
                    destroy(b);
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                // never requested: strays
                MACH_NOTIFY_SEND_ONCE | MACH_NOTIFY_DEAD_NAME => destroy(b),
                MSG => {
                    let (n, size) = (count(b), m.msgh_size as usize);
                    let ok = m.msgh_bits & MACH_MSGH_BITS_COMPLEX != 0
                        && n <= 5
                        && size >= BASE + DESC * n + size_of::<super::Hdr>()
                        && (0..n).all(|i| is(b, i, MACH_MSG_TYPE_MOVE_SEND))
                        && m.msgh_remote_port == MACH_PORT_NULL;
                    if !ok {
                        destroy(b);
                        return Err(bad("not an x5desk OBS message"));
                    }
                    h.iter_mut()
                        .zip(0..n)
                        .for_each(|(h, i)| *h = Some(Port(desc(b, i).name)));
                    return Ok((BASE + DESC * n..size, n));
                }
                _ => {
                    destroy(b);
                    return Err(bad("not an x5desk OBS message"));
                }
            }
        }
    }
}

/// With plain ports (no IOSurface) as frame handles: this file also goes into the plugin, whose dependencies are libc
/// and mach2. Leaks are checked per name, never by counting the whole space: this test binary also runs Metal and
/// dispatch tests, which open ports.
#[cfg(test)]
mod obs_mach {
    use super::super::{Client, HELLO, Hdr, Msg, Server, VERSION, bytes};
    use super::*;
    use io::ErrorKind;
    use mach2::port::{MACH_PORT_RIGHT_DEAD_NAME, MACH_PORT_RIGHT_SEND};
    use std::ffi::OsStr;

    unsafe extern "C" {
        fn mach_port_get_refs(
            task: ipc_space_t,
            name: mach_port_name_t,
            right: u32,
            refs: *mut u32,
        ) -> kern_return_t;
    }
    const KERN_INVALID_NAME: kern_return_t = 15;
    const MACH_PORT_TYPE_DEAD_NAME: mach_port_type_t = 1 << 20;
    const W: Option<Duration> = Some(Duration::from_millis(500));

    /// The send urefs of `n`.
    fn refs(n: mach_port_name_t) -> u32 {
        let mut r = 0;
        let kr = unsafe { mach_port_get_refs(task(), n, MACH_PORT_RIGHT_SEND, &mut r) };
        assert_eq!(kr, 0, "mach_port_get_refs {n:#x}: {}", err(kr));
        r
    }

    fn ptype(n: mach_port_name_t) -> Result<mach_port_type_t, kern_return_t> {
        let mut t = 0;
        match unsafe { mach_port_type(task(), n, &mut t) } {
            0 => Ok(t),
            kr => Err(kr),
        }
    }

    /// A test service name, never the user's.
    fn svc(what: &str) -> PathBuf {
        format!("io.github.anlumo.x5desk.test.{what}.{}", std::process::id()).into()
    }

    /// A frame handle: a port with a send right; dropped, both rights go.
    struct Plain(Port, #[allow(dead_code)] Recv);

    fn plain() -> Plain {
        let n = construct(8, true).unwrap();
        Plain(Port(n), Recv(n))
    }

    /// A connection's server and client ends in this process (R and P each one name here: receive and send merge).
    fn pair(l: &Listener, p: &Path) -> (Conn, Conn) {
        let c = Conn::connect(p).unwrap();
        (l.accept().expect("no connect"), c)
    }

    /// A valid header with `len` 0.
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
    fn rx_err(c: &Conn) -> Option<ErrorKind> {
        let (mut b, mut h) = ([0u64; 64], Default::default());
        c.recv(super::super::as_bytes(&mut b), &mut h, Wait::Now)
            .err()
            .map(|e| e.kind())
    }

    /// CONNECT sent by hand, as a client would: `[r make-send, p move-receive]` to the service `svc`.
    fn connect_by_hand(svc: &Path, r: mach_port_name_t, p: mach_port_name_t) {
        let d = [
            (r, MACH_MSG_TYPE_MAKE_SEND),
            (p, MACH_MSG_TYPE_MOVE_RECEIVE),
        ];
        connect_with(svc, &d);
    }

    /// A CONNECT with the port descriptors `d` (name, disposition) to the service `svc`.
    fn connect_with(svc: &Path, d: &[(mach_port_name_t, mach_msg_type_name_t)]) {
        let (n, mut s) = (name(svc).unwrap(), MACH_PORT_NULL);
        assert_eq!(
            unsafe { bootstrap_look_up(bootstrap_port, n.as_ptr(), &mut s) },
            0
        );
        let s = Port(s);
        assert_eq!(send(&mut build(s.0, CONNECT, d, &[])), MACH_MSG_SUCCESS);
    }

    #[test]
    fn timed_out_refs() {
        let p = svc("timedout");
        let l = Listener::bind(&p).unwrap();
        let (s, c) = pair(&l, &p);
        let (x, r) = (plain(), s.to.0);
        let (x0, r0) = (refs(x.0.0), refs(r));
        let msg = || s.send(&[&[0; 16], &[], &[]], &[x.0.as_ref()]);
        let mut n = 0;
        let e = loop {
            match msg() {
                Ok(()) => n += 1,
                Err(e) => break e,
            }
            assert!(n <= QC);
        };
        assert_eq!((e.kind(), n), (ErrorKind::WouldBlock, QC));
        // the timed-out send's destination and descriptor rights were given back
        assert_eq!((refs(x.0.0), refs(r)), (x0, r0));
        assert_eq!(msg().unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!((refs(x.0.0), refs(r)), (x0, r0));
        let (mut b, mut h) = ([0u64; 64], Default::default());
        for _ in 0..n {
            let b = super::super::as_bytes(&mut b);
            assert_eq!(c.recv(b, &mut h, Wait::Now).unwrap().1, 1);
        }
        drop(h);
        assert_eq!(rx_err(&c), Some(ErrorKind::WouldBlock));
        assert_eq!(refs(x.0.0), 1);
    }

    #[test]
    fn dead_dest() {
        let p = svc("deaddest");
        let l = Listener::bind(&p).unwrap();
        let (s, c) = pair(&l, &p);
        let (x, r) = (plain(), s.to.0);
        let x0 = refs(x.0.0);
        // the client's R goes: the server's send right is a dead name now
        drop(c);
        assert_eq!(
            ptype(r).map(|t| t & MACH_PORT_TYPE_DEAD_NAME != 0),
            Ok(true)
        );
        let e = s.send(&[&[0; 16], &[], &[]], &[x.0.as_ref()]).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::BrokenPipe);
        assert_eq!(refs(x.0.0), x0);
        drop(s);
        assert_eq!(ptype(r), Err(KERN_INVALID_NAME));
    }

    #[test]
    fn connect_full() {
        let p = svc("full");
        let l = Listener::bind(&p).unwrap();
        let q: Vec<_> = (0..QS).map(|_| Conn::connect(&p).unwrap()).collect();
        assert_eq!(
            Conn::connect(&p).err().map(|e| e.kind()),
            Some(ErrorKind::WouldBlock)
        );
        let s0 = refs(l.s.0);
        let (n, mut s) = (name(&p).unwrap(), MACH_PORT_NULL);
        assert_eq!(
            unsafe { bootstrap_look_up(bootstrap_port, n.as_ptr(), &mut s) },
            0
        );
        assert_eq!((s, refs(s)), (l.s.0, s0 + 1));
        let (r, pp) = (construct(QC, false).unwrap(), construct(QC, true).unwrap());
        let e = Conn::handshake(s, r, pp).err().map(|e| e.kind());
        assert_eq!(e, Some(ErrorKind::WouldBlock));
        assert_eq!(
            (ptype(r), ptype(pp)),
            (Err(KERN_INVALID_NAME), Err(KERN_INVALID_NAME))
        );
        assert_eq!(refs(l.s.0), s0);
        drop((q, l));
    }

    #[test]
    fn connect_dead_client() {
        let p = svc("deadclient");
        let mut srv = Server::bind(&p).unwrap();
        srv.add(1, "360");
        assert!(!srv.poll());

        // nothing queued on P, its only send right gone, R alive: accept's no-senders request (sync 0) fires at once
        let (r, pp) = (construct(QC, false).unwrap(), construct(QC, true).unwrap());
        connect_by_hand(&p, r, pp);
        unsafe { mach_port_deallocate(task(), pp) };
        assert!(srv.poll());
        assert_eq!((srv.cl.len(), srv.clients(0)), (0, 0));
        assert_eq!(rx_err_on(r), MACH_RCV_TIMED_OUT);
        drop(Recv(r));
        assert_eq!(ptype(r), Err(KERN_INVALID_NAME));

        // a HELLO waits on P: that poll answers it, then sees the no-senders notification
        let (r, pp) = (construct(QC, false).unwrap(), construct(QC, true).unwrap());
        let mut m = build(pp, MSG, &[], &[bytes(&hello())]);
        assert_eq!(send(&mut m), MACH_MSG_SUCCESS);
        connect_by_hand(&p, r, pp);
        unsafe { mach_port_deallocate(task(), pp) };
        assert!(srv.poll());
        assert_eq!((srv.cl.len(), srv.clients(0)), (0, 0));
        let mut b = [0u64; 600];
        let b = super::super::as_bytes(&mut b);
        assert_eq!(rcv(r, b, Some(0)), MACH_MSG_SUCCESS);
        let m: Hdr = super::super::read(&b[BASE..]).unwrap();
        assert_eq!((header(b).msgh_id, m.kind), (MSG, HELLO));
        destroy(b);
        drop(Recv(r));
        assert_eq!(ptype(r), Err(KERN_INVALID_NAME));

        // R died too: accept drops the CONNECT; P's receive right goes (the send right kept here is a dead name)
        let (r, pp) = (construct(QC, false).unwrap(), construct(QC, true).unwrap());
        connect_by_hand(&p, r, pp);
        drop(Recv(r));
        srv.poll();
        assert_eq!((srv.cl.len(), srv.clients(0)), (0, 0));
        assert_eq!(
            ptype(pp).map(|t| t & MACH_PORT_TYPE_DEAD_NAME != 0),
            Ok(true)
        );
        unsafe { mach_port_deallocate(task(), pp) };
        assert_eq!(ptype(pp), Err(KERN_INVALID_NAME));
    }

    /// One receive on `r`, timeout 0; the message (if any) freed.
    fn rx_err_on(r: mach_port_name_t) -> mach_msg_return_t {
        let mut b = [0u64; 600];
        let b = super::super::as_bytes(&mut b);
        let kr = rcv(r, b, Some(0));
        if kr == MACH_MSG_SUCCESS {
            destroy(b);
        }
        kr
    }

    #[test]
    fn self_connect() {
        let p = svc("selfconn");
        // no sources: the server's HELLO answer is empty, as a client's HELLO for source 0
        let srv = Server::bind(&p).unwrap();
        // CONNECT with P as R too, and an empty HELLO waiting on P
        let pp = construct(QC, true).unwrap();
        let mut m = build(pp, MSG, &[], &[bytes(&hello())]);
        assert_eq!(send(&mut m), MACH_MSG_SUCCESS);
        let d = [
            (pp, MACH_MSG_TYPE_COPY_SEND),
            (pp, MACH_MSG_TYPE_MOVE_RECEIVE),
        ];
        connect_with(&p, &d);
        // on another thread: a `poll` that answers itself for ever fails the test instead of hanging it
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut srv = srv;
            srv.poll();
            tx.send(srv.cl.len()).unwrap();
        });
        let n = rx.recv_timeout(Duration::from_secs(3));
        assert_eq!(n, Ok(0), "poll did not return within 3 s");
        // the port went with its receive right: the send right kept here is a dead name
        assert_eq!(
            ptype(pp).map(|t| t & MACH_PORT_TYPE_DEAD_NAME != 0),
            Ok(true)
        );
        assert_eq!(refs_dead(pp), 1);
        unsafe { mach_port_deallocate(task(), pp) };
        assert_eq!(ptype(pp), Err(KERN_INVALID_NAME));
    }

    /// The urefs of dead name `n`.
    fn refs_dead(n: mach_port_name_t) -> u32 {
        let mut r = 0;
        let kr = unsafe { mach_port_get_refs(task(), n, MACH_PORT_RIGHT_DEAD_NAME, &mut r) };
        assert_eq!(kr, 0, "mach_port_get_refs {n:#x}: {}", err(kr));
        r
    }

    #[test]
    fn wait_max() {
        let p = svc("waitmax");
        let mut srv = Server::bind(&p).unwrap();
        srv.add(1, "360");
        let mut c = Client::connect(&p, 1, &[]).unwrap();
        srv.poll();
        // a deadline past what `Instant` holds: no overflow panic, and the HELLO waiting comes
        let m = c.recv(Some(Duration::MAX)).unwrap();
        assert!(matches!(m, Msg::Hello(_)));
    }

    #[test]
    fn stream_refs() {
        let p = svc("stream");
        let mut srv = Server::bind(&p).unwrap();
        srv.add(1, "360");
        let mut c = Client::connect(&p, 1, &[]).unwrap();
        srv.poll();
        assert!(matches!(c.recv(W).unwrap(), Msg::Hello(_)));
        let (x, r) = (plain(), srv.cl[0].conn.to.0);
        for i in 0..1000 {
            let f = super::super::Frame {
                ts: i,
                buf: (i % 5) as u32,
                ..Default::default()
            };
            assert_eq!(srv.frame(1, &f, &[x.0.as_ref()], None), 1, "frame {i}");
            let Msg::Frame { f: g, planes, .. } = c.recv(W).unwrap() else {
                panic!("no frame {i}")
            };
            // in one task the copied right merges into the sender's name
            assert_eq!(planes[0].as_ref().map(Port::raw), Some(x.0.0));
            drop(planes);
            c.done(1, g.buf).unwrap();
            srv.poll();
            assert_eq!((refs(x.0.0), refs(r)), (1, 1), "frame {i}");
        }
    }

    #[test]
    fn rebind_now() {
        let p = svc("rebind");
        for i in 0..200 {
            let s = Server::bind(&p).unwrap_or_else(|e| panic!("round {i}: {e}"));
            drop(s);
        }
    }

    #[test]
    fn reply_port() {
        let p = svc("reply");
        let l = Listener::bind(&p).unwrap();
        let (s, c) = pair(&l, &p);
        let y = plain();
        let y0 = refs(y.0.0);
        let mut m = build(s.to.0, MSG, &[], &[bytes(&hello())]);
        // a reply right in the header, made from y's receive right
        let h = m.as_mut_ptr().cast::<mach_msg_header_t>();
        unsafe {
            let bits = MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, MACH_MSG_TYPE_MAKE_SEND);
            (*h).msgh_bits = bits | MACH_MSGH_BITS_COMPLEX;
            (*h).msgh_local_port = y.0.0;
        }
        assert_eq!(send(&mut m), MACH_MSG_SUCCESS);
        assert_eq!(rx_err(&c), Some(ErrorKind::InvalidData));
        assert_eq!(refs(y.0.0), y0);
    }

    #[test]
    fn odd_len() {
        let p = svc("oddlen");
        let l = Listener::bind(&p).unwrap();
        let (s, c) = pair(&l, &p);
        let (mut b, mut h) = ([0u64; 64], Default::default());
        let b = super::super::as_bytes(&mut b);
        super::super::send(&s, HELLO, 7, &[1, 2, 3], &[4, 5], &[]).unwrap();
        let (r, n) = c.recv(b, &mut h, Wait::Now).unwrap();
        // 5 bytes of payload padded to 8
        assert_eq!(
            (r, n, header(b).msgh_size as usize),
            (BASE..BASE + 16 + 8, 0, BASE + 16 + 8)
        );
        super::super::send(&s, HELLO, 7, &[1, 2, 3], &[4, 5], &[]).unwrap();
        let (m, o) = super::super::recv(&c, b, &mut h, Wait::Now).unwrap();
        assert_eq!((m.len, m.src, &b[o..o + 5]), (5, 7, &[1, 2, 3, 4, 5][..]));
    }

    #[test]
    fn bad_msg() {
        let p = svc("badmsg");
        let l = Listener::bind(&p).unwrap();
        let (s, c) = pair(&l, &p);
        // an unknown id with a send right: the right is freed
        let y = plain();
        let y0 = refs(y.0.0);
        let mut m = build(
            s.to.0,
            0x1234,
            &[(y.0.0, MACH_MSG_TYPE_COPY_SEND)],
            &[&[0; 16]],
        );
        assert_eq!(send(&mut m), MACH_MSG_SUCCESS);
        assert_eq!(rx_err(&c), Some(ErrorKind::InvalidData));
        assert_eq!(refs(y.0.0), y0);
        // a receive right, with an unknown id or in a protocol message: destroyed, so the name left here is dead
        for id in [0x1234, MSG] {
            let z = construct(8, true).unwrap();
            let mut m = build(s.to.0, id, &[(z, MACH_MSG_TYPE_MOVE_RECEIVE)], &[&[0; 16]]);
            assert_eq!(send(&mut m), MACH_MSG_SUCCESS);
            assert_eq!(rx_err(&c), Some(ErrorKind::InvalidData));
            assert_eq!(
                ptype(z).map(|t| t & MACH_PORT_TYPE_DEAD_NAME != 0),
                Ok(true)
            );
            unsafe { mach_port_deallocate(task(), z) };
        }
        assert_eq!(rx_err(&c), Some(ErrorKind::WouldBlock));
    }

    #[test]
    fn long_name() {
        let long = "a".repeat(BOOTSTRAP_MAX_NAME_LEN as usize);
        let nul = OsStr::from_bytes(b"io.github.anlumo.x5desk.test\0x");
        for p in [Path::new(&long), Path::new(nul)] {
            assert_eq!(
                Server::bind(p).err().map(|e| e.kind()),
                Some(ErrorKind::InvalidInput)
            );
            let e = Client::connect(p, 0, &[]).err().map(|e| e.kind());
            assert_eq!(e, Some(ErrorKind::InvalidInput));
        }
    }
}

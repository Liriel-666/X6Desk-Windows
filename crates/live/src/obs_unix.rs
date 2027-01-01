//! The OBS frame protocol's transport on Linux (`wire` in `obs.rs`): a `SOCK_SEQPACKET` Unix socket, by default
//! `$XDG_RUNTIME_DIR/x5desk/obs.sock`; one message per packet, native byte order (same host). Header [`Hdr`], then
//! `len` bytes of payload; file descriptors travel with `SCM_RIGHTS`.
//!
//! Copyright 2026 Andreas Monitzer. This file alone is available under the PolyForm Noncommercial License 1.0.0
//! (as all of x5desk) or, at your option, the GNU General Public License, version 2 or any later version: the GPL'd
//! OBS plugin (`crates/obs`) compiles it in. SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 OR GPL-2.0-or-later
//!
//! [`Hdr`]: super::Hdr

use super::{Wait, bad};
use std::{
    fs::DirBuilder,
    io,
    mem::{self, size_of, size_of_val},
    ops::Range,
    os::{
        fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
        unix::{ffi::OsStrExt, fs::DirBuilderExt},
    },
    path::{Path, PathBuf},
    ptr,
};

/// A received frame's plane or sync_file.
pub type Handle = OwnedFd;
/// A plane or sync_file to send.
pub type Ref<'a> = BorrowedFd<'a>;
/// `len` is exact: the payload has no padding.
pub(super) const PAD: usize = 1;
/// The receive buffer holds the protocol message only.
pub(super) const OVER: usize = 0;

fn cvt(r: isize) -> io::Result<usize> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(r as usize)
    }
}

fn iov(b: &[u8]) -> libc::iovec {
    libc::iovec {
        iov_base: b.as_ptr() as *mut _,
        iov_len: b.len(),
    }
}

fn send(fd: RawFd, parts: &[&[u8]; 3], fds: &[RawFd], flags: i32) -> io::Result<()> {
    let mut v = parts.map(iov);
    let mut c = [0u64; 8];
    let mut m: libc::msghdr = unsafe { mem::zeroed() };
    m.msg_iov = v.as_mut_ptr();
    m.msg_iovlen = v.len() as _;
    if !fds.is_empty() {
        let n = size_of_val(fds) as u32;
        m.msg_control = c.as_mut_ptr().cast();
        m.msg_controllen = unsafe { libc::CMSG_SPACE(n) } as _;
        unsafe {
            let h = libc::CMSG_FIRSTHDR(&m);
            (*h).cmsg_level = libc::SOL_SOCKET;
            (*h).cmsg_type = libc::SCM_RIGHTS;
            (*h).cmsg_len = libc::CMSG_LEN(n) as _;
            ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(h).cast(), fds.len());
        }
    }
    cvt(unsafe { libc::sendmsg(fd, &m, flags | libc::MSG_NOSIGNAL) }).map(drop)
}

/// One message into `b`, its fds into `fds`; returns where it is in `b` and how many fds came.
fn recv(
    fd: RawFd,
    b: &mut [u8],
    fds: &mut [Option<OwnedFd>; 5],
    flags: i32,
) -> io::Result<(Range<usize>, usize)> {
    fds.iter_mut().for_each(|f| *f = None);
    let mut v = iov(b);
    let mut c = [0u64; 8];
    let mut m: libc::msghdr = unsafe { mem::zeroed() };
    m.msg_iov = &mut v;
    m.msg_iovlen = 1;
    m.msg_control = c.as_mut_ptr().cast();
    m.msg_controllen = size_of_val(&c) as _;
    let n = cvt(unsafe { libc::recvmsg(fd, &mut m, flags | libc::MSG_CMSG_CLOEXEC) })?;
    // own every fd first, so none leaks whatever else is wrong
    let mut k = 0;
    unsafe {
        let mut h = libc::CMSG_FIRSTHDR(&m);
        while !h.is_null() {
            if (*h).cmsg_level == libc::SOL_SOCKET && (*h).cmsg_type == libc::SCM_RIGHTS {
                let d = libc::CMSG_DATA(h).cast::<RawFd>();
                for i in
                    0..((*h).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>()
                {
                    let f = OwnedFd::from_raw_fd(d.add(i).read_unaligned());
                    if let Some(s) = fds.get_mut(k) {
                        *s = Some(f);
                    }
                    k += 1;
                }
            }
            h = libc::CMSG_NXTHDR(&m, h);
        }
    }
    if n == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    if m.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 {
        return Err(bad("truncated message"));
    }
    Ok((0..n, k))
}

fn sock(flags: i32) -> io::Result<OwnedFd> {
    let fd = cvt(unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC | flags,
            0,
        )
    } as isize)?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
}

fn addr(p: &Path) -> io::Result<libc::sockaddr_un> {
    let mut a: libc::sockaddr_un = unsafe { mem::zeroed() };
    a.sun_family = libc::AF_UNIX as _;
    let b = p.as_os_str().as_bytes();
    if b.len() >= a.sun_path.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket path too long",
        ));
    }
    a.sun_path.iter_mut().zip(b).for_each(|(d, s)| *d = *s as _);
    Ok(a)
}

/// Never waits: a server whose listen backlog is full gives `WouldBlock`.
fn connect(p: &Path) -> io::Result<OwnedFd> {
    let (a, s) = (addr(p)?, sock(libc::SOCK_NONBLOCK)?);
    let n = size_of_val(&a) as u32;
    cvt(
        unsafe { libc::connect(s.as_raw_fd(), (&a as *const libc::sockaddr_un).cast(), n) }
            as isize,
    )?;
    Ok(s)
}

/// `$XDG_RUNTIME_DIR/x5desk/obs.sock`
pub fn path() -> io::Result<PathBuf> {
    let d = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty());
    let d =
        d.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is not set"))?;
    Ok(Path::new(&d).join("x5desk/obs.sock"))
}

/// The listening socket; dropped, it removes the socket file.
pub(super) struct Listener {
    l: OwnedFd,
    path: PathBuf,
}

impl Listener {
    /// Listens at `p`, replacing a stale socket; fails with `AddrInUse` if another server answers.
    pub(super) fn bind(p: &Path) -> io::Result<Self> {
        if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
            DirBuilder::new().recursive(true).mode(0o700).create(d)?;
        }
        match connect(p) {
            Err(e) if e.kind() != io::ErrorKind::WouldBlock => {}
            _ => return Err(io::ErrorKind::AddrInUse.into()),
        }
        match std::fs::remove_file(p) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let (a, l) = (addr(p)?, sock(libc::SOCK_NONBLOCK)?);
        let n = size_of_val(&a) as u32;
        cvt(
            unsafe { libc::bind(l.as_raw_fd(), (&a as *const libc::sockaddr_un).cast(), n) }
                as isize,
        )?;
        cvt(unsafe { libc::listen(l.as_raw_fd(), 16) } as isize)?;
        Ok(Self { l, path: p.into() })
    }

    /// The next waiting connection; never blocks.
    pub(super) fn accept(&self) -> Option<Conn> {
        let fl = libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        let fd =
            cvt(
                unsafe { libc::accept4(self.l.as_raw_fd(), ptr::null_mut(), ptr::null_mut(), fl) }
                    as isize,
            );
        Some(Conn(unsafe { OwnedFd::from_raw_fd(fd.ok()? as RawFd) }))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// One end of a connection.
pub(super) struct Conn(OwnedFd);

impl Conn {
    /// Never waits: `WouldBlock` on a full listen backlog. Receives on it block (`recv`'s `Wait`).
    pub(super) fn connect(p: &Path) -> io::Result<Self> {
        let fd = connect(p)?;
        cvt(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, 0) } as isize)?;
        Ok(Self(fd))
    }

    /// One message of `parts` with the fds `h`; never blocks (a full socket: `WouldBlock`).
    pub(super) fn send(&self, parts: &[&[u8]; 3], h: &[Ref<'_>]) -> io::Result<()> {
        let mut fds = [-1; 5];
        fds.iter_mut().zip(h).for_each(|(d, s)| *d = s.as_raw_fd());
        let fds = &fds[..h.len()];
        send(self.0.as_raw_fd(), parts, fds, libc::MSG_DONTWAIT)
    }

    /// One message into `b`, its fds into `fds`: where it is in `b` and how many fds came.
    pub(super) fn recv(
        &self,
        b: &mut [u8],
        fds: &mut [Option<OwnedFd>; 5],
        w: Wait,
    ) -> io::Result<(Range<usize>, usize)> {
        let fd = self.0.as_raw_fd();
        if let Wait::For(t) = w {
            let mut p = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            if cvt(unsafe {
                let ms = t.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128);
                libc::poll(&mut p, 1, ms as i32)
            } as isize)?
                == 0
            {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
        let flags = if let Wait::Now = w {
            libc::MSG_DONTWAIT
        } else {
            0
        };
        recv(fd, b, fds, flags)
    }
}

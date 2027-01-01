//! Loopback: one server, two sources, four clients. The DMA-BUFs and the sync_file are memfds on Linux; on macOS an
//! IOSurface's port and a plain port, with leak checks per name and over the names holding receive rights or dead
//! names (this binary runs this one test, so nothing else opens ports beside it); on Windows share handles, numbers no
//! one opens here, with a leak check over the process's handles.

#[cfg(target_os = "macos")]
mod mach;

use live::obs::*;
use std::{
    io::ErrorKind,
    time::{Duration, Instant},
};

const W: Duration = Duration::from_millis(500);

#[cfg(target_os = "linux")]
mod os {
    use live::obs::Handle;
    use std::{
        fs::File,
        io::Write,
        os::{
            fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd},
            unix::fs::{FileExt, MetadataExt},
        },
        path::{Path, PathBuf},
    };

    fn memfd(data: &[u8]) -> File {
        let fd = unsafe { libc::memfd_create(c"plane".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(fd >= 0);
        let mut f = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        f.write_all(data).unwrap();
        f
    }

    fn open_fds() -> usize {
        std::fs::read_dir("/proc/self/fd").unwrap().count()
    }

    /// Removes the test's socket directory when dropped, also when the test fails.
    struct Rm(PathBuf);

    impl Drop for Rm {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The fds open before; the socket's directory.
    pub struct Os(usize, #[allow(dead_code)] Rm);

    pub fn start() -> (Os, PathBuf) {
        let base = open_fds();
        let dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or("/tmp".into());
        let d = Rm(Path::new(&dir).join(format!("x5desk-test-{}", std::process::id())));
        let p = d.0.join("obs.sock");
        (Os(base, d), p)
    }

    /// The frame's buffer and the sync_file stand-in.
    pub struct Buf(File, File);

    pub fn bufs(data: &[u8]) -> Buf {
        Buf(memfd(data), memfd(b"sync"))
    }

    impl Buf {
        pub fn plane(&self) -> BorrowedFd<'_> {
            self.0.as_fd()
        }

        pub fn sync(&self) -> BorrowedFd<'_> {
            self.1.as_fd()
        }
    }

    /// Each plane fd has the buffer's inode and reads `want` at `off`.
    pub fn plane(pl: &Handle, b: &Buf, off: u32, want: &[u8]) {
        let pl = File::from(pl.try_clone().unwrap());
        assert_eq!(pl.metadata().unwrap().ino(), b.0.metadata().unwrap().ino());
        let mut r = vec![0; want.len()];
        pl.read_exact_at(&mut r, off as u64).unwrap();
        assert_eq!(r, want);
    }

    pub fn sync(sy: Handle, b: &Buf) {
        assert_eq!(
            File::from(sy).metadata().unwrap().ino(),
            b.1.metadata().unwrap().ino()
        );
    }

    /// fds are counted at the end only.
    pub fn rounds(_: &Buf) {}

    /// The socket file is gone.
    pub fn shut(p: &Path) {
        assert!(!p.exists());
    }

    pub fn end(o: Os, p: &Path) {
        std::fs::remove_dir(p.parent().unwrap()).unwrap();
        assert_eq!(open_fds(), o.0, "fd leak");
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::mach::{self, Plain};
    use live::obs::{Handle, PortRef};
    use mach2::port::MACH_PORT_DEAD;
    use objc2_core_foundation::CFRetained;
    use objc2_io_surface::IOSurfaceRef;
    use std::path::{Path, PathBuf};

    /// The names holding receive rights or dead names before.
    pub struct Os(usize);

    pub fn start() -> (Os, PathBuf) {
        // warm-up: IOSurface's and the bootstrap's own ports come once per process
        let (s, p) = mach::surface(16, 16, mach::BGRA);
        drop((IOSurfaceRef::lookup_from_mach_port(p.raw()), s, p));
        mach::look_up(&mach::svc("unknown"));
        (Os(mach::held()), mach::svc("loopback"))
    }

    /// An IOSurface holding the frame's bytes, its port, and a plain port as the sync stand-in.
    pub struct Buf(CFRetained<IOSurfaceRef>, live::obs::Port, Plain);

    pub fn bufs(data: &[u8]) -> Buf {
        let (s, p) = mach::surface(64, 32, mach::BGRA);
        mach::write(&s, data);
        Buf(s, p, mach::plain())
    }

    impl Buf {
        pub fn plane(&self) -> PortRef<'_> {
            self.1.as_ref()
        }

        pub fn sync(&self) -> PortRef<'_> {
            self.2.port.as_ref()
        }
    }

    /// Each plane is the surface's port (in one task the copied right merges into the sender's name), looks up the
    /// same surface and reads `want` at `off`.
    pub fn plane(pl: &Handle, b: &Buf, off: u32, want: &[u8]) {
        assert_eq!(pl.raw(), b.1.raw());
        let s = IOSurfaceRef::lookup_from_mach_port(pl.raw()).expect("lookup");
        assert_eq!(s.id(), b.0.id());
        let o = off as usize;
        mach::read(&s, |m| assert_eq!(&m[o..o + want.len()], want));
    }

    pub fn sync(sy: Handle, b: &Buf) {
        assert_eq!(sy.raw(), b.2.port.raw());
    }

    /// Once the clients dropped what they got, each handle's name holds its one send uref.
    pub fn rounds(b: &Buf) {
        assert_eq!((mach::refs(b.1.raw()), mach::refs(b.2.port.raw())), (1, 1));
    }

    /// The name is free: unknown, or for a moment still listed with a dead port.
    pub fn shut(p: &Path) {
        let (kr, s) = mach::look_up(p);
        assert!(
            kr == mach::BOOTSTRAP_UNKNOWN_SERVICE || kr == 0 && s == MACH_PORT_DEAD,
            "{kr}"
        );
    }

    pub fn end(o: Os, _: &Path) {
        assert_eq!(mach::held(), o.0, "receive rights or dead names leaked");
    }
}

#[cfg(windows)]
mod os {
    use live::obs::{Client, Handle, Kmt, KmtRef, Server};
    use std::{
        io::ErrorKind,
        path::{Path, PathBuf},
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

    fn handles() -> u32 {
        let mut n = 0;
        // SAFETY: the pseudo handle is always valid, `n` a valid out pointer
        assert_ne!(
            unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) },
            0
        );
        n
    }

    fn pipe(what: &str) -> PathBuf {
        format!(r"\\.\pipe\x5desk-test-{what}-{}", std::process::id()).into()
    }

    /// The handles open before.
    pub struct Os(u32);

    pub fn start() -> (Os, PathBuf) {
        // warm-up: what the system opens once per process
        let p = pipe("warm");
        let mut s = Server::bind(&p).unwrap();
        let c = Client::connect(&p, 0, &[]).unwrap();
        s.poll();
        drop((c, s));
        (Os(handles()), pipe("loopback"))
    }

    pub struct Buf(Kmt, Kmt);

    pub fn bufs(_: &[u8]) -> Buf {
        Buf(Kmt::from_raw(0x4000_0002), Kmt::from_raw(0xc000_0042))
    }

    impl Buf {
        pub fn plane(&self) -> KmtRef<'_> {
            self.0.as_ref()
        }

        pub fn sync(&self) -> KmtRef<'_> {
            self.1.as_ref()
        }
    }

    /// The number as it was sent; `d3d11`'s tests open one.
    pub fn plane(pl: &Handle, b: &Buf, _: u32, _: &[u8]) {
        assert_eq!(*pl, b.0);
    }

    pub fn sync(sy: Handle, b: &Buf) {
        assert_eq!(sy, b.1);
    }

    pub fn rounds(_: &Buf) {}

    /// No instance listens: the name is gone, or for as long as the clients keep their ends open taken.
    pub fn shut(p: &Path) {
        let e = Client::connect(p, 0, &[]).err().map(|e| e.kind());
        assert!(
            matches!(e, Some(ErrorKind::NotFound | ErrorKind::WouldBlock)),
            "{e:?}"
        );
    }

    pub fn end(o: Os, _: &Path) {
        assert_eq!(handles(), o.0, "handle leak");
    }
}

#[test]
fn loopback() {
    let (o, p) = os::start();
    let mut s = Server::bind(&p).unwrap();
    assert_eq!(
        Server::bind(&p).err().map(|e| e.kind()),
        Some(ErrorKind::AddrInUse)
    );
    s.add(1, "360");
    s.add(2, "flat");
    let fmt = Format {
        w: 2880,
        h: 1440,
        fourcc: fourcc(*b"NV12"),
        fps: [30, 1],
        color: BT601 | FULL,
        rate: 48000,
        ch: 2,
        ..Default::default()
    };
    s.format(1, fmt);

    let mut a = Client::connect(&p, 1, &[]).unwrap();
    let mut b = Client::connect(&p, 1, &[]).unwrap();
    let mut c = Client::connect(&p, 2, &[]).unwrap();
    let mut d = Client::connect(&p, 0, &[]).unwrap();
    s.poll();
    let list = vec![(1, "360".to_string()), (2, "flat".to_string())];
    for x in [&mut a, &mut b, &mut c, &mut d] {
        assert!(matches!(x.recv(Some(W)).unwrap(), Msg::Hello(v) if v == list));
    }
    for x in [&mut a, &mut b] {
        assert!(matches!(x.recv(Some(W)).unwrap(), Msg::Format(1, f) if f == fmt));
    }
    assert!(s.watched(1) && s.watched(2) && !s.watched(3));

    // NV12 in one buffer at two offsets, as Vulkan exports it, plus a sync_file stand-in
    let y: Vec<u8> = (0..4096u32).map(|i| (i * 7) as u8).collect();
    let buf = os::bufs(&y);
    let f = Frame {
        ts: 123_456_789,
        w: 64,
        h: 32,
        fourcc: fmt.fourcc,
        buf: 2,
        off: [0, 2048, 0, 0],
        stride: [64, 64, 0, 0],
        ..Default::default()
    };
    assert_eq!(
        s.frame(1, &f, &[buf.plane(), buf.plane()], Some(buf.sync())),
        2
    );
    for x in [&mut a, &mut b] {
        let Msg::Frame {
            src: 1,
            f: g,
            planes,
            sync: Some(sy),
        } = x.recv(Some(W)).unwrap()
        else {
            panic!("no frame")
        };
        assert_eq!(
            g,
            Frame {
                planes: 2,
                sync: 1,
                ..f
            }
        );
        for pl in planes.iter().take(2) {
            os::plane(pl.as_ref().unwrap(), &buf, g.off[1], &y[2048..]);
        }
        assert!(planes[2].is_none());
        os::sync(sy, &buf);
    }
    os::rounds(&buf);
    // both hold buffer 2 until they hand it back
    assert!(s.busy(1, 2) && !s.busy(1, 1) && !s.busy(2, 2));
    // re-selecting the source it has keeps what a holds
    a.select(1).unwrap();
    b.done(1, 2).unwrap();
    s.poll();
    assert!(matches!(a.recv(Some(W)).unwrap(), Msg::Hello(_)));
    assert!(matches!(a.recv(Some(W)).unwrap(), Msg::Format(1, _)));
    assert!(s.busy(1, 2));
    a.done(1, 2).unwrap();
    s.poll();
    assert!(!s.busy(1, 2));
    // source 2: one plane, no sync; only c gets it
    assert_eq!(s.frame(2, &Frame { ts: 5, ..f }, &[buf.plane()], None), 1);
    assert!(matches!(
        c.recv(Some(W)).unwrap(),
        Msg::Frame {
            src: 2,
            f: Frame {
                planes: 1,
                sync: 0,
                ts: 5,
                ..
            },
            sync: None,
            ..
        }
    ));
    os::rounds(&buf);
    for x in [&mut a, &mut b, &mut d] {
        assert_eq!(
            x.recv(Some(Duration::from_millis(20)))
                .err()
                .map(|e| e.kind()),
            Some(ErrorKind::TimedOut)
        );
    }
    // a timeout under a millisecond still waits
    let t = Instant::now();
    assert!(d.recv(Some(Duration::from_micros(500))).is_err());
    assert!(
        t.elapsed() >= Duration::from_micros(500),
        "{:?}",
        t.elapsed()
    );

    // 0.25 s of stereo (96 KB) is split into several messages with continuous timestamps
    let pcm: Vec<f32> = (0..24000).map(|i| (i as f32 * 0.001).sin()).collect();
    // one sample per channel wouldn't fit a message
    assert_eq!(s.audio(1, 0, 48000, 20_000, &pcm), 0);
    assert_eq!(s.audio(1, 1_000_000_000, 48000, 2, &pcm), 2);
    let (mut got, mut parts) = (vec![], 0);
    while got.len() < pcm.len() {
        let Msg::Audio {
            src: 1,
            ts,
            rate: 48000,
            ch: 2,
            pcm: p,
        } = a.recv(Some(W)).unwrap()
        else {
            panic!("no audio")
        };
        assert_eq!(
            ts,
            1_000_000_000 + got.len() as u64 / 2 * 1_000_000_000 / 48000
        );
        got.extend_from_slice(p);
        parts += 1;
    }
    assert_eq!(got, pcm);
    assert!(parts > 1);
    println!("audio: {} samples in {parts} messages", pcm.len());

    // a client leaves; another switches source; a source ends
    drop(b);
    c.select(1).unwrap();
    s.poll();
    assert!(matches!(c.recv(Some(W)).unwrap(), Msg::Hello(_)));
    assert!(matches!(c.recv(Some(W)).unwrap(), Msg::Format(1, _)));
    // selecting another source drops what c held of source 2
    assert!(!s.watched(2) && !s.busy(2, 2));
    assert_eq!(s.frame(1, &f, &[buf.plane()], None), 2);
    s.add(3, "lens");
    d.select(3).unwrap();
    s.poll();
    assert!(s.watched(3));
    s.remove(3);
    assert!(!s.watched(3));
    for _ in 0..2 {
        assert!(matches!(d.recv(Some(W)).unwrap(), Msg::Hello(v) if v.len() == 3));
    }
    assert!(matches!(d.recv(Some(W)).unwrap(), Msg::Bye(3)));
    assert!(matches!(d.recv(Some(W)).unwrap(), Msg::Hello(v) if v == list));
    drop(s);
    os::shut(&p);
    for x in [&mut a, &mut c] {
        while !matches!(x.recv(Some(W)).unwrap(), Msg::Bye(0)) {}
        assert_eq!(
            x.recv(Some(W)).err().map(|e| e.kind()),
            Some(ErrorKind::UnexpectedEof)
        );
    }
    assert!(matches!(d.recv(Some(W)).unwrap(), Msg::Bye(0)));
    os::rounds(&buf);
    drop((a, c, d, buf));
    os::end(o, &p);
}

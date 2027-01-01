use super::*;
use std::{process::Stdio, sync::mpsc, thread};

/// Run as [`other_thread`]'s child (`X5_CHILD_PROBE` set; else nothing): prints how many sockets it has open above
/// stdio, as `sockets: <n>`.
#[test]
fn probe() {
    if std::env::var_os("X5_CHILD_PROBE").is_none() {
        return;
    }
    let sock = |n: i32| {
        // SAFETY: a zeroed stat is a valid value; fstat(2) only writes into ours
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        (unsafe { libc::fstat(n, &mut st) } == 0) && st.st_mode & libc::S_IFMT == libc::S_IFSOCK
    };
    let n = fds().into_iter().filter(|&n| n > 2 && sock(n)).count();
    println!("sockets: {n}");
}

/// A socket another thread makes while a child starts, inheritable then (as macOS std's is until it marks it
/// close-on-exec), does not reach a child started through [`stdio_only`], whose stdout pipe still does: the same
/// child started without it gets the socket, so this process's sockets are inheritable here as the test needs.
#[test]
fn other_thread() {
    const TIMES: usize = 3;
    let (open, opened) = mpsc::channel();
    let (done, started) = mpsc::channel::<()>();
    let t = thread::spawn(move || {
        for _ in 0..TIMES {
            // SAFETY: socket(2) makes a descriptor of this thread's own, without close-on-exec; closed below
            let s = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
            assert!(s > 2, "{}", std::io::Error::last_os_error());
            open.send(()).unwrap();
            let _ = started.recv();
            // SAFETY: the descriptor made above, ours alone: marked late, as macOS std's are, then closed
            unsafe {
                libc::fcntl(s, libc::F_SETFD, libc::FD_CLOEXEC);
                libc::close(s);
            }
        }
    });
    let sockets = |clean: bool| {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args([
            "tests::probe",
            "--exact",
            "--nocapture",
            "--test-threads=1",
            "-q",
        ])
        .env("X5_CHILD_PROBE", "1")
        .stdin(Stdio::null());
        if clean {
            stdio_only(&mut c);
        }
        let o = c.output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        let n = out.lines().find_map(|l| l.strip_prefix("sockets: "));
        n.unwrap_or_else(|| panic!("no count: {out}"))
            .parse::<usize>()
            .unwrap()
    };
    for _ in 0..TIMES {
        opened.recv().unwrap();
        let got = (sockets(false), sockets(true));
        done.send(()).unwrap();
        assert!(got.0 >= 1, "the plain child got no socket: {got:?}");
        assert_eq!(got.1, 0, "the clean child got the other thread's socket");
    }
    t.join().unwrap();
}

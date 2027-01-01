//! The camera worker against link's simulated camera (`sim`): the real I/O thread, packet framing and tunnel HTTP, with
//! a fake card behind them. The commands that change the camera are checked here at the message level only; so are
//! the worker's guards (no delete while recording, a connect that leaves the clock).

use super::*;
use crate::{album::Kind, dl::St, sim::*};
use prost::Message;

/// A camera enumerated in app mode that never answers (the hardware run of 2026-10-23): the connection shows as
/// connecting, Disconnect cancels it at once, and the worker (the app closing) ends at once instead of after the
/// 30 s sync deadline.
#[test]
fn silent_camera() {
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let auto = Arc::new(AtomicBool::new(true));
    let w = Worker::spawn(
        Box::new(Camera::mute),
        q,
        Cache::at(None),
        auto,
        false,
        Taps::default(),
        || {},
    );
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    assert!(conn(&w, Conn::Connecting).since.is_some());
    thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    w.tx.send(Cmd::Disconnect).unwrap();
    conn(&w, Conn::Off);
    let c = t.elapsed();
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    conn(&w, Conn::Connecting);
    thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    drop(w);
    let d = t.elapsed();
    println!(
        "silent camera: cancelled in {:.1} ms, worker gone in {:.1} ms",
        c.as_secs_f64() * 1e3,
        d.as_secs_f64() * 1e3
    );
    assert!(c < Duration::from_secs(1) && d < Duration::from_secs(2));
}

/// The note for a camera that never answered reads as one sentence (it was a literal wrapped without its `\`).
#[test]
fn silent_note() {
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let auto = Arc::new(AtomicBool::new(false));
    let connect: Connect = Box::new(|| Err(link::Error::Silent(0)).into());
    let w = Worker::spawn(
        connect,
        q,
        Cache::at(None),
        auto,
        false,
        Taps::default(),
        || {},
    );
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    let s = wait(&w, 5.0, |u| match u {
        Up::Note(s, true) => Some(s),
        _ => None,
    });
    assert!(
        s.contains("Wake it with its power button,") && !s.contains("  "),
        "{s}"
    );
}

/// A test-hook run's connect without `realcam` opens nothing: the connection fails at once and says why.
#[test]
fn no_real_camera() {
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let auto = Arc::new(AtomicBool::new(true));
    let w = Worker::spawn(
        none("replay="),
        q,
        Cache::at(None),
        auto,
        false,
        Taps::default(),
        || {},
    );
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    wait(&w, 5.0, |u| match u {
        Up::Info(i) if i.conn == Conn::Off && i.tries == 1 => Some(()),
        _ => None,
    });
    let s = wait(&w, 5.0, |u| match u {
        Up::Note(s, true) => Some(s),
        _ => None,
    });
    assert_eq!(
        s,
        "connect: X5DESK_TEST without realcam reaches no real camera (replay= simulates one)"
    );
}

/// Connect, album with metadata and favourites, thumbnails from the camera and then from the disk cache; battery
/// and file notifications; an unplug.
#[test]
fn album_and_cache() {
    let d = dir("album");
    let f = card(&NAMES);
    f.lock().unwrap().favs = vec![(
        "/DCIM/Camera01/VID_20260117_141148_00_635.insv".into(),
        true,
    )];
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, sim) = spawn(&f, 50_000_000, q, Cache::at(Some(d.join("thumbs"))));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    // connected: identity and options come together
    let i = conn(&w, Conn::On);
    assert_eq!(i.id.as_ref().unwrap().model, "Insta360 X5");
    assert_eq!(i.wifi.unwrap().0, "X5 SIM001.OSC");
    assert!(i.skew.is_some_and(|s| (29..=31).contains(&s)));
    assert_eq!(i.storage.unwrap().total, 500_000_000_000);
    let v = album(&w);
    assert_eq!(v.len(), 5);
    let rec = v.iter().find(|i| i.uris[0].ends_with("_635.insv")).unwrap();
    assert_eq!(
        (rec.kind, rec.uris.len(), rec.ms, rec.date, rec.fav),
        (Kind::Video, 2, 61_000, 20260117141148, true)
    );
    let raw = v.iter().find(|i| i.uris[0].ends_with("_621.jpg")).unwrap();
    assert_eq!((raw.kind, raw.uris.len()), (Kind::Photo, 2));
    let mut n = 0;
    let s = stats(&w, &mut n);
    // the proxy without its main file also has a trailer thumbnail
    assert_eq!((n, s.cam, s.cached, s.bytes), (5, 5, 0, 5 * nv12().len()));

    w.tx.send(Cmd::Disconnect).unwrap();
    conn(&w, Conn::Off);
    // an entry a crash left empty (rename without fsync) comes from the camera again and is rewritten
    let e = std::fs::read_dir(d.join("thumbs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(&e, b"").unwrap();
    let k = count(&f, link::code::READ_EXTRA);
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    assert_eq!(album(&w).len(), 5);
    let mut n = 0;
    let s = stats(&w, &mut n);
    assert_eq!((n, s.cam, s.cached), (5, 1, 4));
    assert_eq!(
        count(&f, link::code::READ_EXTRA),
        k + 1,
        "the other thumbnails from the warm cache"
    );
    assert_eq!(std::fs::metadata(&e).unwrap().len(), 8 + 320 * 160 * 4);

    let sim = sim.lock().unwrap().clone().unwrap();
    let b = pb::BatteryNote {
        battery: Some(pb::Battery {
            level: 42,
            ..Default::default()
        }),
    };
    sim.note(8195, &b.encode_to_vec());
    wait(&w, 2.0, |u| match u {
        Up::Info(i) if i.battery.as_ref().is_some_and(|b| b.level == 42) => Some(()),
        _ => None,
    });
    // a file appeared (capture stopped): the album is listed again
    f.lock()
        .unwrap()
        .uris
        .push("/DCIM/Camera01/IMG_20260118_120546_00_649.jpg".into());
    sim.note(8201, &pb::StoppedNote::default().encode_to_vec());
    assert_eq!(album(&w).len(), 6);
    sim.unplug();
    conn(&w, Conn::Off);
    wait(&w, 2.0, |u| match u {
        Up::Note(s, true) if s.contains("link lost") => Some(()),
        _ => None,
    });
    drop(w);
    std::fs::remove_dir_all(&d).unwrap();
}

/// Files the camera lists under names that are no safe file names (out of the download folder on Windows, a device)
/// stay out of the album, said in a note; so does one that appears later.
#[test]
fn unsafe_names() {
    let bad = [
        r"..\..\AppData\Roaming\x.lrv",
        r"C:\Users\Public\x.lrv",
        "CON.lrv",
    ];
    let f = card(&[&NAMES[..2], &bad[..]].concat());
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, sim) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    let n = wait(&w, 5.0, |u| match u {
        Up::Note(s, true) if s.starts_with("album:") => Some(s),
        _ => None,
    });
    assert!(
        n.contains("3 files left out") && n.contains("CON.lrv"),
        "{n}"
    );
    let v = album(&w);
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(v[0].uris.len(), 2);
    assert!(
        v.iter()
            .flat_map(|i| &i.uris)
            .all(|u| album::safe(album::name(u)))
    );
    f.lock().unwrap().uris.push("/DCIM/Camera01/nul.lrv".into());
    sim.lock()
        .unwrap()
        .clone()
        .unwrap()
        .note(8201, &pb::StoppedNote::default().encode_to_vec());
    assert_eq!(album(&w).len(), 1);
}

/// A low battery warns (20 % or less, not charging): the battery-low notification gives an error note and the level
/// the screens show; 21 % and a charging camera do not.
#[test]
fn low_battery() {
    use pb::battery::Power::{self, *};
    let f = card(&NAMES[..1]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, sim) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    assert!(!low(conn(&w, Conn::On).battery.as_ref().unwrap()));
    let sim = sim.lock().unwrap().clone().unwrap();
    let b = |l, p: Power| {
        Some(pb::Battery {
            level: l,
            power: p as i32,
            ..Default::default()
        })
    };
    let n = pb::BatteryLowNote {
        battery: b(9, Battery),
    };
    sim.note(8196, &n.encode_to_vec());
    let s = wait(&w, 2.0, |u| match u {
        Up::Note(s, true) => Some(s),
        _ => None,
    });
    assert!(s.starts_with("9 %, low: charge the camera"), "{s}");
    let i = conn(&w, Conn::On);
    assert!(low(i.battery.as_ref().unwrap()));
    for (l, p, want) in [
        (20, Battery, true),
        (21, Battery, false),
        (9, Adapter, false),
    ] {
        let n = pb::BatteryNote { battery: b(l, p) };
        sim.note(8195, &n.encode_to_vec());
        let i = wait(&w, 2.0, |u| match u {
            Up::Info(i) if i.battery == b(l, p) => Some(i),
            _ => None,
        });
        assert_eq!(low(i.battery.as_ref().unwrap()), want, "{l} % {p:?}");
    }
    drop(w);
}

/// Every connect sets the camera clock once, in this order: identity, settings and capture status, then its two
/// WRITE_SETTINGS, then the listing; the note says so once both answered. A camera that refuses it still connects and
/// lists its album, the refusal in an error note after the connect note.
#[test]
fn connect_time() {
    let f = card(&NAMES[..2]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    let run = || {
        let n0 = f.lock().unwrap().log.len();
        w.tx.send(Cmd::Connect { clock: true }).unwrap();
        let (mut notes, mut n) = (vec![], None);
        wait(&w, 10.0, |u| {
            match u {
                Up::Note(s, e) => notes.push((s, e)),
                Up::Album(v, _) => n = Some(v.len()),
                _ => {}
            }
            let clk = |x: &(String, bool)| x.0.contains("clock") || x.0.starts_with("time sync");
            (n.is_some() && notes.iter().any(clk)).then_some(())
        });
        let l: Vec<(u16, Vec<u8>)> = (f.lock().unwrap().log[n0..].iter())
            .map(|l| (l.1, l.2.clone()))
            .collect();
        (notes, n.unwrap(), l)
    };
    let (t, _, off, tz, _) = clock();
    for i in 0..2 {
        let (notes, n, l) = run();
        let k: Vec<u16> = l.iter().map(|l| l.0).collect();
        let s: Vec<usize> = (0..k.len())
            .filter(|&i| k[i] == link::code::WRITE_SETTINGS)
            .collect();
        println!("connect {i}: requests {k:?}; notes {notes:?}");
        assert_eq!(n, 1);
        use link::code::*;
        assert!(s.len() == 2 && s[1] == s[0] + 1, "{k:?}");
        assert_eq!(
            k[..s[0]],
            [READ_SETTINGS, READ_SETTINGS, CAPTURE_STATUS],
            "{k:?}"
        );
        assert_eq!(k.get(s[1] + 1), Some(&LIST_FILES), "{k:?}");
        let set: Vec<pb::WriteSettings> = (s.iter())
            .map(|&i| pb::WriteSettings::decode(&l[i].1[..]).unwrap())
            .collect();
        assert_eq!(
            (&set[0].keys[..], &set[1].keys[..]),
            (&[12, 13, 175][..], &[175][..])
        );
        let o = set[0].settings.as_ref().unwrap();
        assert!(o.clock.abs_diff(t) <= 5);
        assert_eq!((o.utc_offset, &*o.zone), (off, &*tz));
        assert_eq!(set[1].settings.as_ref().unwrap().zone, tz);
        assert!(
            notes.len() == 1
                && !notes[0].1
                && notes[0].0.starts_with("connected to Insta360 X5 in ")
                && notes[0].0.contains("; camera clock set to ")
                && notes[0].0.ends_with(&format!("({tz})")),
            "{notes:?}"
        );
        w.tx.send(Cmd::Disconnect).unwrap();
        wait(&w, 5.0, |u| {
            matches!(u, Up::Note(s, _) if s == "disconnected").then_some(())
        });
    }
    f.lock().unwrap().refuse = vec![link::code::WRITE_SETTINGS];
    let (notes, n, l) = run();
    println!("refused: notes {notes:?}");
    assert_eq!(n, 1, "listed all the same");
    assert!(l.iter().any(|l| l.0 == link::code::LIST_FILES));
    assert!(
        notes.len() == 2
            && !notes[0].1
            && notes[0].0.starts_with("connected to Insta360 X5 in ")
            && !notes[0].0.contains("clock")
            && notes[1].1
            && notes[1].0.starts_with("time sync: status 500"),
        "{notes:?}"
    );
    drop(w);
}

/// A camera that never answers the clock's WRITE_SETTINGS holds nothing up (the connect waited for each answer, up to
/// 10 s, with Disconnect and Quit unhandled): the album is listed and listed again meanwhile, Disconnect and the
/// worker's end are handled at once, and the connect's notes come with the answers' timeout.
#[test]
fn silent_time() {
    let f = card(&NAMES[..2]);
    f.lock().unwrap().mute = vec![link::code::WRITE_SETTINGS];
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    assert_eq!(album(&w).len(), 1);
    let listed = ms(t);
    assert_eq!(count(&f, link::code::WRITE_SETTINGS), 2, "both sent");
    let t = Instant::now();
    w.tx.send(Cmd::Refresh).unwrap();
    album(&w);
    let again = ms(t);
    let t = Instant::now();
    w.tx.send(Cmd::Disconnect).unwrap();
    let mut notes = vec![];
    wait(&w, 5.0, |u| match u {
        Up::Note(s, _) if s == "disconnected" => Some(()),
        Up::Note(s, e) => {
            notes.push((s, e));
            None
        }
        _ => None,
    });
    let off = ms(t);
    assert!(notes.is_empty(), "{notes:?}");

    let (t, g) = (Instant::now(), count(&f, link::code::READ_SETTINGS));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    album(&w);
    let mut notes = vec![];
    wait(&w, 15.0, |u| match u {
        Up::Note(s, e) => {
            notes.push((s, e));
            (notes.len() == 2).then_some(())
        }
        _ => None,
    });
    let late = ms(t);
    assert!(
        notes[0].0.starts_with("connected to Insta360 X5 in ")
            && !notes[0].1
            && notes[1] == ("time sync: timeout".into(), true),
        "{notes:?}"
    );
    // the options not read again after the timeout: the connect's two only
    assert_eq!(count(&f, link::code::READ_SETTINGS), g + 2);

    w.tx.send(Cmd::Disconnect).unwrap();
    conn(&w, Conn::Off);
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    album(&w);
    let t = Instant::now();
    drop(w);
    let gone = ms(t);
    println!(
        "silent clock: listed in {listed:.0} ms and again in {again:.0} ms, disconnected in {off:.0} ms, its \
         timeout noted after {late:.0} ms, worker gone in {gone:.0} ms"
    );
    assert!(listed < 2000.0 && again < 1000.0 && off < 1000.0 && gone < 2000.0);
}

/// A download over four tunnel connections, cancelled, resumed after a restart of the worker from the queue file,
/// cut by an unplug, resumed after reconnecting; byte-identical at the end.
#[test]
fn download_resume() {
    let d = dir("dl");
    let name = "VID_20260116_152935_00_603.insv";
    let f = card(&[name]);
    let big: Arc<Vec<u8>> = Arc::new((0..9_000_011u32).map(|i| (i ^ i >> 11) as u8).collect());
    let uri = format!("/DCIM/Camera01/{name}");
    f.lock().unwrap().data.insert(uri.clone(), big.clone());
    let qf = d.join("downloads");
    let dst = d.join("out").join(name);
    let mut q = dl::Queue::load(Some(qf.clone()));
    q.add(&uri, dst.clone());
    let q = Arc::new(Mutex::new(q));
    // 4 × 3 MB/s: about 0.75 s for the whole file
    let rate = 3_000_000;
    let (w, _) = spawn(&f, rate, q.clone(), Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    until(&q, &|p| p.0 == St::Running && p.1 >= 2_000_000);
    q.lock().unwrap().cancel(0);
    let (_, had, total) = until(&q, &|p| p.0 == St::Paused);
    assert!(had < total && total == big.len() as u64, "{had} / {total}");
    assert_eq!(f.lock().unwrap().opens[&uri], 4, "four connections");
    let part = |e: &str| {
        let mut s = dst.as_os_str().to_owned();
        s.push(e);
        PathBuf::from(s)
    };
    assert!(part(".part").exists() && part(".part.todo").exists() && !dst.exists());
    drop(w);

    // the app starts again: the queue comes from its file
    let mut q = dl::Queue::load(Some(qf.clone()));
    assert_eq!(q.v[0].st, St::Paused);
    q.resume(0);
    let q = Arc::new(Mutex::new(q));
    let (w, sim) = spawn(&f, rate, q.clone(), Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    until(&q, &|p| p.0 == St::Running && p.2 > 0);
    // total and done of a resumed transfer are stored one after the other
    thread::sleep(Duration::from_millis(5));
    let (_, again, _) = prog(&q);
    assert!(again >= had, "resumed at {again}, had {had}");
    until(&q, &|p| p.1 >= again + 1_000_000);
    sim.lock().unwrap().as_ref().unwrap().unplug();
    conn(&w, Conn::Off);
    let (st, cut, _) = until(&q, &|p| p.0 != St::Running);
    assert_eq!(st, St::Queued);
    assert!(cut > again);
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    let p = wait(&w, 10.0, |u| match u {
        Up::Done(p) => Some(p),
        _ => None,
    });
    assert_eq!(p, dst);
    assert!(std::fs::read(&dst).unwrap() == *big);
    assert!(!part(".part").exists() && !part(".part.todo").exists());
    drop(w);
    assert_eq!(dl::Queue::load(Some(qf)).v[0].st, St::Done);
    std::fs::remove_dir_all(&d).unwrap();
}

/// A camera that stops taking data during a download over four connections (an X5 that then left app mode): the
/// session ends once the heartbeat's packet out times out (5 s), not after a 5 s timeout per connection's close too;
/// the note says the camera disconnected and why, the download waits in the queue saying so and resumes on the next
/// connect, which clears that; byte-identical at the end.
#[test]
fn stalled_camera() {
    let d = dir("stall");
    let name = "VID_20260116_152935_00_603.insv";
    let f = card(&[name]);
    let big: Arc<Vec<u8>> = Arc::new((0..9_000_011u32).map(|i| (i ^ i >> 7) as u8).collect());
    let uri = format!("/DCIM/Camera01/{name}");
    f.lock().unwrap().data.insert(uri.clone(), big.clone());
    let dst = d.join("out").join(name);
    let mut q = dl::Queue::load(None);
    q.add(&uri, dst.clone());
    let q = Arc::new(Mutex::new(q));
    // 4 × 300 kB/s: 7.5 s for the whole file
    let (w, sim) = spawn(&f, 300_000, q.clone(), Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    until(&q, &|p| p.0 == St::Running && p.1 >= 1_000_000);
    let t = Instant::now();
    sim.lock().unwrap().as_ref().unwrap().stall();
    let note = wait(&w, 15.0, |u| match u {
        Up::Note(s, true) if s.starts_with("link lost") => Some(s),
        _ => None,
    });
    let lost = t.elapsed();
    assert_eq!(
        note,
        "link lost: the camera disconnected, it stopped taking data (timed out)"
    );
    // the download's own thread sees the link go after the note, in the worker's next step
    let (st, had, _) = until(&q, &|p| p.0 != St::Running);
    assert_eq!(
        (st, &q.lock().unwrap().v[0].err[..]),
        (St::Queued, dl::GONE)
    );
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    until(&q, &|p| p.0 == St::Running && p.1 >= had);
    assert!(q.lock().unwrap().v[0].err.is_empty());
    let p = wait(&w, 15.0, |u| match u {
        Up::Done(p) => Some(p),
        _ => None,
    });
    assert!(p == dst && std::fs::read(&dst).unwrap() == *big);
    println!(
        "stalled camera: link lost {:.1} s after the stall, the download resumed at {had} B",
        lost.as_secs_f64()
    );
    assert!(lost < Duration::from_secs(7), "{lost:?}");
    drop(w);
    std::fs::remove_dir_all(&d).unwrap();
}

/// A video capture puts the files off limits: the running download goes back to the queue with what it has, nothing
/// starts while the capture runs, the download resumes once it stops; byte-identical at the end.
#[test]
fn capture_hold() {
    let d = dir("hold");
    let name = "VID_20260116_152935_00_603.insv";
    let f = card(&[name]);
    let big: Arc<Vec<u8>> = Arc::new((0..6_000_007u32).map(|i| (i ^ i >> 9) as u8).collect());
    let uri = format!("/DCIM/Camera01/{name}");
    f.lock().unwrap().data.insert(uri.clone(), big.clone());
    let dst = d.join(name);
    let mut q = dl::Queue::load(None);
    q.add(&uri, dst.clone());
    let q = Arc::new(Mutex::new(q));
    // 4 × 1 MB/s: about 1.5 s for the whole file
    let (w, sim) = spawn(&f, 1_000_000, q.clone(), Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    until(&q, &|p| p.0 == St::Running && p.1 >= 1_000_000);
    let sim = sim.lock().unwrap().clone().unwrap();
    let st = |s: i32| {
        pb::CaptureNote {
            state: s,
            ..Default::default()
        }
        .encode_to_vec()
    };
    sim.note(8208, &st(1));
    wait(&w, 2.0, |u| match u {
        Up::Info(i) if i.busy => Some(()),
        _ => None,
    });
    let (_, had, total) = until(&q, &|p| p.0 == St::Queued);
    let opens = f.lock().unwrap().opens[&uri];
    thread::sleep(Duration::from_millis(500));
    let (st1, now, _) = prog(&q);
    assert_eq!(
        (st1, f.lock().unwrap().opens[&uri]),
        (St::Queued, opens),
        "nothing starts while it records"
    );
    assert!(now < total, "{now} of {total}: stopped");
    sim.note(8208, &st(0));
    until(&q, &|p| p.0 == St::Running && p.2 > 0);
    thread::sleep(Duration::from_millis(5));
    let again = prog(&q).1;
    assert!(again >= had, "resumed at {again}, had {had}");
    let p = wait(&w, 10.0, |u| match u {
        Up::Done(p) => Some(p),
        _ => None,
    });
    assert_eq!(p, dst);
    assert!(std::fs::read(&dst).unwrap() == *big);
    drop(w);
    std::fs::remove_dir_all(&d).unwrap();
}

/// At quit nothing new starts: the download the session's close cuts goes back to the queue, and the import queued
/// behind it (its file there) waits for the next run instead of starting while the worker waits for that end.
#[test]
fn quit_import() {
    let d = dir("quit");
    let name = "VID_20260116_152935_00_603.insv";
    let f = card(&[name]);
    let uri = format!("/DCIM/Camera01/{name}");
    f.lock()
        .unwrap()
        .data
        .insert(uri.clone(), Arc::new(vec![5; 8_000_000]));
    let src = d.join("card/DCIM/Camera01/IMG_20260118_124432_00_659.jpg");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(&src, vec![9u8; 100_000]).unwrap();
    let (qf, dst) = (
        d.join("downloads"),
        d.join("IMG_20260118_124432_00_659.jpg"),
    );
    let mut q = dl::Queue::load(Some(qf.clone()));
    q.add(&uri, d.join(name));
    q.add(&format!("file://{}", src.display()), dst.clone());
    let q = Arc::new(Mutex::new(q));
    // 4 × 1 MB/s: 2 s for the download
    let (w, _) = spawn(&f, 1_000_000, q.clone(), Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    until(&q, &|p| p.0 == St::Running && p.1 > 0);
    drop(w);
    let st: Vec<St> = (dl::Queue::load(Some(qf)).v.iter()).map(|x| x.st).collect();
    thread::sleep(Duration::from_millis(200));
    let mut part = dst.clone().into_os_string();
    part.push(".part");
    println!("after quit: {st:?}");
    assert_eq!(st, [St::Queued, St::Queued]);
    assert!(
        !dst.exists() && !Path::new(&part).exists(),
        "the import ran"
    );
    std::fs::remove_dir_all(&d).unwrap();
}

/// Delete passes: a batch the camera refuses goes again one URI at a time, what a fresh listing still has gets another
/// pass, a single URI it refuses ends it.
#[test]
fn delete_passes() {
    let names: Vec<String> = (0..9)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    f.lock().unwrap().stuck =
        HashMap::from([(u[0].clone(), 1), (u[3].clone(), 2), (u[6].clone(), 3)]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    assert_eq!(album(&w).len(), 9);
    connected_with_clock(&w, &f);
    let run = |v: &[String]| {
        let n0 = f.lock().unwrap().log.len();
        w.tx.send(Cmd::Delete(v.to_vec())).unwrap();
        let s = wait(&w, 10.0, |u| match u {
            Up::Note(s, e) => Some((s, e)),
            _ => None,
        });
        let left = album(&w).len();
        let n: Vec<usize> = f.lock().unwrap().log[n0..]
            .iter()
            .filter(|l| l.1 == link::code::DELETE_FILES)
            .map(|l| pb::DeleteFiles::decode(&l.2[..]).unwrap().uris.len())
            .collect();
        (s, n, left)
    };
    let ok = |s: &str| (s.to_string(), false);
    assert_eq!(
        run(&u[0..3]),
        (ok("deleted 3 of 3 files"), vec![3, 1, 1, 1], 6)
    );
    assert_eq!(run(&u[3..6]), (ok("deleted 3 of 3 files"), vec![3, 1], 3));
    let (s, n, left) = run(&u[6..9]);
    assert!(s.1 && s.0.starts_with("delete: status 500"), "{s:?}");
    assert_eq!((n, left), (vec![3, 1], 3));
    drop(w);
}

/// Delete in batches of 200, 150 ms apart; favourites; format, each followed by a fresh album; time sync (unix: two
/// WRITE_SETTINGS, then the clock read).
#[test]
fn commands() {
    let names: Vec<String> = (0..450)
        .map(|i| format!("IMG_20260118_12{:02}{:02}_00_{i:03}.jpg", i / 60, i % 60))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    assert_eq!(album(&w).len(), 450);
    connected_with_clock(&w, &f);
    let after = |w: &Worker| {
        let s = wait(w, 10.0, |u| match u {
            Up::Note(s, e) => Some((s, e)),
            _ => None,
        });
        assert!(!s.1, "{}", s.0);
        (s.0, album(w))
    };
    let uris: Vec<String> = f.lock().unwrap().uris.clone();
    let n0 = f.lock().unwrap().log.len();
    w.tx.send(Cmd::Delete(uris.clone())).unwrap();
    let (s, v) = after(&w);
    assert_eq!((s.as_str(), v.len()), ("deleted 450 of 450 files", 0));
    let dels: Vec<(Instant, Vec<String>)> = f.lock().unwrap().log[n0..]
        .iter()
        .filter(|l| l.1 == link::code::DELETE_FILES)
        .map(|l| (l.0, pb::DeleteFiles::decode(&l.2[..]).unwrap().uris))
        .collect();
    assert_eq!(
        dels.iter().map(|d| d.1.len()).collect::<Vec<_>>(),
        [200, 200, 50]
    );
    assert!(
        dels.windows(2)
            .all(|p| p[1].0 - p[0].0 >= Duration::from_millis(150))
    );
    assert_eq!(
        dels.iter().flat_map(|d| d.1.clone()).collect::<Vec<_>>(),
        uris
    );

    let u = "/DCIM/Camera01/VID_20260116_152935_00_603.insv".to_string();
    f.lock().unwrap().uris.push(u.clone());
    w.tx.send(Cmd::Fav(vec![(u.clone(), true)])).unwrap();
    let (_, v) = after(&w);
    assert!(v[0].fav);
    let l = f.lock().unwrap().log.clone();
    let s = l
        .iter()
        .rev()
        .find(|l| l.1 == link::code::SET_FAVORITES)
        .unwrap();
    let s = &pb::SetFavorites::decode(&s.2[..]).unwrap().flags[0];
    assert_eq!((&*s.path, s.on), (&*u, 1));
    assert!((s.modified - clock().1).abs() <= 2);

    w.tx.send(Cmd::Format).unwrap();
    after(&w);
    let l = f.lock().unwrap().log.clone();
    assert!(l.iter().any(|l| l.1 == link::code::ERASE && l.2.is_empty()));

    // the clock
    {
        let n0 = f.lock().unwrap().log.len();
        w.tx.send(Cmd::Time).unwrap();
        let s = wait(&w, 10.0, |u| match u {
            Up::Note(s, e) => Some((s, e)),
            _ => None,
        });
        assert!(!s.1 && s.0.starts_with("camera clock set to "), "{s:?}");
        let l = f.lock().unwrap().log[n0..].to_vec();
        use link::code::*;
        let k: Vec<u16> = (l.iter().map(|l| l.1))
            .filter(|&c| c != READ_EXTRA)
            .collect();
        assert_eq!(k, [WRITE_SETTINGS, WRITE_SETTINGS, READ_SETTINGS]);
        let set: Vec<pb::WriteSettings> = l
            .iter()
            .filter(|l| l.1 == link::code::WRITE_SETTINGS)
            .map(|l| pb::WriteSettings::decode(&l.2[..]).unwrap())
            .collect();
        let (t, _, off, tz, _) = clock();
        assert_eq!(set.len(), 2);
        assert_eq!(
            (&set[0].keys[..], &set[1].keys[..]),
            (&[12, 13, 175][..], &[175][..])
        );
        let o = set[0].settings.as_ref().unwrap();
        assert!(o.clock.abs_diff(t) <= 2);
        assert_eq!((o.utc_offset, &*o.zone), (off, &*tz));
        assert_eq!(set[1].settings.as_ref().unwrap().zone, tz);
    }
    drop(w);
}

/// The local clock helper agrees with the date tool: the offset now, and the standard one (no DST, the smaller of
/// mid-January's and mid-July's) in the favourite timestamp.
#[test]
#[cfg(unix)] // the date tool is unix's; `clock_text` checks the rest everywhere
fn local_clock() {
    let (t, l, off, tz, s) = clock();
    assert!(!tz.is_empty() && s.len() == 19, "{tz} {s}");
    let z = |a: &[&str]| {
        let o = std::process::Command::new("date").args(a).output().ok()?;
        let z = String::from_utf8_lossy(&o.stdout);
        let z = z.trim();
        let m = z.get(1..3)?.parse::<i64>().ok()? * 3600 + z.get(3..5)?.parse::<i64>().ok()? * 60;
        Some(if z.starts_with('-') { -m } else { m })
    };
    // the 15th of month m: macOS's date has no -d
    let d = |m: &str| {
        let d = format!("{}-{m}-15", &s[..4]);
        match cfg!(target_os = "macos") {
            true => z(&["-j", "-f", "%Y-%m-%d", &d, "+%z"]),
            false => z(&["-d", &d, "+%z"]),
        }
    };
    let (Some(n), Some(a), Some(b)) = (z(&["+%z"]), d("01"), d("07")) else {
        return eprintln!("no date tool: skipping the comparison");
    };
    println!("{tz}: now {n:+} s, January {a:+} s, July {b:+} s");
    assert_eq!(n, off as i64);
    assert_eq!(l - t as i64, a.min(b));
}

/// The clock gives an IANA zone and the local time that the offset makes of unix time (Windows: the zone from its
/// calendar, the time from [`stamp`]; unix: libc's, which [`stamp`] has to agree with).
#[test]
fn clock_text() {
    let (t, _, off, tz, s) = clock();
    println!("{tz}: {s}, UTC{off:+} s");
    assert!(tz.contains('/') || tz == "UTC", "{tz}");
    assert_eq!(s, stamp(t as i64 + off as i64));
}

/// Unix time as a date and time across leap days, centuries and before 1970.
#[test]
fn stamp_dates() {
    for (t, s) in [
        (0, "1970-01-01 00:00:00"),
        (-1, "1969-12-31 23:59:59"),
        (951_782_400, "2000-02-29 00:00:00"),
        (951_868_800, "2000-03-01 00:00:00"),
        (1_709_251_199, "2024-02-29 23:59:59"),
        (1_798_761_599, "2026-12-31 23:59:59"),
        (4_107_542_400, "2100-03-01 00:00:00"),
        (-2_203_891_200, "1900-03-01 00:00:00"),
        (-62_135_596_800, "0001-01-01 00:00:00"),
    ] {
        assert_eq!(stamp(t), s, "{t}");
    }
}

/// [`stamp`] agrees with libc's UTC calendar every 1 000 003 s from 1600 to 2400.
#[test]
#[cfg(unix)] // the reference is libc's gmtime_r
fn stamp_libc() {
    let mut n = 0;
    for t in (-11_676_096_000i64..13_569_465_600).step_by(1_000_003) {
        // SAFETY: gmtime_r only writes the tm it is given.
        let tm = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            libc::gmtime_r(&(t as libc::time_t), &mut tm);
            tm
        };
        let s = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        );
        assert_eq!(stamp(t), s, "{t}");
        n += 1;
    }
    assert!(n > 25_000, "{n}");
}

/// No delete while the camera records (its files are off limits): the album keeps what it showed, its Delete is refused
/// with a note and nothing goes out; once the recording stops it goes through.
#[test]
fn delete_recording() {
    let f = card(&NAMES[..3]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, sim) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    let v = album(&w);
    connected(&w);
    let sim = sim.lock().unwrap().clone().unwrap();
    let st = |s: i32| {
        pb::CaptureNote {
            state: s,
            ..Default::default()
        }
        .encode_to_vec()
    };
    let note = |w: &Worker| {
        wait(w, 10.0, |u| match u {
            Up::Note(s, e) => Some((s, e)),
            _ => None,
        })
    };
    sim.note(8208, &st(1));
    wait(&w, 2.0, |u| match u {
        Up::Info(i) if i.busy => Some(()),
        _ => None,
    });
    let u = v[0].uris.clone();
    w.tx.send(Cmd::Delete(u.clone())).unwrap();
    let s = note(&w);
    println!("recording: {s:?}");
    assert!(s.1 && s.0.contains("recording"), "{s:?}");
    assert_eq!(count(&f, link::code::DELETE_FILES), 0);
    sim.note(8208, &st(0));
    wait(&w, 2.0, |u| match u {
        Up::Info(i) if !i.busy => Some(()),
        _ => None,
    });
    w.tx.send(Cmd::Delete(u.clone())).unwrap();
    assert_eq!(
        note(&w),
        (format!("deleted {0} of {0} files", u.len()), false)
    );
    assert!(count(&f, link::code::DELETE_FILES) > 0);
    drop(w);
}

/// A connect asked to leave the camera clock (an agent's) sends no WRITE_SETTINGS, and its notes come all the same; so
/// do the worker's reconnects after a lost link (automatic, the X5 still in app mode): after 2 s, and at once when the
/// camera comes back on the bus (a glitch re-enumerates it). The app's own connect still sets it, so does its
/// auto-connect of a camera plugged in after a disconnect.
#[test]
fn connect_no_clock() {
    let f = card(&NAMES[..2]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, sim) = spawn(&f, 50_000_000, q, Cache::at(None));
    let set = || count(&f, link::code::WRITE_SETTINGS);
    let unplug = || sim.lock().unwrap().as_ref().unwrap().unplug();
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    assert_eq!(album(&w).len(), 1);
    let n = connected(&w);
    assert!(!n.contains("clock"), "{n}");
    // on the bus in app mode, auto-connect on: the link lost is connected again after 2 s
    w.tx.send(Cmd::Plug(Plug::App)).unwrap();
    unplug();
    conn(&w, Conn::Off);
    wait(&w, 10.0, |u| match u {
        Up::Info(i) if i.conn == Conn::On => Some(()),
        _ => None,
    });
    let n = connected(&w);
    println!("reconnected: {n}");
    assert!(!n.contains("clock"), "{n}");
    assert_eq!(set(), 0, "no WRITE_SETTINGS");
    // the camera off the bus and back (no timer: it was not in app mode when the link went)
    w.tx.send(Cmd::Plug(Plug::None)).unwrap();
    unplug();
    conn(&w, Conn::Off);
    w.tx.send(Cmd::Plug(Plug::App)).unwrap();
    let t = Instant::now();
    let n = connected(&w);
    println!(
        "back on the bus: {n} after {:.0} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    assert!(
        !n.contains("clock") && t.elapsed() < Duration::from_secs(2),
        "{n}"
    );
    assert_eq!(set(), 0, "no WRITE_SETTINGS");
    w.tx.send(Cmd::Disconnect).unwrap();
    conn(&w, Conn::Off);
    {
        w.tx.send(Cmd::Connect { clock: true }).unwrap();
        let n = connected(&w);
        assert!(n.contains("; camera clock set to "), "{n}");
        assert_eq!(set(), 2);
        // an agent's session closed: a camera plugged in after it is the app's to connect, with the clock
        w.tx.send(Cmd::Disconnect).unwrap();
        conn(&w, Conn::Off);
        w.tx.send(Cmd::Connect { clock: false }).unwrap();
        connected(&w);
        w.tx.send(Cmd::Disconnect).unwrap();
        conn(&w, Conn::Off);
        w.tx.send(Cmd::Plug(Plug::None)).unwrap();
        w.tx.send(Cmd::Plug(Plug::App)).unwrap();
        let n = connected(&w);
        assert!(n.contains("; camera clock set to "), "{n}");
        assert_eq!(set(), 4);
    }
    drop(w);
}

/// The first clock-enabled connection sets the clock where [`clock`] finds an IANA zone. Without one
/// the worker sends a separate notice after "connected" and leaves it alone.
fn connected_with_clock(w: &Worker, f: &Fake) {
    connected(w);
    let zone = !clock().3.is_empty();
    if !zone {
        wait(w, 5.0, |u| match u {
            Up::Note(s, e) => {
                assert!(!e && s.starts_with("camera clock not set"), "{s}");
                Some(())
            }
            _ => None,
        });
    }
    assert_eq!(f.lock().unwrap().clk.is_some(), zone);
}

/// The Delete guard asks the camera too, its notification aside: a capture it reports without one (one just started,
/// its note on the way; one a card's album left unread at the connect) refuses the Delete and, a video one, puts the
/// files off limits; an interval or starlapse refuses it and leaves the album listed; idle, the Delete goes through.
#[test]
fn delete_unnoted() {
    use pb::CaptureState as C;
    let f = card(&NAMES[..3]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, sim) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    let u = album(&w)[0].uris.clone();
    connected_with_clock(&w, &f);
    let sim = sim.lock().unwrap().clone().unwrap();
    use link::code::{CAPTURE_STATUS, DELETE_FILES};
    // the Delete's note, whether an Info before it showed the camera busy, the status reads and deletes it made
    let del = |st: C| {
        f.lock().unwrap().cap = st as i32;
        let (s0, d0) = (count(&f, CAPTURE_STATUS), count(&f, DELETE_FILES));
        w.tx.send(Cmd::Delete(u.clone())).unwrap();
        let mut busy = false;
        let s = wait(&w, 10.0, |x| match x {
            Up::Info(i) => {
                busy |= i.busy;
                None
            }
            Up::Note(s, e) => Some((s, e)),
            _ => None,
        });
        let n = (count(&f, CAPTURE_STATUS) - s0, count(&f, DELETE_FILES) - d0);
        println!("{st:?}: {s:?}, busy {busy}, {n:?}");
        (s, busy, n)
    };
    let (s, busy, n) = del(C::Recording);
    assert!(
        s.1 && s.0.contains("recording") && busy && n == (1, 0),
        "{s:?}"
    );
    // its note that it stopped: the album listed again
    f.lock().unwrap().cap = 0;
    let idle = pb::CaptureNote::default().encode_to_vec();
    sim.note(8208, &idle);
    album(&w);
    for st in [C::Starlapse, C::IntervalPhotos] {
        let (s, busy, n) = del(st);
        assert!(
            s.1 && s.0.contains("recording") && !busy && n == (1, 0),
            "{s:?}"
        );
    }
    let (s, _, n) = del(C::Idle);
    assert_eq!(s, (format!("deleted {0} of {0} files", u.len()), false));
    // its fresh listing may have asked for the status too by now
    assert!(n.0 >= 1 && n.1 > 0, "{n:?}");
    drop(w);
}

/// No IANA zone known ([`clock`] found none; Windows when its calendar fails): a connect asked to set the camera clock
/// leaves it, said once for the worker's connects, and Sync time is refused; nothing of the clock goes out.
#[test]
fn no_zone() {
    // a zone is known everywhere but on a Windows whose calendar fails, which a test cannot bring about
    let tz = clock().3;
    if !tz.is_empty() {
        return eprintln!("IANA zone {tz} known: skipping");
    }
    let f = card(&NAMES[..2]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    let mut said = vec![];
    for _ in 0..2 {
        w.tx.send(Cmd::Connect { clock: true }).unwrap();
        // the connect's notes come after the listing
        album(&w);
        w.tx.send(Cmd::Disconnect).unwrap();
        wait(&w, 5.0, |u| match u {
            Up::Note(s, _) if s == "disconnected" => Some(()),
            Up::Note(s, e) => {
                said.push((s, e));
                None
            }
            _ => None,
        });
    }
    println!("notes: {said:?}");
    let not = |s: &(String, bool)| s.0.starts_with("camera clock not set");
    assert!(
        said.len() == 3 && said.iter().filter(|s| not(s)).count() == 1 && said.iter().all(|s| !s.1),
        "{said:?}"
    );
    assert!(
        said[0].0.starts_with("connected") && not(&said[1]) && said[2].0.starts_with("connected")
    );
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    connected(&w);
    w.tx.send(Cmd::Time).unwrap();
    let s = wait(&w, 5.0, |u| match u {
        Up::Note(s, e) => Some((s, e)),
        _ => None,
    });
    assert!(
        s.1 && s.0.starts_with("time sync: no IANA time zone"),
        "{s:?}"
    );
    assert_eq!(count(&f, link::code::WRITE_SETTINGS), 0);
    drop(w);
}

/// Every report of the worker's, in short: what a tee is compared by.
fn tag(u: &Up) -> String {
    match u {
        Up::Info(i) => format!(
            "info {:?} {:?} {:?}",
            i.conn,
            i.id.as_ref().map(|x| &x.serial),
            i.busy
        ),
        Up::Album(v, _) => format!("album {:?}", v.iter().map(|x| &x.key).collect::<Vec<_>>()),
        Up::Thumb(k, t) => format!("thumb {k} {}", t.is_some()),
        Up::Done(p) => format!("done {}", p.display()),
        Up::Note(s, e) => format!("note {s} {e}"),
        Up::Stats(s) => format!("stats {} {}", s.cam, s.cached),
        Up::Acted(n, r) => format!("acted {n} {r:?}"),
    }
}

/// A tee drops a copy whose receiver is gone; the others go on getting every report.
#[test]
fn tees_prune() {
    let mut t = Tees::default();
    let ((a, ra), (b, rb)) = (mpsc::channel(), mpsc::channel());
    t.add(a);
    t.add(b);
    t.send(&1);
    drop(rb);
    t.send(&2);
    t.send(&3);
    assert_eq!(t.0.len(), 1);
    assert_eq!(ra.try_iter().collect::<Vec<_>>(), [1, 2, 3]);
}

/// A tee gets every report the app's channel gets, in its order, after the worker's current Info; a tee that comes
/// later first gets the current Info and the last album; one whose receiver went is dropped, the others go on.
#[test]
fn tee_reports() {
    let f = card(&NAMES);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    let (tx, early) = mpsc::channel();
    w.tx.send(Cmd::Tee(tx)).unwrap();
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    let mut main = vec![];
    wait(&w, 10.0, |u| {
        main.push(tag(&u));
        matches!(u, Up::Stats(_)).then_some(())
    });
    let mut tee = vec![];
    while tee.last().is_none_or(|t: &String| !t.starts_with("stats")) {
        tee.push(tag(&early.recv_timeout(Duration::from_secs(5)).unwrap()));
    }
    println!("{} reports, each on the tee too", main.len());
    assert_eq!(
        tee[0],
        tag(&Up::Info(Info::default())),
        "the Info it had first"
    );
    assert_eq!(tee[1..], main[..]);
    let last = main
        .iter()
        .rev()
        .find(|t| t.starts_with("album"))
        .unwrap()
        .clone();
    // a late tee: the current Info and the last album first
    let (tx, late) = mpsc::channel();
    w.tx.send(Cmd::Tee(tx)).unwrap();
    let first: Vec<Up> = (0..2)
        .map(|_| late.recv_timeout(Duration::from_secs(5)).unwrap())
        .collect();
    assert!(matches!(&first[0], Up::Info(i) if i.conn == Conn::On && i.id.is_some()));
    assert_eq!(tag(&first[1]), last);
    // the early tee gone: the late one gets the next reports all the same
    drop(early);
    w.tx.send(Cmd::Refresh).unwrap();
    let a = album(&w);
    let got = wait_on(&late, |u| matches!(u, Up::Album(..)).then(|| tag(&u)));
    assert_eq!(got, tag(&Up::Album(a, Instant::now())));
    drop(w);
}

/// The next report on a tee that `f` takes.
fn wait_on<T>(rx: &Receiver<Up>, mut f: impl FnMut(Up) -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let u = rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .expect("timed out");
        if let Some(t) = f(u) {
            return t;
        }
    }
}

/// State and bytes done of a queue's item `i`.
fn item(q: &dl::Shared, i: usize) -> (St, u64) {
    let g = q.lock().unwrap();
    (g.v[i].st, g.v[i].prog.done.load(Relaxed))
}

/// A card of big files with their bytes; their URIs.
fn big(names: &[&str], n: u32) -> (Fake, Vec<String>) {
    let f = card(names);
    let u = f.lock().unwrap().uris.clone();
    for (k, x) in u.iter().enumerate() {
        let b: Vec<u8> = (0..n).map(|i| (i ^ i >> (7 + k)) as u8).collect();
        f.lock().unwrap().data.insert(x.clone(), Arc::new(b));
    }
    (f, u)
}

const VIDS: [&str; 4] = [
    "VID_20260116_152935_00_603.insv",
    "VID_20260117_141148_00_635.insv",
    "VID_20260118_101010_00_640.insv",
    "VID_20260119_101010_00_641.insv",
];

/// The app's queue and the agents' lane share the camera: one transfer at a time, the app's first. Queued together,
/// the app's goes first; an app item queued while the lane's runs goes as soon as that one ends, before the lane's
/// next ones.
#[test]
fn two_queues() {
    let d = dir("lanes");
    let names = [
        VIDS[0],
        VIDS[1],
        VIDS[2],
        VIDS[3],
        "VID_20260120_101010_00_642.insv",
    ];
    let (f, u) = big(&names, 3_000_000);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    q.lock().unwrap().add(&u[0], d.join("a"));
    let l = Arc::new(Mutex::new(dl::Queue::load(None)));
    l.lock().unwrap().add(&u[1], d.join("b"));
    // 4 × 1 MB/s: about 0.75 s a file
    let (w, _) = spawn(&f, 1_000_000, q.clone(), Cache::at(None));
    let (ack, acked) = mpsc::channel();
    w.tx.send(Cmd::Lane(Some(l.clone()), ack)).unwrap();
    acked.recv_timeout(Duration::from_secs(5)).unwrap();
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    // the order the items run in until all are done, and the looks that found two running. Both queues are read
    // under both locks: the worker takes one at a time, the end it collects before the start that follows it
    let order = || {
        let (mut seen, mut both) = (vec![], 0);
        let t = Instant::now();
        loop {
            let (a, b) = (q.lock().unwrap(), l.lock().unwrap());
            let st = |g: &dl::Queue, n: &str| -> Vec<(String, St)> {
                (g.v.iter().enumerate())
                    .map(|(i, x)| (format!("{n} {i}"), x.st))
                    .collect()
            };
            let v = [st(&a, "app"), st(&b, "lane")].concat();
            drop((a, b));
            let run: Vec<&String> = (v.iter())
                .filter(|x| x.1 == St::Running)
                .map(|x| &x.0)
                .collect();
            both += (run.len() > 1) as usize;
            for x in run {
                if !seen.contains(x) {
                    seen.push(x.clone())
                }
            }
            if v.iter().all(|x| x.1 == St::Done) {
                return (seen, both);
            }
            assert!(t.elapsed() < Duration::from_secs(15), "stuck at {v:?}");
            thread::sleep(Duration::from_millis(1));
        }
    };
    assert_eq!(
        order(),
        (vec!["app 0".into(), "lane 0".into()], 0),
        "the app's first"
    );
    // the lane's runs with another behind it; the app's queued meanwhile goes next
    l.lock().unwrap().add(&u[2], d.join("c"));
    l.lock().unwrap().add(&u[3], d.join("x"));
    until_st(&l, 1, St::Running);
    q.lock().unwrap().add(&u[4], d.join("e"));
    let (seen, both) = order();
    println!("after the lane's: {seen:?}");
    assert_eq!(
        (seen, both),
        (vec!["lane 1".into(), "app 1".into(), "lane 2".into()], 0),
        "the app's before the lane's next"
    );
    drop(w);
    std::fs::remove_dir_all(&d).unwrap();
}

/// Waits until a queue's item `i` is in state `s`.
fn until_st(q: &dl::Shared, i: usize, s: St) -> u64 {
    let t = Instant::now();
    loop {
        let x = item(q, i);
        if x.0 == s {
            return x.1;
        }
        assert!(t.elapsed() < Duration::from_secs(15), "stuck at {x:?}");
        thread::sleep(Duration::from_millis(2));
    }
}

/// A file the lane finished is reported to the tees, never on the app's own channel (the Library's downloaded list);
/// the app's own finished files go to both.
#[test]
fn lane_done() {
    let d = dir("lanedone");
    let (f, u) = big(&VIDS[..2], 1_000_000);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    q.lock().unwrap().add(&u[0], d.join("a"));
    let l = Arc::new(Mutex::new(dl::Queue::load(None)));
    l.lock().unwrap().add(&u[1], d.join("b"));
    let (w, _) = spawn(&f, 4_000_000, q, Cache::at(None));
    let (tx, tee) = mpsc::channel();
    w.tx.send(Cmd::Tee(tx)).unwrap();
    let (ack, acked) = mpsc::channel();
    w.tx.send(Cmd::Lane(Some(l), ack)).unwrap();
    acked.recv_timeout(Duration::from_secs(5)).unwrap();
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    let done: Vec<PathBuf> = (0..2)
        .map(|_| {
            wait_on(&tee, |u| match u {
                Up::Done(p) => Some(p),
                _ => None,
            })
        })
        .collect();
    assert_eq!(done, [d.join("a"), d.join("b")]);
    assert_eq!(
        std::fs::read(d.join("b")).unwrap(),
        *f.lock().unwrap().data[&u[1]]
    );
    // all the app's channel got up to the album of a Refresh after the lane's end (the connect's album first)
    w.tx.send(Cmd::Refresh).unwrap();
    let (mut mine, mut albums) = (vec![], 0);
    wait(&w, 10.0, |x| {
        match x {
            Up::Done(p) => mine.push(p),
            Up::Album(..) => albums += 1,
            _ => {}
        }
        (albums == 2).then_some(())
    });
    assert_eq!(mine, [d.join("a")], "only the app's own");
    drop(w);
    std::fs::remove_dir_all(&d).unwrap();
}

/// The lane let go of mid-download: its running file stops with its `.part` kept, the queue saved (an item added since
/// is in its file) with that file queued or paused, acked within the worker's end bound once the transfer ended (its
/// bytes done, `.part` and sidecar no longer change after the ack). Taken again it resumes from the `.part`; a new lane
/// replacing it mid-download lets it go the same way, then runs its own; byte-identical at the end.
#[test]
fn lane_detach() {
    let d = dir("lanedetach");
    let (f, u) = big(&VIDS[..2], 9_000_011);
    let small: Vec<u8> = (0..1_000_003u32).map(|i| (i ^ i >> 5) as u8).collect();
    f.lock().unwrap().data.insert(u[1].clone(), Arc::new(small));
    let lf = d.join("mcp-downloads");
    let ext = |p: &Path, e: &str| {
        let mut s = p.as_os_str().to_owned();
        s.push(e);
        PathBuf::from(s)
    };
    let (b, c) = (d.join("out/b.insv"), d.join("out/c.insv"));
    let mut lq = dl::Queue::load(Some(lf.clone()));
    lq.add(&u[0], b.clone());
    lq.save();
    let l = Arc::new(Mutex::new(lq));
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    // 4 × 300 kB/s: 7.5 s a file
    let (w, _) = spawn(&f, 300_000, q, Cache::at(None));
    let (tx, tee) = mpsc::channel();
    w.tx.send(Cmd::Tee(tx)).unwrap();
    let lane = |x: Option<dl::Shared>| {
        let (ack, acked) = mpsc::channel();
        let t = Instant::now();
        w.tx.send(Cmd::Lane(x, ack)).unwrap();
        acked.recv_timeout(Duration::from_secs(5)).unwrap();
        t.elapsed()
    };
    lane(Some(l.clone()));
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    // what the lane `l`'s running file has: bytes done, its `.part`'s length, its sidecar
    let has = |l: &dl::Shared| {
        let n = std::fs::metadata(ext(&b, ".part")).unwrap().len();
        let t = std::fs::read_to_string(ext(&b, ".part.todo")).unwrap();
        (item(l, 0).1, n, t)
    };
    // once the lane was let go of: its file `n` items, the first stopped; what the file had at the ack (`at`) the same
    // 300 ms later
    let stopped = |l: &dl::Shared, at: (u64, u64, String), n: usize| {
        let v = dl::Queue::load(Some(lf.clone())).v;
        thread::sleep(Duration::from_millis(300));
        let now = has(l);
        println!(
            "let go of at {} B: saved {:?}, .part {} B then {} B",
            at.0,
            v.iter().map(|x| x.st).collect::<Vec<_>>(),
            at.1,
            now.1
        );
        assert_eq!(v.len(), n, "saved");
        assert!(matches!(v[0].st, St::Queued | St::Paused), "{:?}", v[0].st);
        assert_eq!(now, at, "the transfer went on after the ack");
        assert!(at.0 < 9_000_011 && !b.exists());
    };
    until_st(&l, 0, St::Running);
    let t = Instant::now();
    while item(&l, 0).1 < 1_000_000 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(5));
    }
    // a change not in the file yet: an item behind the running one
    l.lock().unwrap().add(&u[1], d.join("out/b2.insv"));
    let took = lane(None);
    let at = has(&l);
    println!("let go of in {:.0} ms", took.as_secs_f64() * 1e3);
    assert!(took < Duration::from_secs(3), "{took:?}");
    stopped(&l, at, 2);
    // taken again from its file: on from the `.part` (total and done of a resumed transfer are stored one after the
    // other)
    let mut lq = dl::Queue::load(Some(lf.clone()));
    lq.resume(0);
    let had = item(&l, 0).1;
    let l = Arc::new(Mutex::new(lq));
    lane(Some(l.clone()));
    until_st(&l, 0, St::Running);
    let t = Instant::now();
    while l.lock().unwrap().v[0].prog.total.load(Relaxed) == 0 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    thread::sleep(Duration::from_millis(5));
    let again = item(&l, 0).1;
    assert!(again >= had, "resumed at {again}, had {had}");
    while item(&l, 0).1 < had + 500_000 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(5));
    }
    // another lane replaces it mid-download: this one let go of as above (another change first), the new one's file
    // runs
    l.lock().unwrap().add(&u[1], d.join("out/b3.insv"));
    let mut l2 = dl::Queue::load(None);
    l2.add(&u[1], c.clone());
    let l2 = Arc::new(Mutex::new(l2));
    let took = lane(Some(l2.clone()));
    let at = has(&l);
    assert!(took < Duration::from_secs(3), "{took:?}");
    stopped(&l, at, 3);
    let p = wait_on(&tee, |x| match x {
        Up::Done(p) => Some(p),
        _ => None,
    });
    assert_eq!(p, c);
    assert_eq!(std::fs::read(&c).unwrap(), *f.lock().unwrap().data[&u[1]]);
    drop(w);
    std::fs::remove_dir_all(&d).unwrap();
}

/// The lane's running download is held while the camera captures (back in its queue with what arrived, nothing
/// starts) and resumes once it stops, at each hold: the capture note, a listing and a delete's guard that find the
/// camera recording; at the worker's end it goes back into its queue stopped, the queue saved, its `.part` no longer
/// growing.
#[test]
fn lane_hold_quit() {
    let d = dir("lanehold");
    let (f, u) = big(&VIDS[..1], 9_000_011);
    let lf = d.join("mcp-downloads");
    let dst = d.join("b.insv");
    let mut part = dst.clone().into_os_string();
    part.push(".part");
    let mut lq = dl::Queue::load(Some(lf.clone()));
    lq.add(&u[0], dst.clone());
    let l = Arc::new(Mutex::new(lq));
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    // 4 × 500 kB/s: 4.5 s for the file
    let (w, sim) = spawn(&f, 500_000, q, Cache::at(None));
    let (ack, acked) = mpsc::channel();
    w.tx.send(Cmd::Lane(Some(l.clone()), ack)).unwrap();
    acked.recv_timeout(Duration::from_secs(5)).unwrap();
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    until_st(&l, 0, St::Running);
    let t = Instant::now();
    while item(&l, 0).1 < 500_000 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(5));
    }
    let sim = sim.lock().unwrap().clone().unwrap();
    let st = |s: i32| {
        pb::CaptureNote {
            state: s,
            ..Default::default()
        }
        .encode_to_vec()
    };
    sim.note(8208, &st(1));
    let had = until_st(&l, 0, St::Queued);
    let opens = f.lock().unwrap().opens[&u[0]];
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        (item(&l, 0).0, f.lock().unwrap().opens[&u[0]]),
        (St::Queued, opens),
        "nothing starts while it records"
    );
    sim.note(8208, &st(0));
    until_st(&l, 0, St::Running);
    let t = Instant::now();
    while l.lock().unwrap().v[0].prog.total.load(Relaxed) == 0 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    thread::sleep(Duration::from_millis(5));
    let again = item(&l, 0).1;
    assert!(again >= had, "resumed at {again}, had {had}");
    while item(&l, 0).1 < again + 300_000 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(5));
    }
    // the other holds: `c` finds the camera recording; a listing that finds it idle lets the download go on
    let held = |c: Cmd| {
        f.lock().unwrap().cap = pb::CaptureState::Recording as i32;
        w.tx.send(c).unwrap();
        let had = until_st(&l, 0, St::Queued);
        let opens = f.lock().unwrap().opens[&u[0]];
        thread::sleep(Duration::from_millis(300));
        assert_eq!(
            (item(&l, 0).0, f.lock().unwrap().opens[&u[0]]),
            (St::Queued, opens),
            "nothing starts while it records"
        );
        f.lock().unwrap().cap = 0;
        w.tx.send(Cmd::Refresh).unwrap();
        until_st(&l, 0, St::Running);
        // on: the restarted transfer's total in, then more than it had
        let on = || l.lock().unwrap().v[0].prog.total.load(Relaxed) > 0 && item(&l, 0).1 > had;
        let t = Instant::now();
        while !on() || item(&l, 0).1 < had + 200_000 {
            assert!(t.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(2));
        }
    };
    held(Cmd::Refresh);
    let c = Box::new(Cmd::Delete(vec![u[0].clone()]));
    held(Cmd::Ask { n: 1, c });
    let r = wait(&w, 10.0, |x| match x {
        Up::Acted(1, r) => Some(r),
        _ => None,
    });
    assert!(r.as_ref().is_err_and(|e| e.contains("recording")), "{r:?}");
    // a change not in the file yet; the end tells the download to stop (not cut by the session's close: no reason)
    l.lock().unwrap().add(&u[0], d.join("b2.insv"));
    drop(w);
    let v = dl::Queue::load(Some(lf)).v;
    let n = std::fs::metadata(&part).unwrap().len();
    thread::sleep(Duration::from_millis(300));
    let m = std::fs::metadata(&part).unwrap().len();
    println!(
        "at the end: {:?} {:?}, .part {n} B then {m} B",
        v[0].st, v[0].err
    );
    assert_eq!(v.len(), 2, "saved");
    assert!(
        matches!(v[0].st, St::Queued | St::Paused) && v[0].err.is_empty(),
        "{:?}",
        v[0].st
    );
    assert!(n == m && n < 9_000_011 && !dst.exists());
    std::fs::remove_dir_all(&d).unwrap();
}

/// An asked delete or favourite flag answers by its number, not in a note: a delete with a batch the camera refuses
/// (one by one then) and a delete of the app's sent right after it each get their own outcome, the app's waiting for
/// the agent's end, and the other way round; a flag set; refusals (recording, not connected, a command not to ask for)
/// say why, nothing sent.
#[test]
fn asked_delete() {
    let names: Vec<String> = (0..16)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    f.lock().unwrap().stuck = HashMap::from([(u[0].clone(), 1), (u[12].clone(), 1)]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, sim) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    assert_eq!(album(&w).len(), 16);
    connected(&w);
    let ask = |n, c: Cmd| Cmd::Ask { n, c: Box::new(c) };
    // the two deletes' outcomes and notes in their order; their requests
    let both = |n0: usize| {
        let mut seen = vec![];
        wait(&w, 15.0, |x| {
            match x {
                Up::Acted(n, r) => seen.push(format!("acted {n} {r:?}")),
                Up::Note(s, e) => seen.push(format!("note {s} {e}")),
                _ => {}
            }
            (seen.len() == 2).then_some(())
        });
        println!("{seen:?}");
        let dels: Vec<Vec<String>> = f.lock().unwrap().log[n0..]
            .iter()
            .filter(|l| l.1 == link::code::DELETE_FILES)
            .map(|l| pb::DeleteFiles::decode(&l.2[..]).unwrap().uris)
            .collect();
        (seen, dels)
    };
    let n0 = f.lock().unwrap().log.len();
    w.tx.send(ask(7, Cmd::Delete(u[0..6].to_vec()))).unwrap();
    w.tx.send(Cmd::Delete(u[6..9].to_vec())).unwrap();
    let (seen, dels) = both(n0);
    let a = Acted {
        done: u[0..6].to_vec(),
        ..Default::default()
    };
    assert_eq!(
        seen,
        [
            format!("acted 7 {:?}", Ok::<_, String>(a)),
            "note deleted 3 of 3 files false".to_string()
        ]
    );
    // the agent's requests (a batch, then one by one) all before the app's
    assert_eq!(
        dels.iter().map(Vec::len).collect::<Vec<_>>(),
        [6, 1, 1, 1, 1, 1, 1, 3]
    );
    assert_eq!(dels[7], u[6..9]);
    // the app's first (a batch refused, then one by one), an asked one sent while it runs
    let n0 = f.lock().unwrap().log.len();
    w.tx.send(Cmd::Delete(u[12..14].to_vec())).unwrap();
    w.tx.send(ask(12, Cmd::Delete(u[14..16].to_vec()))).unwrap();
    let (seen, dels) = both(n0);
    let a = Acted {
        done: u[14..16].to_vec(),
        ..Default::default()
    };
    assert_eq!(
        seen,
        [
            "note deleted 2 of 2 files false".to_string(),
            format!("acted 12 {:?}", Ok::<_, String>(a))
        ]
    );
    assert_eq!(
        dels,
        [&u[12..14], &u[12..13], &u[13..14], &u[14..16]].map(<[String]>::to_vec)
    );
    let v = album(&w);
    assert_eq!(v.len(), 3);
    // a flag
    w.tx.send(ask(8, Cmd::Fav(vec![(u[9].clone(), true)])))
        .unwrap();
    let r = wait(&w, 10.0, |x| match x {
        Up::Acted(8, r) => Some(r),
        Up::Note(s, e) => panic!("a note: {s} {e}"),
        _ => None,
    });
    assert_eq!(r.unwrap().done, [u[9].clone()]);
    // refused: a command not to ask for, the camera recording, no camera
    let refused = |n, c| {
        w.tx.send(ask(n, c)).unwrap();
        wait(&w, 10.0, |x| match x {
            Up::Acted(k, r) if k == n => Some(r.unwrap_err()),
            Up::Note(s, e) => panic!("a note: {s} {e}"),
            _ => None,
        })
    };
    assert_eq!(refused(9, Cmd::Format), "not a command to ask for");
    let d0 = count(&f, link::code::DELETE_FILES);
    f.lock().unwrap().cap = pb::CaptureState::Recording as i32;
    assert!(refused(10, Cmd::Delete(vec![u[10].clone()])).contains("recording"));
    f.lock().unwrap().cap = 0;
    let idle = pb::CaptureNote::default().encode_to_vec();
    sim.lock().unwrap().as_ref().unwrap().note(8208, &idle);
    album(&w);
    w.tx.send(Cmd::Disconnect).unwrap();
    wait(&w, 5.0, |u| {
        matches!(u, Up::Note(s, _) if s == "disconnected").then_some(())
    });
    assert_eq!(
        refused(11, Cmd::Delete(vec![u[10].clone()])),
        "not connected"
    );
    assert_eq!(count(&f, link::code::DELETE_FILES), d0, "nothing sent");
    drop(w);
}

/// A long delete (a batch refused, then one file every 150 ms) leaves the worker free between its passes: the app's
/// download runs and finishes, a Refresh lists the album; a Disconnect stops it after the pass running, held up by no
/// listing. An asked one says what went (answered), what was left and why; the app's says so in its note, the last: the
/// favourite flags sent before the Disconnect waited for the delete and are refused before it (not connected), the
/// app's in a note and counted in the stop note, an agent's by its number.
#[test]
fn delete_disconnect() {
    let names: Vec<String> = (0..40)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let mut all: Vec<&str> = names.iter().map(String::as_str).collect();
    all.push(VIDS[0]);
    let f = card(&all);
    let u = f.lock().unwrap().uris.clone();
    let vid = u[40].clone();
    f.lock()
        .unwrap()
        .data
        .insert(vid.clone(), Arc::new(vec![3; 2_000_000]));
    f.lock().unwrap().stuck = HashMap::from([(u[0].clone(), 1), (u[20].clone(), 1)]);
    let d = dir("deldisc");
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 1_000_000, q.clone(), Cache::at(None));
    let dels = || count(&f, link::code::DELETE_FILES);
    let run = |n: Option<u64>, v: &[String]| {
        w.tx.send(Cmd::Connect { clock: false }).unwrap();
        album(&w);
        connected(&w);
        let d0 = dels();
        let c = Cmd::Delete(v.to_vec());
        w.tx.send(match n {
            Some(n) => Cmd::Ask { n, c: Box::new(c) },
            None => c,
        })
        .unwrap();
        d0
    };
    // the asked one, the app's download (2 MB at 4 × 1 MB/s) and a Refresh meanwhile
    let d0 = run(Some(3), &u[0..20]);
    q.lock().unwrap().add(&vid, d.join("v.insv"));
    let p = wait(&w, 10.0, |x| match x {
        Up::Done(p) => Some(p),
        Up::Acted(..) => panic!("the delete ended first"),
        _ => None,
    });
    assert_eq!(p, d.join("v.insv"));
    w.tx.send(Cmd::Refresh).unwrap();
    wait(&w, 10.0, |x| match x {
        Up::Album(..) => Some(()),
        Up::Acted(..) => panic!("the delete ended first"),
        _ => None,
    });
    let k = dels() - d0;
    println!("{k} delete requests while downloading and listing");
    assert!(k < 21, "{k}");
    // a camera that would not answer a listing (10 s a page) does not hold the Disconnect up
    f.lock().unwrap().mute = vec![link::code::LIST_FILES];
    let t = Instant::now();
    w.tx.send(Cmd::Disconnect).unwrap();
    let mut off = false;
    let (r, k) = wait(&w, 15.0, |x| match x {
        Up::Info(i) => {
            off |= i.conn == Conn::Off;
            None
        }
        Up::Acted(3, r) => Some((r.unwrap(), dels() - d0)),
        _ => None,
    });
    let took = t.elapsed();
    f.lock().unwrap().mute.clear();
    assert!(off, "the session closed, then the outcome");
    assert!(took < Duration::from_secs(3), "{took:?}");
    thread::sleep(Duration::from_millis(400));
    assert_eq!(dels() - d0, k, "none after the stop");
    println!(
        "stopped after {k} requests: {} done, {} left",
        r.done.len(),
        r.left.len()
    );
    // the batch, then one file a request: k - 1 answered
    assert_eq!(r.stopped.as_deref(), Some("disconnected"));
    assert_eq!((r.done.len(), r.failed.len()), (k - 1, 0));
    assert_eq!([&r.done[..], &r.left[..]].concat(), u[0..20]);
    // the app's own: its note says so
    let (tx, tee) = mpsc::channel();
    w.tx.send(Cmd::Tee(tx)).unwrap();
    let d0 = run(None, &u[20..40]);
    let t = Instant::now();
    while dels() - d0 < 4 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(5));
    }
    let favs = || count(&f, link::code::SET_FAVORITES);
    let s0 = favs();
    w.tx.send(Cmd::Fav(vec![(u[39].clone(), true)])).unwrap();
    let c = Box::new(Cmd::Fav(vec![(u[38].clone(), true)]));
    w.tx.send(Cmd::Ask { n: 9, c }).unwrap();
    w.tx.send(Cmd::Disconnect).unwrap();
    // the notes and outcomes until quiet
    let mut n = vec![];
    while let Ok(x) = w.rx.recv_timeout(Duration::from_millis(400)) {
        if matches!(x, Up::Note(..) | Up::Acted(..)) {
            n.push(tag(&x))
        }
    }
    let k = dels() - d0;
    println!("{n:?}");
    // after the disconnect's own note and the flags' refusals: the last, the one the Camera pane shows
    let stop = format!(
        "delete: stopped after {} of 20 files: disconnected; 1 camera change not sent",
        k - 1
    );
    let no = || "not connected".to_string();
    assert_eq!(
        n[n.len().saturating_sub(4)..],
        [
            Up::Note("disconnected".into(), false),
            Up::Note(no(), true),
            Up::Acted(9, Err(no())),
            Up::Note(stop, true)
        ]
        .map(|x| tag(&x))
    );
    let r = wait_on(&tee, |x| match x {
        Up::Acted(9, r) => Some(r),
        _ => None,
    });
    assert_eq!(r, Err(no()), "on the tee");
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        (favs(), dels() - d0),
        (s0, k),
        "nothing sent after the stop"
    );
    drop(w);
    std::fs::remove_dir_all(&d).unwrap();
}

/// The notes that come until the worker is quiet for 400 ms.
fn notes(w: &Worker) -> Vec<(String, bool)> {
    let mut v = vec![];
    while let Ok(x) = w.rx.recv_timeout(Duration::from_millis(400)) {
        if let Up::Note(s, e) = x {
            v.push((s, e))
        }
    }
    v
}

/// A lost link, the camera's shutdown and a recording begun stop the app's delete after the pass running; its note
/// says why and comes last (after the lost link's or the shutdown's own), the one the Camera pane shows.
#[test]
fn delete_stops() {
    let names: Vec<String> = (0..30)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    // a batch refused: one file every 150 ms then
    f.lock().unwrap().stuck =
        HashMap::from([(u[0].clone(), 1), (u[10].clone(), 1), (u[20].clone(), 1)]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, sim) = spawn(&f, 50_000_000, q, Cache::at(None));
    let dels = || count(&f, link::code::DELETE_FILES);
    let start = |v: &[String]| {
        w.tx.send(Cmd::Connect { clock: false }).unwrap();
        album(&w);
        connected(&w);
        let d0 = dels();
        w.tx.send(Cmd::Delete(v.to_vec())).unwrap();
        let t = Instant::now();
        while dels() - d0 < 3 {
            assert!(t.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(5));
        }
        d0
    };
    // the last notes once quiet; the batch refused first: a file a request after it
    let last = |d0: usize, n: usize| {
        let v = notes(&w);
        println!("{v:?}");
        (v[v.len() - n..].to_vec(), dels() - d0 - 1)
    };
    // the link lost (its event; an unplug could fail the request running instead)
    let d0 = start(&u[0..10]);
    w.tx.send(Cmd::Ev(1, Event::Closed(Error::NoDevice)))
        .unwrap();
    let (v, k) = last(d0, 2);
    let why = "link lost: the camera disconnected, it left USB";
    let stop = format!("delete: stopped after {k} of 10 files: {why}");
    assert_eq!(v, [(why.into(), true), (stop, true)]);
    // the camera shut down
    let d0 = start(&u[10..20]);
    let sim = || sim.lock().unwrap().clone().unwrap();
    sim().note(8197, &pb::ShutdownNote::default().encode_to_vec());
    let (v, k) = last(d0, 2);
    let stop = format!("delete: stopped after {k} of 10 files: the camera shut down");
    assert_eq!(v, [("the camera shut down".into(), false), (stop, true)]);
    // a recording begun
    let d0 = start(&u[20..30]);
    let st = |s: i32| {
        pb::CaptureNote {
            state: s,
            ..Default::default()
        }
        .encode_to_vec()
    };
    sim().note(8208, &st(1));
    let (v, k) = last(d0, 1);
    let stop = format!("delete: stopped after {k} of 10 files: the camera started recording");
    assert_eq!(v, [(stop, true)]);
    sim().note(8208, &st(0));
    drop(w);
}

/// The worker's end stops a delete after the pass running: an asked one says what went, what was left and why; one
/// asked behind it is refused, saying the worker ended.
#[test]
fn delete_quit() {
    let names: Vec<String> = (0..20)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    f.lock().unwrap().stuck = HashMap::from([(u[0].clone(), 1)]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    let (tx, tee) = mpsc::channel();
    w.tx.send(Cmd::Tee(tx)).unwrap();
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    album(&w);
    connected(&w);
    let dels = || count(&f, link::code::DELETE_FILES);
    let d0 = dels();
    let ask = |n, v: &[String]| Cmd::Ask {
        n,
        c: Box::new(Cmd::Delete(v.to_vec())),
    };
    w.tx.send(ask(5, &u[0..15])).unwrap();
    w.tx.send(ask(6, &u[15..20])).unwrap();
    let t = Instant::now();
    while dels() - d0 < 3 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(5));
    }
    drop(w);
    let k = dels() - d0;
    let acted: Vec<(u64, Result<Acted, String>)> = (tee.try_iter())
        .filter_map(|x| match x {
            Up::Acted(n, r) => Some((n, r)),
            _ => None,
        })
        .collect();
    println!("{k} requests: {acted:?}");
    let [(5, Ok(r)), (6, Err(e))] = &acted[..] else {
        panic!("{acted:?}")
    };
    assert_eq!(r.stopped.as_deref(), Some("the camera worker ended"));
    assert_eq!((r.done.len(), r.failed.len()), (k - 1, 0));
    assert_eq!([&r.done[..], &r.left[..]].concat(), u[0..15]);
    assert_eq!(e, "the camera worker ended");
}

/// What an asked favourite flag or delete reports when the camera refuses part of it: flags refused after a request
/// went through (its flags done, the refused request's failed and why, the rest left); a delete's single refused
/// (the file before it done, it failed and why, the rest left), files a batch's answer leaves on the camera through
/// five rounds, a listing after a round that fails (the round's files failed, saying so).
#[test]
fn asked_failures() {
    let names: Vec<String> = (0..10)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    let flags: Vec<String> = (0..250)
        .map(|i| format!("/DCIM/Camera01/F{i:03}.jpg"))
        .collect();
    f.lock().unwrap().nofav = vec![flags[150].clone()];
    f.lock().unwrap().stuck =
        HashMap::from([(u[1].clone(), 3), (u[4].clone(), 2), (u[5].clone(), 2)]);
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    album(&w);
    connected(&w);
    let ask = |n, c: Cmd| {
        w.tx.send(Cmd::Ask { n, c: Box::new(c) }).unwrap();
        wait(&w, 15.0, |x| match x {
            Up::Acted(k, r) if k == n => Some(r.unwrap()),
            _ => None,
        })
    };
    let uris = |v: &[(String, String)]| v.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
    let whys = |v: &[(String, String)], s: &str| v.iter().all(|x| x.1.starts_with(s));
    // 250 flags, 100 a request: the second request refused
    let r = ask(
        1,
        Cmd::Fav(flags.iter().map(|x| (x.clone(), true)).collect()),
    );
    assert_eq!(
        (&r.done[..], &uris(&r.failed)[..], &r.left[..]),
        (&flags[..100], &flags[100..200], &flags[200..])
    );
    assert!(
        whys(&r.failed, "favorites: status 500"),
        "{:?}",
        r.failed[0]
    );
    assert!(
        r.stopped
            .as_ref()
            .is_some_and(|s| s.starts_with("favorites: status 500")),
        "{r:?}"
    );
    assert_eq!(
        f.lock().unwrap().favs.len(),
        100,
        "the first request's flags set"
    );
    // the batch refused, then one by one: u[1] refused every time
    let r = ask(2, Cmd::Delete(u[0..3].to_vec()));
    assert_eq!(
        (&r.done[..], &uris(&r.failed)[..], &r.left[..]),
        (&u[0..1], &u[1..2], &u[2..3])
    );
    assert!(whys(&r.failed, "status 500"), "{r:?}");
    assert!(
        r.stopped
            .as_ref()
            .is_some_and(|s| s.starts_with("delete: status 500")),
        "{r:?}"
    );
    // a batch's answer leaves u[4] and u[5] each round
    let r = ask(3, Cmd::Delete(u[3..6].to_vec()));
    let five = "still on the camera after five tries".to_string();
    let a = Acted {
        done: vec![u[3].clone()],
        failed: vec![(u[4].clone(), five.clone()), (u[5].clone(), five)],
        ..Default::default()
    };
    assert_eq!(r, a);
    // the listing after the round fails
    f.lock().unwrap().refuse = vec![link::code::LIST_FILES];
    let r = ask(4, Cmd::Delete(u[6..8].to_vec()));
    f.lock().unwrap().refuse.clear();
    assert!(
        r.done.is_empty() && r.left.is_empty() && r.stopped.is_none(),
        "{r:?}"
    );
    assert_eq!(uris(&r.failed), u[6..8]);
    let why = "its delete was answered; the listing after it failed: status 500";
    assert!(whys(&r.failed, why), "{r:?}");
    drop(w);
}

/// An asked delete beside a lane goes in requests of a few files (`ASKED`), the worker free between them: the app's
/// download and the lane's finish, a Refresh lists the album, all before its outcome; a Disconnect stops it after the
/// request running: the answered requests' files done, the rest left.
#[test]
fn asked_batches() {
    let names: Vec<String> = (0..150)
        .map(|i| format!("IMG_20260118_12{:02}{:02}_00_{i:03}.jpg", i / 60, i % 60))
        .collect();
    let mut all: Vec<&str> = names.iter().map(String::as_str).collect();
    all.extend(&VIDS[..2]);
    let f = card(&all);
    let u = f.lock().unwrap().uris.clone();
    for (k, x) in u[150..].iter().enumerate() {
        let b = Arc::new(vec![k as u8 + 1; 1_000_000]);
        f.lock().unwrap().data.insert(x.clone(), b);
    }
    let d = dir("askbatch");
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let l = Arc::new(Mutex::new(dl::Queue::load(None)));
    // 4 × 4 MB/s: under 0.1 s a file
    let (w, _) = spawn(&f, 4_000_000, q.clone(), Cache::at(None));
    let (tx, tee) = mpsc::channel();
    w.tx.send(Cmd::Tee(tx)).unwrap();
    let (ack, acked) = mpsc::channel();
    w.tx.send(Cmd::Lane(Some(l.clone()), ack)).unwrap();
    acked.recv_timeout(Duration::from_secs(5)).unwrap();
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    album(&w);
    connected(&w);
    let dels = || count(&f, link::code::DELETE_FILES);
    let n0 = f.lock().unwrap().log.len();
    let d0 = dels();
    let c = Box::new(Cmd::Delete(u[..150].to_vec()));
    w.tx.send(Cmd::Ask { n: 4, c }).unwrap();
    q.lock().unwrap().add(&u[150], d.join("a.insv"));
    l.lock().unwrap().add(&u[151], d.join("b.insv"));
    w.tx.send(Cmd::Refresh).unwrap();
    // the app's file and the Refresh's album on its channel, the lane's file on the tee
    let (mut mine, mut listed) = (None, false);
    wait(&w, 10.0, |x| {
        match x {
            Up::Done(p) => mine = Some(p),
            Up::Album(..) => listed = true,
            Up::Acted(..) => panic!("the delete ended first"),
            _ => {}
        }
        (mine.is_some() && listed).then_some(())
    });
    assert_eq!(mine, Some(d.join("a.insv")));
    let p = wait_on(&tee, |x| match x {
        Up::Done(p) if p != d.join("a.insv") => Some(p),
        Up::Acted(..) => panic!("the delete ended first"),
        _ => None,
    });
    assert_eq!(p, d.join("b.insv"));
    let t = Instant::now();
    while dels() - d0 < 3 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(2));
    }
    w.tx.send(Cmd::Disconnect).unwrap();
    let (r, k) = wait(&w, 10.0, |x| match x {
        Up::Acted(4, r) => Some((r.unwrap(), dels() - d0)),
        _ => None,
    });
    thread::sleep(Duration::from_millis(400));
    assert_eq!(dels() - d0, k, "none after the stop");
    let sizes: Vec<usize> = (f.lock().unwrap().log[n0..].iter())
        .filter(|l| l.1 == link::code::DELETE_FILES)
        .map(|l| pb::DeleteFiles::decode(&l.2[..]).unwrap().uris.len())
        .collect();
    println!(
        "stopped after {k} requests {sizes:?}: {} done, {} left",
        r.done.len(),
        r.left.len()
    );
    assert!((3..15).contains(&k) && sizes == vec![ASKED; k], "{sizes:?}");
    assert_eq!(r.stopped.as_deref(), Some("disconnected"));
    assert_eq!((r.done.len(), r.failed.len()), (k * ASKED, 0));
    assert_eq!([&r.done[..], &r.left[..]].concat(), u[..150]);
    drop(w);
    std::fs::remove_dir_all(&d).unwrap();
}

/// An asked delete on a worker without a lane (a headless host's own) goes in requests of up to `BATCH` URIs, as the
/// app's: only beside the app's queue are its requests short.
#[test]
fn asked_alone() {
    let names: Vec<String> = (0..30)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    album(&w);
    connected(&w);
    let n0 = f.lock().unwrap().log.len();
    let c = Box::new(Cmd::Delete(u.clone()));
    w.tx.send(Cmd::Ask { n: 1, c }).unwrap();
    let r = wait(&w, 15.0, |x| match x {
        Up::Acted(1, r) => Some(r.unwrap()),
        _ => None,
    });
    assert_eq!(r.done, u);
    let sizes: Vec<usize> = (f.lock().unwrap().log[n0..].iter())
        .filter(|l| l.1 == link::code::DELETE_FILES)
        .map(|l| pb::DeleteFiles::decode(&l.2[..]).unwrap().uris.len())
        .collect();
    assert_eq!(sizes, [30]);
    drop(w);
}

/// `Info::acting` while something of the app's own runs that a Disconnect would cut off: its connect (with the clock)
/// from its opening until the camera answered the clock sync (its listing, behind the slow answers on the link, comes
/// first; the connect's note after), its delete until its note; never an agent's connect (no clock) or asked delete.
#[test]
fn acting() {
    let names: Vec<String> = (0..4)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    // the reports' connection and flag (and the albums, as none) until a note or outcome `end` takes, and what it took
    let until = |end: &dyn Fn(&Up) -> bool| {
        let mut v = vec![];
        let x = wait(&w, 10.0, |x| match x {
            Up::Info(i) => {
                v.push(Some((i.conn, i.acting)));
                None
            }
            Up::Album(..) => {
                v.push(None);
                None
            }
            x if end(&x) => Some(tag(&x)),
            _ => None,
        });
        (v, x)
    };
    let note = |p: &'static str| move |x: &Up| matches!(x, Up::Note(s, _) if s.starts_with(p));
    let infos = |v: &[Option<(Conn, bool)>]| v.iter().flatten().copied().collect::<Vec<_>>();
    // up while it runs, then down for good, connected: where it went down
    let down = |v: &[Option<(Conn, bool)>]| {
        let k = (v.iter())
            .position(|x| x.is_some_and(|x| !x.1))
            .expect("down");
        let (up, after) = (infos(&v[..k]), infos(&v[k..]));
        assert!(!up.is_empty() && up.iter().all(|x| x.1), "{v:?}");
        assert!(after.iter().all(|x| *x == (Conn::On, false)), "{v:?}");
        (k, up)
    };
    use link::code::{DELETE_FILES, WRITE_SETTINGS};
    // the app's connect, its clock answered slowly: from the opening until the answers came, its note after
    f.lock().unwrap().slow = HashMap::from([(WRITE_SETTINGS, Duration::from_millis(300))]);
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    let (v, n) = until(&note("connected"));
    println!("the app's connect: {v:?}");
    assert!(n.contains("camera clock set to"), "{n}");
    let (k, up) = down(&v);
    assert!(up.contains(&(Conn::Connecting, true)) && up.contains(&(Conn::On, true)));
    let album = v.iter().position(Option::is_none);
    assert!(
        album.is_some_and(|a| a < k),
        "down after the answers: {v:?}"
    );
    // the app's delete, slow: until its note
    f.lock().unwrap().slow = HashMap::from([(DELETE_FILES, Duration::from_millis(300))]);
    w.tx.send(Cmd::Delete(u[0..2].to_vec())).unwrap();
    let (v, n) = until(&note("deleted"));
    println!("the app's delete: {v:?}");
    assert!(n.contains("deleted 2 of 2 files"), "{n}");
    down(&v);
    // an agent's connect and asked delete: never
    w.tx.send(Cmd::Disconnect).unwrap();
    let (v, _) = until(&note("disconnected"));
    assert!(infos(&v).iter().all(|x| !x.1), "{v:?}");
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    let (v, _) = until(&note("connected"));
    let i = infos(&v);
    assert!(
        i.iter().all(|x| !x.1) && i.contains(&(Conn::Connecting, false)),
        "{v:?}"
    );
    let c = Box::new(Cmd::Delete(u[2..4].to_vec()));
    w.tx.send(Cmd::Ask { n: 1, c }).unwrap();
    let (v, _) = until(&|x: &Up| matches!(x, Up::Acted(1, _)));
    assert!(infos(&v).iter().all(|x| !x.1), "{v:?}");
    drop(w);
}

/// An asked delete beside the app's queue (a lane) is refused when it starts if the app downloads one of its files:
/// one sent while the app's queue has it paused at once; one that waited for the app's slow delete, whose file the
/// app's user downloads since (stopped), once it is its turn; nothing of either sent. Without a lane (a host's own
/// worker) the app's queue is the host's, and an asked delete of a file paused there goes.
#[test]
fn asked_window_downloads() {
    let names: Vec<String> = (0..8)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    let d = dir("askwin");
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q.clone(), Cache::at(None));
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    album(&w);
    connected(&w);
    use link::code::DELETE_FILES;
    let ask = |n, v: &[String]| Cmd::Ask {
        n,
        c: Box::new(Cmd::Delete(v.to_vec())),
    };
    let acted = |n: u64| {
        wait(&w, 15.0, |x| match x {
            Up::Acted(k, r) if k == n => Some(r),
            _ => None,
        })
    };
    let paused = |i: usize| {
        let mut q = q.lock().unwrap();
        q.add(&u[i], d.join(&names[i]));
        let k = q.v.len() - 1;
        q.cancel(k)
    };
    // no lane: the queue is the host's own, its checks its own
    paused(0);
    w.tx.send(ask(1, &u[0..1])).unwrap();
    assert_eq!(acted(1).unwrap().done, u[0..1]);
    let l = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (ack, acked) = mpsc::channel();
    w.tx.send(Cmd::Lane(Some(l), ack)).unwrap();
    acked.recv_timeout(Duration::from_secs(5)).unwrap();
    // paused in the app's queue: refused at once
    paused(1);
    let d0 = count(&f, DELETE_FILES);
    w.tx.send(ask(2, &u[1..3])).unwrap();
    let e = acted(2).unwrap_err();
    assert!(
        e.contains("x5desk's window is downloading") && e.contains(&names[1]),
        "{e}"
    );
    assert_eq!(count(&f, DELETE_FILES), d0, "nothing sent");
    // behind the app's slow delete; the app's user queues one of its files meanwhile
    f.lock().unwrap().slow = HashMap::from([(DELETE_FILES, Duration::from_millis(500))]);
    w.tx.send(Cmd::Delete(u[3..4].to_vec())).unwrap();
    let t = Instant::now();
    while count(&f, DELETE_FILES) == d0 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(2));
    }
    w.tx.send(ask(3, &u[5..7])).unwrap();
    thread::sleep(Duration::from_millis(100));
    // (stopped at once: a small file would be done before the delete's turn)
    paused(6);
    let e = acted(3).unwrap_err();
    assert!(
        e.contains(&names[6]) && e.contains("nothing deleted"),
        "{e}"
    );
    assert_eq!(count(&f, DELETE_FILES), d0 + 1, "only the app's");
    let left = f.lock().unwrap().uris.clone();
    assert!(left.contains(&u[5]) && left.contains(&u[6]) && !left.contains(&u[3]));
    drop(w);
    std::fs::remove_dir_all(&d).unwrap();
}

/// A Disconnect sent during a round's last request stops the delete before that round's listing, so a camera slow to
/// answer a listing (here: never) does not hold it up: an asked delete's answered files (beside a lane, in requests of
/// `ASKED`) count as done, the app's note says all went.
#[test]
fn delete_listing_stop() {
    let names: Vec<String> = (0..60)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    let (ack, acked) = mpsc::channel();
    let l = Arc::new(Mutex::new(dl::Queue::load(None)));
    w.tx.send(Cmd::Lane(Some(l), ack)).unwrap();
    acked.recv_timeout(Duration::from_secs(5)).unwrap();
    use link::code::{DELETE_FILES, LIST_FILES};
    let dels = || count(&f, DELETE_FILES);
    // `c` sent with each request answered 300 ms after it came and no listing answered, the Disconnect once its
    // `k`-th request came: the delete's end and how long after the Disconnect
    let run = |c: Cmd, k: usize| {
        w.tx.send(Cmd::Connect { clock: false }).unwrap();
        album(&w);
        connected(&w);
        {
            let mut g = f.lock().unwrap();
            g.slow = HashMap::from([(DELETE_FILES, Duration::from_millis(300))]);
            g.mute = vec![LIST_FILES];
        }
        let d0 = dels();
        w.tx.send(c).unwrap();
        let t = Instant::now();
        while dels() - d0 < k {
            assert!(t.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(2));
        }
        let t = Instant::now();
        w.tx.send(Cmd::Disconnect).unwrap();
        let x = wait(&w, 15.0, |x| {
            let end = match &x {
                Up::Acted(..) => true,
                Up::Note(s, _) => s.starts_with("delete"),
                _ => false,
            };
            end.then_some(x)
        });
        let took = t.elapsed();
        {
            let mut g = f.lock().unwrap();
            (g.slow, g.mute) = Default::default();
        }
        println!("ended {took:?} after the Disconnect");
        assert_eq!(dels() - d0, k, "none after the stop");
        assert!(took < Duration::from_secs(3), "{took:?}");
        x
    };
    let ask = Cmd::Ask {
        n: 1,
        c: Box::new(Cmd::Delete(u[0..30].to_vec())),
    };
    let a = Acted {
        done: u[0..30].to_vec(),
        stopped: Some("disconnected".into()),
        ..Default::default()
    };
    assert_eq!(tag(&run(ask, 3)), tag(&Up::Acted(1, Ok(a))));
    // the app's: one request of 30
    let x = run(Cmd::Delete(u[30..60].to_vec()), 1);
    let s = "delete: stopped after 30 of 30 files: disconnected";
    assert_eq!(tag(&x), tag(&Up::Note(s.into(), true)));
    drop(w);
}

/// A delete that waited behind another starts after the commands sent meanwhile: a Disconnect sent during the first
/// one's last listing stops the second before its first request, its note (the last) saying so.
#[test]
fn delete_waiting_stop() {
    let names: Vec<String> = (0..20)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, _) = spawn(&f, 50_000_000, q, Cache::at(None));
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    album(&w);
    connected(&w);
    use link::code::{DELETE_FILES, LIST_FILES};
    let (d0, l0) = (count(&f, DELETE_FILES), count(&f, LIST_FILES));
    // a listing page answered 300 ms after it came
    f.lock().unwrap().slow = HashMap::from([(LIST_FILES, Duration::from_millis(300))]);
    // an agent's delete, one request, and the app's behind it
    let c = Box::new(Cmd::Delete(u[0..10].to_vec()));
    w.tx.send(Cmd::Ask { n: 1, c }).unwrap();
    w.tx.send(Cmd::Delete(u[10..20].to_vec())).unwrap();
    let t = Instant::now();
    while count(&f, LIST_FILES) == l0 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(2));
    }
    w.tx.send(Cmd::Disconnect).unwrap();
    let mut n = vec![];
    while let Ok(x) = w.rx.recv_timeout(Duration::from_millis(1500)) {
        if matches!(x, Up::Note(..) | Up::Acted(..)) {
            n.push(tag(&x))
        }
    }
    println!("{n:?}");
    let a = Acted {
        done: u[0..10].to_vec(),
        ..Default::default()
    };
    let stop = "delete: stopped after 0 of 10 files: disconnected";
    assert_eq!(
        n,
        [
            Up::Acted(1, Ok(a)),
            Up::Note("disconnected".into(), false),
            Up::Note(stop.into(), true)
        ]
        .map(|x| tag(&x))
    );
    assert_eq!(count(&f, DELETE_FILES) - d0, 1, "the app's sent nothing");
    assert_eq!(f.lock().unwrap().uris.len(), 10);
    drop(w);
}

/// A relist the camera asks for (its delete notification) waits for a running delete's end: no listing between the
/// delete's requests (an asked one beside a lane: `ASKED` a request), one album after it.
#[test]
fn delete_relist() {
    let names: Vec<String> = (0..60)
        .map(|i| format!("IMG_20260118_1200{i:02}_00_{i:03}.jpg"))
        .collect();
    let f = card(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let u = f.lock().unwrap().uris.clone();
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let (w, sim) = spawn(&f, 50_000_000, q, Cache::at(None));
    let (ack, acked) = mpsc::channel();
    let l = Arc::new(Mutex::new(dl::Queue::load(None)));
    w.tx.send(Cmd::Lane(Some(l), ack)).unwrap();
    acked.recv_timeout(Duration::from_secs(5)).unwrap();
    w.tx.send(Cmd::Connect { clock: false }).unwrap();
    album(&w);
    connected(&w);
    use link::code::{DELETE_FILES, LIST_FILES};
    // six requests, each answered 200 ms after it came: about 2 s
    f.lock().unwrap().slow = HashMap::from([(DELETE_FILES, Duration::from_millis(200))]);
    let n0 = f.lock().unwrap().log.len();
    let d0 = count(&f, DELETE_FILES);
    let c = Box::new(Cmd::Delete(u.clone()));
    w.tx.send(Cmd::Ask { n: 2, c }).unwrap();
    let t = Instant::now();
    while count(&f, DELETE_FILES) == d0 {
        assert!(t.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(2));
    }
    // a relist due 800 ms on, in the middle of the delete
    let sim = sim.lock().unwrap().clone().unwrap();
    sim.note(8279, &[]);
    let mut albums = 0;
    let r = wait(&w, 15.0, |x| match x {
        Up::Album(..) => {
            albums += 1;
            None
        }
        Up::Acted(2, r) => Some(r.unwrap()),
        _ => None,
    });
    assert_eq!(r.done, u);
    // until quiet: the delete's own album only
    while let Ok(x) = w.rx.recv_timeout(Duration::from_millis(1500)) {
        albums += matches!(x, Up::Album(..)) as usize
    }
    let l = f.lock().unwrap().log[n0..].to_vec();
    let at = |c: u16| -> Vec<Instant> { (l.iter()).filter(|x| x.1 == c).map(|x| x.0).collect() };
    let (d, ls) = (at(DELETE_FILES), at(LIST_FILES));
    let between = (ls.iter())
        .filter(|&&t| t > d[0] && t < d[d.len() - 1])
        .count();
    println!(
        "{} requests, {between} listings between them, {albums} albums",
        d.len()
    );
    assert_eq!((d.len(), between, albums), (6, 0, 1));
    drop(w);
}

/// The worker on fake card `f`'s simulated camera with auto-connect on and `tap`.
fn deferring(f: &Fake, tap: Taps) -> Worker {
    let f2 = f.clone();
    let connect: Connect = Box::new(move || {
        let ff = f2.clone();
        let files = move |u: &str| ff.lock().unwrap().data.get(u).cloned();
        Camera::sim(handler(f2.clone()), files, 50_000_000)
            .map(|(c, ev, _)| (c, ev))
            .into()
    });
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let auto = Arc::new(AtomicBool::new(true));
    Worker::spawn(connect, q, Cache::at(None), auto, false, tap, || {})
}

/// A camera plugged in for the app while `Tap::defer` is set (x5desk's window takes its agents' endpoint over) is not
/// connected, also over the worker's idle ticks; once it is cleared the worker connects it as the plug would have,
/// with the clock. Plugged out meanwhile, nothing is connected when it clears.
#[test]
fn deferred() {
    let f = card(&NAMES);
    let tap = Taps::default();
    tap.lock().unwrap().defer = true;
    let w = deferring(&f, tap.clone());
    w.tx.send(Cmd::Plug(Plug::App)).unwrap();
    wait(&w, 5.0, |u| match u {
        Up::Info(i) if i.plug == Some(Plug::App) => Some(()),
        _ => None,
    });
    // more than two idle ticks (250 ms each)
    thread::sleep(Duration::from_millis(700));
    while let Ok(u) = w.rx.try_recv() {
        if let Up::Info(i) = u {
            assert_eq!(i.conn, Conn::Off, "deferred: {i:?}");
        }
    }
    assert!(
        f.lock().unwrap().log.is_empty(),
        "no session while deferred"
    );
    tap.lock().unwrap().defer = false;
    conn(&w, Conn::On);
    connected_with_clock(&w, &f);
    drop(w);
    let g = card(&NAMES);
    let tap = Taps::default();
    tap.lock().unwrap().defer = true;
    let w = deferring(&g, tap.clone());
    w.tx.send(Cmd::Plug(Plug::App)).unwrap();
    w.tx.send(Cmd::Plug(Plug::Disk)).unwrap();
    wait(&w, 5.0, |u| match u {
        Up::Info(i) if i.plug == Some(Plug::Disk) => Some(()),
        _ => None,
    });
    tap.lock().unwrap().defer = false;
    thread::sleep(Duration::from_millis(700));
    assert!(
        g.lock().unwrap().log.is_empty(),
        "not plugged in for the app any more"
    );
}

/// A connect refused because another process holds the camera says so in `Info::held` (not retried, unlike a busy
/// camera); the next connect clears it.
#[test]
fn held() {
    let n = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let n2 = n.clone();
    let connect: Connect = Box::new(move || {
        let e = match n2.fetch_add(1, Relaxed) {
            0 => std::io::Error::new(std::io::ErrorKind::ResourceBusy, "in use"),
            _ => std::io::Error::other("something else"),
        };
        Err(Error::Io(e)).into()
    });
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let auto = Arc::new(AtomicBool::new(true));
    let w = Worker::spawn(
        connect,
        q,
        Cache::at(None),
        auto,
        false,
        Taps::default(),
        || {},
    );
    w.tx.send(Cmd::Plug(Plug::App)).unwrap();
    let i = wait(&w, 5.0, |u| match u {
        Up::Info(i) if i.tries == 1 => Some(i),
        _ => None,
    });
    assert!(i.held && i.conn == Conn::Off, "{i:?}");
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        n.load(Relaxed),
        1,
        "a claim another process holds is not retried"
    );
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    let i = wait(&w, 5.0, |u| match u {
        Up::Info(i) if i.tries == 2 => Some(i),
        _ => None,
    });
    assert!(!i.held, "{i:?}");
}

/// A worker whose connects are refused as another process's claim at first (`refused` of them), then go to fake card
/// `f`'s simulated camera; how many connects were tried.
fn claimed(
    f: &Fake,
    refused: u32,
    auto: bool,
    tap: Taps,
) -> (Worker, Arc<std::sync::atomic::AtomicU32>) {
    let (n, f2) = (Arc::new(std::sync::atomic::AtomicU32::new(0)), f.clone());
    let n3 = n.clone();
    let connect: Connect = Box::new(move || {
        if n3.fetch_add(1, Relaxed) < refused {
            let e = std::io::Error::new(std::io::ErrorKind::ResourceBusy, "in use");
            return Err(Error::Io(e)).into();
        }
        let ff = f2.clone();
        let files = move |u: &str| ff.lock().unwrap().data.get(u).cloned();
        Camera::sim(handler(f2.clone()), files, 50_000_000)
            .map(|(c, ev, _)| (c, ev))
            .into()
    });
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let w = Worker::spawn(
        connect,
        q,
        Cache::at(None),
        Arc::new(AtomicBool::new(auto)),
        false,
        tap,
        || {},
    );
    (w, n)
}

/// x5desk's window's look at the claim (`Cmd::Claim`): refused as another process's, it says nothing but the outcome
/// (no Connecting, no note: `Info::held`, one try more); one that goes through connects as a connect with the clock.
#[test]
fn claim_quiet() {
    let f = card(&NAMES[..2]);
    let (w, n) = claimed(&f, 1, false, Taps::default());
    w.tx.send(Cmd::Claim).unwrap();
    let mut seen = vec![];
    let i = wait(&w, 5.0, |u| match u {
        Up::Info(i) if i.tries == 1 => Some(i),
        u => {
            seen.push(u);
            None
        }
    });
    assert!(i.held && i.conn == Conn::Off, "{i:?}");
    thread::sleep(Duration::from_millis(500));
    seen.extend(w.rx.try_iter());
    for u in &seen {
        match u {
            Up::Note(s, _) => panic!("a note: {s}"),
            Up::Info(i) => assert_ne!(i.conn, Conn::Connecting, "{i:?}"),
            _ => {}
        }
    }
    assert_eq!(n.load(Relaxed), 1);
    w.tx.send(Cmd::Claim).unwrap();
    conn(&w, Conn::On);
    connected_with_clock(&w, &f);
}

/// A camera plugged in for the app again while deferred and a connect of the window's opens (a replug, the bus's scan):
/// that connect stands for the plug's, as without the deferral, where the plug's would not start beside it: once it
/// ended and the deferral is let go of, no second connect.
#[test]
fn deferred_opening() {
    let tap = Taps::default();
    tap.lock().unwrap().defer = true;
    let n = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let n2 = n.clone();
    // a camera that never answers: its connect opens until it is cancelled
    let connect: Connect = Box::new(move || {
        n2.fetch_add(1, Relaxed);
        Camera::mute()
    });
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let auto = Arc::new(AtomicBool::new(true));
    let w = Worker::spawn(connect, q, Cache::at(None), auto, false, tap.clone(), || {});
    w.tx.send(Cmd::Claim).unwrap();
    w.tx.send(Cmd::Plug(Plug::App)).unwrap();
    wait(&w, 5.0, |u| match u {
        Up::Info(i) if i.plug == Some(Plug::App) => Some(()),
        _ => None,
    });
    w.tx.send(Cmd::Disconnect).unwrap();
    wait(&w, 5.0, |u| match u {
        Up::Note(s, _) if s == "connection canceled" => Some(()),
        _ => None,
    });
    tap.lock().unwrap().defer = false;
    thread::sleep(Duration::from_millis(700));
    assert_eq!(n.load(Relaxed), 1, "one connect");
}

/// A camera plugged in for the app while deferred, then the window's own connect refused as another process's claim:
/// once the deferral is let go of, the worker does not try the claim again (that connect stood for the plug's).
#[test]
fn deferred_connect() {
    let f = card(&NAMES[..2]);
    let tap = Taps::default();
    tap.lock().unwrap().defer = true;
    let (w, n) = claimed(&f, 9, true, tap.clone());
    w.tx.send(Cmd::Plug(Plug::App)).unwrap();
    wait(&w, 5.0, |u| match u {
        Up::Info(i) if i.plug == Some(Plug::App) => Some(()),
        _ => None,
    });
    w.tx.send(Cmd::Connect { clock: true }).unwrap();
    let i = wait(&w, 5.0, |u| match u {
        Up::Info(i) if i.tries == 1 => Some(i),
        _ => None,
    });
    assert!(i.held, "{i:?}");
    tap.lock().unwrap().defer = false;
    thread::sleep(Duration::from_millis(700));
    assert_eq!(n.load(Relaxed), 1, "one claim, not tried again");
}

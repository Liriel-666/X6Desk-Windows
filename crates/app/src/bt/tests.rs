//! The Wireless pane's worker against ble's simulated adapter: the real session code under the flows, every message
//! the camera gets checked. Nothing reaches the radio (the wake-up's own advertisement would: its steps are checked
//! as the worker reports them).

use super::*;
use std::sync::{Arc, Mutex};

type Log = Arc<Mutex<Vec<(u16, Vec<u8>)>>>;

/// This computer's Wi-Fi stood in for: what it was asked, a join taking `.1` and ending as `.2`, the system's question
/// before it answered after `.3` with `.4`.
#[derive(Clone)]
struct Air(
    Arc<Mutex<Vec<String>>>,
    Duration,
    wlan::Result<()>,
    Duration,
    wlan::Result<()>,
);

impl Default for Air {
    fn default() -> Air {
        Air(
            Default::default(),
            Duration::from_millis(100),
            Ok(()),
            Duration::ZERO,
            Ok(()),
        )
    }
}

impl Air {
    fn log(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

impl Wlan for Air {
    fn allowed(&mut self, _: Duration) -> wlan::Result<()> {
        thread::sleep(self.3);
        self.4.clone()
    }

    fn join(&mut self, ssid: &str, password: &str, _: Duration) -> wlan::Result<()> {
        self.0
            .lock()
            .unwrap()
            .push(format!("join {ssid} {password}"));
        thread::sleep(self.1);
        self.2.clone()
    }

    fn leave(&mut self) -> wlan::Result<()> {
        self.0.lock().unwrap().push("leave".into());
        Ok(())
    }
}

/// A worker with `advs` around, each the simulated X5 in Wi-Fi mode `mode`, that logs what the camera gets; the
/// simulation's control.
fn spawn_on(
    log: &Log,
    mode: i32,
    advs: Vec<ble::Adv>,
    air: &Air,
) -> (Bt, Arc<Mutex<Option<ble::Sim>>>) {
    let (l, sim) = (log.clone(), Arc::new(Mutex::new(None)));
    let s2 = sim.clone();
    let open: Open = Box::new(move || {
        let (l, mut m) = (l.clone(), mode);
        let (b, ev, s) = Ble::sim(advs.clone(), move |c, q, s| {
            l.lock().unwrap().push((c, q.to_vec()));
            answer(c, q, s, &mut m)
        })?;
        *s2.lock().unwrap() = Some(s);
        Ok((b, ev))
    });
    let ctx = egui::Context::default();
    let air = Box::new(air.clone());
    (Bt::new(&ctx, open, "client-id".into(), air, vec![]), sim)
}

fn spawn(log: &Log) -> (Bt, Arc<Mutex<Option<ble::Sim>>>) {
    spawn_on(log, msg::AP, vec![adv()], &Air::default())
}

fn until(b: &mut Bt, secs: f64, f: impl Fn(&St) -> bool) {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    loop {
        b.tick();
        if f(&b.st) {
            return;
        }
        assert!(Instant::now() < end, "stuck at {:#?}", b.st);
        thread::sleep(Duration::from_millis(5));
    }
}

fn codes(l: &Log) -> Vec<u16> {
    l.lock().unwrap().iter().map(|x| x.0).collect()
}

/// Scan, connect, pair (the camera's user allows it), the access point, disconnect; commands sent
/// while a flow runs wait for it.
#[test]
fn flows() {
    let log = Log::default();
    let (mut b, _) = spawn(&log);
    b.tx.send(Cmd::Scan(true)).unwrap();
    until(&mut b, 3.0, |s| !s.seen.is_empty());
    let x = b.st.seen[0].clone();
    assert_eq!(
        (&*x.token, x.rssi, x.ap.map(|p| p.wifi)),
        ("SIM001", Some(-58), Some(120))
    );
    b.tx.send(Cmd::Scan(false)).unwrap();
    b.tx.send(Cmd::Connect(x.dev.clone())).unwrap();
    // queued behind the connect
    b.tx.send(Cmd::Pair).unwrap();
    until(&mut b, 3.0, |s| s.conn == Conn::On);
    assert!(b.st.link.as_ref().unwrap().first.is_some());
    until(&mut b, 3.0, |s| {
        s.busy.is_some_and(|b| b.starts_with("Pairing"))
    });
    let t = Instant::now();
    until(&mut b, 5.0, |s| s.paired && s.busy.is_none());
    println!(
        "paired after {:.2} s (the simulated user allows after 1 s)",
        t.elapsed().as_secs_f64()
    );
    let (c, q) = log.lock().unwrap().last().cloned().unwrap();
    let a = pb::Authorize::decode(&q[..]).unwrap();
    assert_eq!(
        (c, &*a.client, a.initiator),
        (code::AUTHORIZE, "client-id", 2)
    );
    b.tx.send(Cmd::Ap).unwrap();
    until(&mut b, 3.0, |s| s.ap.is_some());
    assert_eq!(b.st.ap, Some(("X5 SIM001.OSC".into(), "88888888".into())));
    let (c, q) = log.lock().unwrap().last().cloned().unwrap();
    assert_eq!(c, code::READ_SETTINGS);
    assert_eq!(pb::ReadSettings::decode(&q[..]).unwrap().keys, [36, 37, 43]);
    b.tx.send(Cmd::Close).unwrap();
    until(&mut b, 3.0, |s| {
        s.conn == Conn::Off && !s.paired && s.ap.is_none()
    });
    assert!(b.idle());
    println!("camera got: {:?}", codes(&log));
}

/// Read access point on a camera left in station mode: its own network comes back first.
#[test]
fn own_network() {
    let log = Log::default();
    let (mut b, _) = spawn_on(&log, msg::STA, vec![adv()], &Air::default());
    b.tx.send(Cmd::Connect(adv().dev)).unwrap();
    until(&mut b, 3.0, |s| s.conn == Conn::On);
    let n = log.lock().unwrap().len();
    b.tx.send(Cmd::Ap).unwrap();
    until(&mut b, 5.0, |s| s.ap.is_some());
    let l = log.lock().unwrap()[n..].to_vec();
    assert_eq!(
        l.iter().map(|x| x.0).collect::<Vec<_>>(),
        [
            code::READ_WIFI_MODE,
            code::WRITE_WIFI_MODE,
            code::READ_SETTINGS
        ]
    );
    let m = msg::WriteWifiMode::decode(&l[1].1[..]).unwrap();
    assert_eq!(m.mode, msg::AP);
}

/// One click from nothing: the camera found, connected, paired and its access point read, this computer on its
/// network, once; the scan it began is over. Then back.
#[test]
fn one_click() {
    let (log, air) = (Log::default(), Air::default());
    let (mut b, _) = spawn_on(&log, msg::AP, vec![adv()], &air);
    b.send(Cmd::Go);
    until(&mut b, 3.0, |s| s.going && s.busy.is_some());
    until(&mut b, 15.0, |s| !s.going);
    assert_eq!(b.st.note, Some(("on the camera's Wi-Fi".into(), false)));
    let l = codes(&log);
    let want = [code::AUTHORIZE, code::READ_WIFI_MODE, code::READ_SETTINGS];
    assert_eq!(l, want);
    assert_eq!(air.log(), ["join X5 SIM001.OSC 88888888"]);
    assert!(!b.st.scan && b.idle());
    assert!(b.entered(), "the camera worker connects");
    assert!(!b.entered(), "once");
    b.send(Cmd::Leave);
    b.send(Cmd::Leave);
    until(&mut b, 3.0, |s| !s.joined);
    drop(b);
    assert_eq!(air.log().len(), 2, "left once: {:?}", air.log());
}

/// A camera connected and paired already is the one used, in station mode too: nothing asked twice.
#[test]
fn one_click_connected() {
    let (log, air) = (Log::default(), Air::default());
    let (mut b, _) = spawn_on(&log, msg::STA, vec![adv()], &air);
    b.send(Cmd::Connect(adv().dev));
    b.send(Cmd::Pair);
    until(&mut b, 5.0, |s| s.paired && s.busy.is_none());
    let n = codes(&log).len();
    b.send(Cmd::Go);
    until(&mut b, 10.0, |s| s.joined);
    assert_eq!(
        codes(&log)[n..],
        [
            code::READ_WIFI_MODE,
            code::WRITE_WIFI_MODE,
            code::READ_SETTINGS
        ]
    );
    // the window closes: back to the network before
    drop(b);
    assert_eq!(air.log(), ["join X5 SIM001.OSC 88888888", "leave"]);
}

/// What stops it says why and leaves nothing running: no camera around, two of them, a network that can't be joined.
#[test]
fn one_click_fails() {
    let mut two = adv();
    two.dev = Dev("sim/X5 SIM002".into());
    two.name = Some("X5 SIM002".into());
    let bad = Air {
        2: Err(wlan::Error::NotFound),
        ..Default::default()
    };
    for (advs, air, why) in [
        (vec![], Air::default(), "no X5 found nearby"),
        (vec![adv(), two], Air::default(), "2 cameras nearby"),
        (vec![adv()], bad, "the camera's network isn't in range"),
    ] {
        let joins = air.2.is_err() as usize;
        let (mut b, _) = spawn_on(&Log::default(), msg::AP, advs, &air);
        b.send(Cmd::Go);
        until(&mut b, 3.0, |s| s.going);
        until(&mut b, 15.0, |s| !s.going);
        let (n, e) = b.st.note.clone().unwrap();
        assert!(e && n.contains(why), "{n}");
        assert!(!b.st.scan && !b.st.joined && b.idle() && !b.entered());
        assert_eq!(air.log().len(), joins, "{:?}", air.log());
    }
}

/// The system's question before the join (macOS's about the location): the face says while it is open that it waits for
/// the user, and the search's time starts after it. Refused, the camera is asked nothing, this computer joins nothing
/// and the words name the setting.
#[test]
fn one_click_asks() {
    let (log, wait) = (Log::default(), Duration::from_millis(1200));
    let air = Air {
        3: wait,
        ..Default::default()
    };
    let (mut b, _) = spawn_on(&log, msg::AP, vec![adv()], &air);
    b.send(Cmd::Go);
    until(&mut b, 1.1, |s| s.busy == Some(QUESTION));
    assert!(codes(&log).is_empty() && air.log().is_empty());
    until(&mut b, 15.0, |s| !s.going);
    assert!(b.st.joined, "{:?}", b.st.note);
    drop(b);

    let (mut b, _) = spawn_on(&log, msg::AP, vec![], &air);
    let t = Instant::now();
    b.send(Cmd::Go);
    until(&mut b, 3.0, |s| s.going);
    until(&mut b, 15.0, |s| !s.going);
    assert!(t.elapsed() >= wait + FIND, "{:?}", t.elapsed());

    let (log, air) = (
        Log::default(),
        Air {
            4: Err(wlan::Error::Location),
            ..Default::default()
        },
    );
    let (mut b, _) = spawn_on(&log, msg::AP, vec![adv()], &air);
    b.send(Cmd::Go);
    until(&mut b, 3.0, |s| !s.going && s.note.is_some());
    let (n, e) = b.st.note.clone().unwrap();
    assert!(
        e && n.contains("System Settings > Privacy & Security > Location Services"),
        "{n}"
    );
    assert!(codes(&log).is_empty() && air.log().is_empty());
    assert!(!b.st.scan && b.idle() && !b.entered());
}

/// Canceled while this computer joins: it goes back once it is there, and the camera worker hears nothing. Canceled
/// while it looks: nothing was joined.
#[test]
fn one_click_canceled() {
    let air = Air {
        1: Duration::from_millis(600),
        ..Default::default()
    };
    let (mut b, _) = spawn_on(&Log::default(), msg::AP, vec![adv()], &air);
    b.send(Cmd::Go);
    until(&mut b, 3.0, |s| s.going);
    b.send(Cmd::Cancel);
    until(&mut b, 3.0, |s| !s.going);
    assert!(!b.st.scan && b.idle() && air.log().is_empty());
    b.send(Cmd::Go);
    until(&mut b, 15.0, |s| {
        s.busy.is_some_and(|x| x.starts_with("Joining"))
    });
    b.send(Cmd::Cancel);
    until(&mut b, 3.0, |s| !s.going);
    thread::sleep(Duration::from_secs(1));
    b.tick();
    assert_eq!(air.log(), ["join X5 SIM001.OSC 88888888", "leave"]);
    assert!(!b.st.joined && !b.entered());
}

/// Pairing cancelled on this side withdraws the camera's prompt; a lost link resets the state; commands that need a
/// camera say so.
#[test]
fn cancel_and_loss() {
    let log = Log::default();
    let (mut b, sim) = spawn(&log);
    b.tx.send(Cmd::Ap).unwrap();
    until(&mut b, 3.0, |s| s.note.as_ref().is_some_and(|n| n.1));
    assert_eq!(b.st.note.as_ref().unwrap().0, "connect to a camera first");
    b.tx.send(Cmd::Connect(adv().dev)).unwrap();
    until(&mut b, 3.0, |s| s.conn == Conn::On);
    b.tx.send(Cmd::Pair).unwrap();
    until(&mut b, 3.0, |s| s.busy.is_some());
    b.tx.send(Cmd::Cancel).unwrap();
    until(&mut b, 3.0, |s| s.busy.is_none());
    assert_eq!(b.st.note, Some(("pairing canceled".into(), false)));
    until(&mut b, 3.0, |_| codes(&log).contains(&code::DEAUTHORIZE));
    assert!(!b.st.paired);
    sim.lock().unwrap().as_ref().unwrap().lose();
    until(&mut b, 3.0, |s| s.conn == Conn::Off);
    assert_eq!(
        b.st.note,
        Some(("Bluetooth link lost: link closed".into(), true))
    );
}

/// Bluetooth switched off while scanning and on again (macOS's `Event::Adapter`, sent here beside the simulation's
/// events): the scan row says so instead of looking on, the scan stays asked for, and the row clears once it is back.
/// An app that may not use Bluetooth, found when the adapter opens or later, is pointed at the setting.
#[test]
fn adapter_off() {
    let (tx, rx) = mpsc::channel();
    let put = tx.clone();
    let mut rx = Some(rx);
    let open: Open = Box::new(move || {
        let mut m = msg::AP;
        let (b, ev, _) = Ble::sim(vec![adv()], move |c, q, s| answer(c, q, s, &mut m))?;
        let tx = tx.clone();
        thread::spawn(move || {
            for e in ev {
                if tx.send(e).is_err() {
                    break;
                }
            }
        });
        Ok((b, rx.take().ok_or(Error::NoAdapter)?))
    });
    let mut b = Bt::new(
        &egui::Context::default(),
        open,
        "client-id".into(),
        wlan::none(),
        vec![],
    );
    b.tx.send(Cmd::Scan(true)).unwrap();
    until(&mut b, 3.0, |s| !s.seen.is_empty());
    put.send(Event::Adapter(Some(Error::Off))).unwrap();
    until(&mut b, 3.0, |s| s.err.is_some());
    assert_eq!(
        (b.st.err.as_deref(), b.st.scan),
        (Some("Bluetooth is off."), true)
    );
    put.send(Event::Adapter(None)).unwrap();
    until(&mut b, 3.0, |s| s.err.is_none() && s.scan);
    let setting = "System Settings > Privacy & Security > Bluetooth";
    put.send(Event::Adapter(Some(Error::Denied))).unwrap();
    until(&mut b, 3.0, |s| {
        s.err.as_ref().is_some_and(|e| e.contains(setting))
    });

    let mut b = Bt::new(
        &egui::Context::default(),
        Box::new(|| Err(Error::Denied)),
        "client-id".into(),
        wlan::none(),
        vec![Cmd::Scan(true)],
    );
    until(&mut b, 3.0, |s| s.err.is_some());
    assert!(b.st.err.as_ref().unwrap().contains(setting) && !b.st.scan);
    assert_eq!(down(&Error::NoAdapter), "Bluetooth: no Bluetooth adapter");
}

/// A test-hook run without `realcam` opens no adapter: a scan, a connect and a wake-up each find none, and the scan
/// row says why.
#[test]
fn no_real_adapter() {
    let why =
        "Bluetooth: X5DESK_TEST without realcam reaches no real camera (ble=sim simulates one)";
    for c in [
        Cmd::Scan(true),
        Cmd::Connect(Dev("sim/X5 SIM001".into())),
        Cmd::Wake("SIM001".into()),
    ] {
        let mut b = Bt::new(
            &egui::Context::default(),
            off(),
            "client-id".into(),
            wlan::none(),
            vec![c],
        );
        until(&mut b, 3.0, |s| s.err.is_some());
        let s = &b.st;
        assert_eq!(
            (s.err.as_deref(), s.scan, s.conn, s.busy),
            (Some(why), false, Conn::Off, None)
        );
    }
}

/// A camera attached by USB takes the connection and sends nothing: the pane says why.
#[test]
fn usb_attached() {
    let log = Log::default();
    let (mut b, sim) = spawn(&log);
    b.tx.send(Cmd::Scan(true)).unwrap();
    until(&mut b, 3.0, |s| !s.seen.is_empty());
    sim.lock().unwrap().as_ref().unwrap().mute(true);
    b.tx.send(Cmd::Connect(adv().dev)).unwrap();
    until(&mut b, 3.0, |s| s.conn == Conn::On);
    assert!(b.st.link.as_ref().unwrap().first.is_none());
    let n = b.st.note.clone().unwrap();
    assert!(
        n.1 && n
            .0
            .contains("ignores Bluetooth while it is connected by USB"),
        "{n:?}"
    );
}

/// The wake-up's steps as the flow reports them, in words.
#[test]
fn wake_steps() {
    let (mut b, _) = spawn(&Log::default());
    let mut a = adv();
    a.rssi = Some(-61);
    for s in [
        Step::Beacon(None),
        Step::Seen(a),
        Step::Retry(Error::Timeout),
        Step::Auth(7),
        Step::Auth(1),
        Step::Auth(0),
        Step::OpenWifi,
        Step::Ready,
    ] {
        b.tx.send(Cmd::Step(Box::new(s))).unwrap();
    }
    until(&mut b, 3.0, |s| s.steps.len() == 8);
    assert_eq!(
        b.st.steps,
        [
            "wake advertisement on",
            "camera seen at -61 dBm",
            "connect failed (timeout), trying again",
            "camera asleep, asking again",
            "allow this computer on the camera's screen",
            "authorized",
            "switching the camera's Wi-Fi on",
            "camera ready, its Wi-Fi is up",
        ]
    );
    assert_eq!(why(&Error::Refused(1)), "refused on the camera");
    assert_eq!(
        why(&Error::Unauthorized(4)),
        "another phone, watch or remote holds the camera's connection"
    );
}

//! The capture path without the camera: link's simulated camera (`replay`) streams the recorded preview (`X5_LIVE`)
//! at its timestamps through the camera worker, the capture worker, the decode thread and the stitch, with the v635
//! calibration (`X5_SAMPLES`) and the camera's `/CONF` (`X5_CONF`, optional); and the capture commands as they reach
//! the (simulated) camera. On the real X5 (`X5_CAMERA*`): the preview, and the state-changing commands the user
//! allowed, each restored.

use super::*;
use crate::{
    album::{Cache, Item},
    camera::{Cmd as Cc, Up, Worker},
    conf::{Slot, Write},
    dl,
    feed::mono,
    player::Look,
    replay::{self, Replay},
};
use link::{Camera, code};
use prost::Message;
use std::{
    collections::HashSet,
    path::Path,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    thread,
};

pub(crate) fn recording() -> Option<Arc<Replay>> {
    let (Some(l), Some(s)) = (std::env::var_os("X5_LIVE"), std::env::var_os("X5_SAMPLES")) else {
        eprintln!("X5_LIVE or X5_SAMPLES not set: skipping");
        return None;
    };
    let c = std::env::var_os("X5_CONF").map(PathBuf::from);
    let r = Replay::open(
        l.as_ref(),
        &PathBuf::from(s).join("v635.insv"),
        c.as_deref(),
    )
    .unwrap();
    Some(Arc::new(r))
}

/// A camera worker on the simulated camera and a Capture screen on its session, without a window.
pub(crate) fn rig(r: &Arc<Replay>, on: bool) -> (Arc<Gpu>, Worker, Capture) {
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let tap = Taps::default();
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let auto = Arc::new(AtomicBool::new(false));
    let w = Worker::spawn(
        replay::connect(r.clone()),
        q,
        Cache::at(None),
        auto,
        false,
        tap.clone(),
        || {},
    );
    w.tx.send(Cc::Connect { clock: true }).unwrap();
    let h = Hook {
        on,
        ..Default::default()
    };
    let c = Capture::new(&g, &cx, &egui::Context::default(), tap, Some(h));
    (g, w, c)
}

pub(crate) fn until(c: &mut Capture, secs: f64, f: impl Fn(&Capture) -> bool) {
    let t = Instant::now();
    while !f(c) {
        assert!(t.elapsed().as_secs_f64() < secs, "timed out");
        c.tick();
        thread::sleep(Duration::from_millis(5));
    }
}

/// 10 s of the replayed preview in a 1280 × 720 viewer polled at 60 Hz: every picture decoded, nearly every one
/// shown, the calibration from setting `calib_v3`, the clock synced, and a picture that is not black.
#[test]
fn replay_path() {
    let Some(r) = recording() else { return };
    let _e = crate::gpu::Engine::alone();
    let (g, _w, mut c) = rig(&r, true);
    let t = g.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 1280,
            height: 720,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::player::FMT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let v = t.create_view(&Default::default());
    let t0 = Instant::now();
    let mut first = None;
    while first.is_none_or(|f: Instant| f.elapsed() < Duration::from_secs(10)) {
        c.tick();
        if let Some(f) = &c.feed {
            let mut f = f.lock().unwrap();
            f.show(&v, [1280, 720], false);
            if f.stats.shown > 0 && first.is_none() {
                first = Some(Instant::now());
                println!(
                    "first picture {:.0} ms after the start",
                    t0.elapsed().as_secs_f64() * 1e3
                );
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(40), "no picture in 40 s");
        thread::sleep(Duration::from_millis(16));
    }
    let f = c.feed.as_ref().unwrap().lock().unwrap();
    let (k, s) = (f.counts(), &f.stats);
    let shown = s.shown;
    println!("replay: {}", f.report());
    assert!(f.err().is_none(), "{:?}", f.err());
    assert_eq!(f.from, "v3");
    assert_eq!(k.bad, 0);
    // real time on a shared host and GPU: the numbers above say how it went, these only that it flowed
    assert!(k.dec >= 270, "{} decoded in 10 s", k.dec);
    assert!(s.shown >= 225, "{} shown in 10 s", s.shown);
    assert!(s.g2g.n >= 200, "the camera clock: {:?}", c.st.off);
    assert!(s.stitch.n > 0, "no GPU timestamps");
    assert_eq!(
        c.st.params.as_ref().map(|p| (p.width, p.height)),
        Some((2656, 1328))
    );
    // the view, and the whole sphere at the same size; into `X5_FIXTURES` for a look if set
    let px = stitch::read_texture(&g.device, &g.queue, &t);
    drop(f);
    // the hook's `capture: preview` count (`main::preview_said`) is the preview's own
    assert_eq!(c.pictures(), Some(shown));
    {
        let mut f = c.feed.as_ref().unwrap().lock().unwrap();
        f.eye = Eye::of(Look::Equirect);
        f.view = f.eye.view();
        f.show(&v, [1280, 720], true);
    }
    let eq = stitch::read_texture(&g.device, &g.queue, &t);
    for (k, px) in [("view", &px), ("360", &eq)] {
        let n = (px.len() / 4) as f64;
        let luma = |p: &[u8]| (p[0] as f64 + p[1] as f64 + p[2] as f64) / 3.0;
        let m = px.chunks(4).map(luma).sum::<f64>() / n;
        let sd = (px.chunks(4).map(|p| (luma(p) - m).powi(2)).sum::<f64>() / n).sqrt();
        println!("{k}: mean {m:.1}, sd {sd:.1}");
        assert!(m > 20.0 && m < 235.0 && sd > 5.0, "{k}: a flat picture");
        if let Some(d) = std::env::var_os("X5_FIXTURES").map(PathBuf::from) {
            crate::png::write(&d.join(format!("replay-{k}.png")), 1280, 720, px).unwrap();
        }
    }
    assert_eq!(c.st.mode.as_deref(), Some("VIDEO_NORMAL"));
    if r.conf.is_some() {
        assert!(c.st.conf.is_some());
    }
}

/// Ready for a screenshot (main.rs) once the worker reported the camera's state, also without `/CONF`: the replayed
/// camera has none here (a `replay=` run without `conf=`; a camera whose `/CONF` read fails), the preview is off.
#[test]
fn idle_without_conf() {
    let Some(r) = recording() else { return };
    let mut x = Arc::into_inner(r).unwrap();
    x.conf = None;
    let (_g, _w, mut c) = rig(&Arc::new(x), false);
    until(&mut c, 20.0, |c| c.st.on);
    assert_eq!(c.st.mode.as_deref(), Some("VIDEO_NORMAL"));
    assert!(
        c.st.conf.is_none() && c.idle(false),
        "waits for a /CONF that is not there"
    );
}

/// Ready for a screenshot, its statistics printed, once the Webcam Mode failed (a capture file that is not there): no
/// picture comes after an error.
#[test]
fn idle_webcam_error() {
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let h = Hook {
        on: true,
        webcam: Some(webcam::Input::File("/nonexistent/x5.mjpg".into())),
        stats: Some(1.0),
        ..Default::default()
    };
    let mut c = Capture::new(&g, &cx, &egui::Context::default(), Taps::default(), Some(h));
    until(&mut c, 10.0, |c| c.idle(false));
    assert!(c.done && c.web.as_ref().unwrap().lock().unwrap().err().is_some());
}

/// `capture` with no camera: the live preview asked for waits while a camera may come, and is ready once the Camera
/// place has none to come (it used to wait for the 120 s late path).
#[test]
fn idle_no_camera() {
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let h = Hook {
        on: true,
        ..Default::default()
    };
    let mut c = Capture::new(&g, &cx, &egui::Context::default(), Taps::default(), Some(h));
    c.tick();
    assert!(c.feed.is_none() && !c.idle(false) && c.idle(true));
}

/// The live preview's pictures shown, as the test hook says them (`capture: preview`, `main::preview_said`): its
/// feed's own count while the screen shows the preview; none without a feed, nor on Webcam Mode (the webcam's pictures
/// are not the preview's).
#[test]
fn preview_pictures() {
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let h = Hook {
        on: true,
        ..Default::default()
    };
    let mut c = Capture::new(&g, &cx, &egui::Context::default(), Taps::default(), Some(h));
    assert_eq!((c.src, c.pictures()), (Src::Preview, None), "no feed");
    let (tx, rx) = std::sync::mpsc::channel();
    let f = Arc::new(Mutex::new(Feed::new(
        &g,
        &cx,
        rx,
        Arc::default(),
        "test",
        || {},
    )));
    f.lock().unwrap().stats.shown = 7;
    c.feed = Some(f.clone());
    assert_eq!(c.pictures(), Some(7));
    f.lock().unwrap().stats.shown = 150;
    assert_eq!(c.pictures(), Some(150));
    c.src = Src::Webcam;
    assert_eq!(c.pictures(), None, "Webcam Mode");
    c.src = Src::Preview;
    c.feed = None;
    drop((tx, f));
    assert_eq!(c.pictures(), None);
}

/// Webcam Mode's UVC capture where it doesn't run (V4L2: 64-bit Linux) is neither started nor waited for; on Linux it
/// starts (and fails: a hook run without `realcam` opens no device). A capture replayed runs anywhere.
#[test]
fn webcam_here() {
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let h = Hook {
        on: true,
        webcam: Some(webcam::Input::Uvc(2880, 1440)),
        ..Default::default()
    };
    let mut c = Capture::new(&g, &cx, &egui::Context::default(), Taps::default(), Some(h));
    c.real = false;
    c.tick();
    assert_eq!((c.web_ok(), c.web.is_some()), (webcam::UVC, webcam::UVC));
    until(&mut c, 10.0, |c| c.idle(false));
    c.web_in = webcam::Input::File("/nonexistent/x5.mjpg".into());
    assert!(c.web_ok());
}

/// The replayed preview (sent in pairs, as the X5 does) as a live source: 10 s of a 30 fps output clock taking and
/// drawing it as the Live screen's thread does, a 60 Hz viewer beside it. The clock takes every picture in turn, none
/// dropped and none repeated but around a stall of this shared host; the viewer shows what the clock takes.
#[test]
fn replay_output() {
    let Some(r) = recording() else { return };
    let _e = crate::gpu::Engine::alone();
    let (g, _w, mut c) = rig(&r, true);
    let tex = |w, h| {
        g.device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::player::FMT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };
    let (out, view) = (tex(1280, 640), tex(640, 360));
    let t0 = Instant::now();
    loop {
        c.tick();
        if let Some(f) = &c.feed {
            let mut f = f.lock().unwrap();
            f.show(&view, [640, 360], false);
            if f.ready() && f.counts().dec > 30 {
                break;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(40), "no picture in 40 s");
        thread::sleep(Duration::from_millis(16));
    }
    let f = c.feed.clone().unwrap();
    let (k0, s0) = {
        let f = f.lock().unwrap();
        (f.counts(), f.stats.shown)
    };
    let (per, mut next, mut ui) = (1_000_000_000 / 30, mono(), Instant::now());
    let (mut late, end) = (0u64, mono() + 10_000_000_000);
    while next < end {
        c.tick();
        let now = mono();
        if now >= next {
            late = late.max(now - next);
            let mut f = f.lock().unwrap();
            crate::live::Source::tick(&mut *f, next);
            if crate::live::Source::ready(&*f) {
                crate::live::Source::draw(&mut *f, &out, [1280, 640], true);
            }
            next += per;
        }
        if ui.elapsed() >= Duration::from_micros(16_667) {
            ui = Instant::now();
            f.lock().unwrap().show(&view, [640, 360], false);
        }
        thread::sleep(Duration::from_millis(1));
    }
    let f = f.lock().unwrap();
    let k = f.counts();
    let (ticks, rep, skip) = (k.ticks - k0.ticks, k.rep - k0.rep, k.skip - k0.skip);
    let stalls = k.late - k0.late;
    println!(
        "output clock: {ticks} ticks (latest {:.1} ms late), {rep} repeated, {skip} dropped, {stalls} pictures \
         stalled, {} decoded, {} lost on the link; viewer drew {}; {}",
        late as f64 * 1e-6,
        k.dec - k0.dec,
        f.lost.load(Relaxed),
        f.stats.shown - s0,
        f.report()
    );
    assert!(f.err().is_none(), "{:?}", f.err());
    // real time on a shared host and GPU: a picture stalled past its due costs a repeat and a drop or two
    // (feed::tests::pacing); none at all but the start without
    let ok = 1 + 2 * stalls;
    assert!(ticks >= 295, "{ticks} ticks");
    assert!(
        rep <= ok && skip <= ok,
        "{rep} repeated, {skip} dropped, {stalls} stalled"
    );
    assert!(
        f.stats.shown - s0 >= ticks - rep - 3,
        "the viewer lost pictures"
    );
}

/// The commands the screen sends, as the camera gets them: settings (EV and ISO, each to the first value the camera's
/// `/CONF` allows besides the current one, as the screen offers them; at least one of them allows one; a value its
/// list lacks sends nothing), a mode switch, the shutter's start in the video mode, a highlight mark.
#[test]
fn commands() {
    let Some(r) = recording() else { return };
    if r.conf.is_none() {
        eprintln!("X5_CONF not set: skipping");
        return;
    }
    let (_g, _w, mut c) = rig(&r, false);
    until(&mut c, 10.0, |c| c.st.conf.is_some() && c.st.mode.is_some());
    let n0 = r.log.lock().unwrap().len();
    let po = c.st.po;
    let sets: Vec<(&str, Slot, String)> = {
        let s = &c.st;
        let md = (s.conf.as_ref().and_then(|x| x.block(s.both)))
            .and_then(|b| b.mode(s.mode.as_deref()?))
            .expect("the camera's mode in its /CONF");
        let pick = |k| {
            let now = s.cur(md, k);
            let v = s.allowed(k).into_iter().find(|v| now.as_ref() != Some(v))?;
            Some((k, conf::slot(k)?, v))
        };
        ["exposure_bias", "exposure_iso"]
            .into_iter()
            .filter_map(pick)
            .collect()
    };
    println!("allowed now, set: {sets:?}");
    assert!(!sets.is_empty(), "/CONF allows no other EV or ISO");
    // not in the list: refused, nothing sent
    c.w.tx
        .send(Cmd::Set("exposure_bias".into(), "9.9".into()))
        .unwrap();
    until(&mut c, 10.0, |c| {
        (c.st.note.as_ref()).is_some_and(|n| n.1 && n.0.contains("not allowed"))
    });
    let set = sets
        .iter()
        .map(|(k, _, v)| Cmd::Set(k.to_string(), v.clone()));
    let rest = [Cmd::Mode("VIDEO_PURE".into()), Cmd::Start, Cmd::Mark];
    for x in set.chain(rest) {
        c.w.tx.send(x).unwrap();
    }
    let want = |k: u16| {
        move |r: &Replay| {
            r.log.lock().unwrap()[n0..]
                .iter()
                .filter(|l| l.0 == k)
                .count()
        }
    };
    let t = Instant::now();
    while want(code::MARK)(&r) == 0 {
        assert!(t.elapsed() < Duration::from_secs(10), "commands not sent");
        c.tick();
        thread::sleep(Duration::from_millis(5));
    }
    let log = r.log.lock().unwrap()[n0..].to_vec();
    let sent: Vec<u16> = log
        .iter()
        .map(|l| l.0)
        .filter(|&k| matches!(k, 4 | 7 | 9 | 60))
        .collect();
    println!("sent {sent:?}");
    assert_eq!(sent, [&vec![9; sets.len()][..], &[7, 4, 60]].concat());
    let body = |k: u16, i: usize| log.iter().filter(|l| l.0 == k).nth(i).unwrap().1.clone();
    let fm = pb::Profile::VideoNormal;
    let e = |s, v| match conf::write(s, v, &po, fm, false).unwrap() {
        Write::Photo(m) => m.encode_to_vec(),
        Write::Opts(m) => m.encode_to_vec(),
    };
    for (i, (k, s, v)) in sets.iter().enumerate() {
        assert_eq!(body(9, i), e(*s, v), "{k} {v}");
        if *s == Slot::Iso {
            // the camera's program (the replay's FULL_AUTO) and shutter go along with the ISO
            let q = pb::WriteParams::decode(&body(9, i)[..]).unwrap();
            let x = q.params.unwrap().video_exposure.unwrap();
            assert_eq!((x.program, x.iso), (5, conf::val(*s, v).unwrap() as u32));
        }
    }
    // WRITE_SETTINGS {video_mode: VIDEO_PURE (11)}
    assert_eq!(body(7, 0), [0x08, 0x29, 0x12, 0x03, 0xc8, 0x02, 0x0b]);
    // START_RECORDING {RECORD_MODE_PURE (11)}: the simulated camera took the switch to VIDEO_PURE
    assert_eq!(body(4, 0), [0x08, 0x0b]);
    let k = pb::Mark::decode(&body(60, 0)[..]).unwrap();
    assert_eq!(k.tag, "com.insta360.keyTime.highlight");
}

/// The real X5 over USB (`X5_CAMERA` set; read-only apart from the preview's start and stop): 30 s of its live
/// preview through the camera worker, the capture worker and the decode thread into a 1600 × 800 viewer at 60 Hz;
/// the calibration it reports against the v635 file's v3 calibration (`X5_SAMPLES`; same camera: the string the stitch
/// crate's live test checked the seam with); its `/CONF` and mode; the notifications; a clean stop and close. The
/// equirect and a view across the seam (not levelled) go to `X5_FIXTURES` if set.
#[test]
fn real_camera() {
    if std::env::var_os("X5_CAMERA").is_none() {
        eprintln!("X5_CAMERA not set: skipping");
        return;
    }
    let secs: f64 = std::env::var("X5_CAMERA_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(30.0);
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let tap = Taps::default();
    let q = Arc::new(Mutex::new(dl::Queue::load(None)));
    let auto = Arc::new(AtomicBool::new(false));
    let w = Worker::spawn(
        Box::new(Camera::usb),
        q,
        Cache::at(None),
        auto,
        false,
        tap.clone(),
        || {},
    );
    let t0 = Instant::now();
    w.tx.send(Cc::Connect { clock: true }).unwrap();
    let h = Hook {
        on: true,
        ..Default::default()
    };
    let mut c = Capture::new(&g, &cx, &egui::Context::default(), tap, Some(h));
    let (tw, th) = (1600u32, 800u32);
    let t = g.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: tw,
            height: th,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::player::FMT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let v = t.create_view(&Default::default());
    let mut first = None;
    while first.is_none_or(|f: Instant| f.elapsed().as_secs_f64() < secs) {
        c.tick();
        if let Some(f) = &c.feed {
            let mut f = f.lock().unwrap();
            f.show(&v, [tw, th], false);
            if f.stats.shown > 0 && first.is_none() {
                first = Some(Instant::now());
                println!(
                    "first picture {:.0} ms after Connect",
                    t0.elapsed().as_secs_f64() * 1e3
                );
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "no picture in 60 s");
        thread::sleep(Duration::from_millis(16));
    }
    let s = c.st.clone();
    {
        let f = c.feed.as_ref().unwrap().lock().unwrap();
        println!("real camera: {}", f.report());
        assert!(f.err().is_none(), "{:?}", f.err());
        assert!(f.counts().imu > 0, "no IMU in the stream");
        assert!(
            f.stats.shown as f64 >= 25.0 * secs,
            "{} shown",
            f.stats.shown
        );
    }
    let (cal, from) = s.cal.clone().expect("calibration");
    println!(
        "calibration: {from} from the camera, {} bytes, parses: {}",
        cal.len(),
        stitch::Calib::parse(&cal).is_ok()
    );
    if let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) {
        let t = media::insv::Trailer::open(d.join("v635.insv")).unwrap();
        let mut b = vec![];
        t.get(media::insv::METADATA, &mut b).unwrap();
        let v3 = pb::Metadata::decode(&b[..]).unwrap().calib_v3;
        println!(
            "the camera's {from} calibration is the v635 file's: {}",
            v3 == cal
        );
    }
    let p = s.params.expect("8234");
    let wc = p.crop.unwrap_or_default();
    println!(
        "stream {} × {} at {} fps, window {}² of {}² offset ({}, {}); camera clock round trip {:?} ms",
        p.width,
        p.height,
        p.fps,
        wc.dst_w,
        wc.src_w,
        wc.x,
        wc.y,
        s.off.map(|o| o.1)
    );
    let cf = s.conf.clone().expect("/CONF");
    println!(
        "/CONF version {}, mode {:?} ({}), {} settings in it; battery {:?}, storage {:?}, temperature {:?} / {} °C; \
         {} notifications, last {}",
        cf.version,
        s.mode,
        if s.both { "360" } else { "single lens" },
        s.mode
            .as_deref()
            .and_then(|m| cf.block(s.both)?.mode(m))
            .map_or(0, |m| m.keys.len()),
        s.o.battery.as_ref().map(camera::battery),
        s.o.storage.as_ref().map(|x| (x.free, x.total)),
        s.temp,
        s.o.temp,
        s.notes,
        s.last
    );
    if let Some(d) = std::env::var_os("X5_FIXTURES").map(PathBuf::from) {
        for (k, look, yaw) in [
            ("360", Look::Equirect, 0.0),
            ("seam", Look::Perspective, 90.0),
        ] {
            {
                let mut f = c.feed.as_ref().unwrap().lock().unwrap();
                (f.eye, f.level) = (Eye::of(look), false);
                f.view = stitch::View { yaw, ..look.view() };
                f.show(&v, [tw, th], true);
            }
            let px = stitch::read_texture(&g.device, &g.queue, &t);
            crate::png::write(&d.join(format!("real-{k}.png")), tw, th, &px).unwrap();
        }
    }
    // stop: the preview goes, STOP_PREVIEW is answered
    let t1 = Instant::now();
    c.want = false;
    until(&mut c, 5.0, |c| c.feed.is_none() && !c.st.live);
    println!(
        "preview stopped in {:.0} ms",
        t1.elapsed().as_secs_f64() * 1e3
    );
    let t2 = Instant::now();
    drop(c);
    drop(w);
    println!(
        "session closed in {:.0} ms",
        t2.elapsed().as_secs_f64() * 1e3
    );
}

/// A new session takes no report of the one before: the old session's report still in the channel when the session
/// changes (here after a note on it) leaves the new one not ready (it used to be taken and mark it ready early). The
/// new session's camera never answers, so it reports nothing meanwhile.
#[test]
fn stale_report() {
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let tap = Taps::default();
    let mut c = Capture::new(&g, &cx, &egui::Context::default(), tap.clone(), None);
    let sim = |s: u16| Camera::sim(move |_, _| (s, vec![]), |_| None, 1).unwrap();
    let set = |c: &Camera, s: u32| {
        let mut t = tap.lock().unwrap();
        (t.cam, t.sid) = (Some(c.clone()), s);
    };
    let (a, _ea, _sa) = sim(200);
    set(&a, 1);
    until(&mut c, 10.0, |c| c.st.on);
    c.w.tx.send(Cmd::Note(Note::CardFull)).unwrap();
    thread::sleep(Duration::from_millis(300));
    let (b, _eb, _sb) = sim(0);
    set(&b, 2);
    c.tick();
    let (on, note, idle) = (c.st.on, c.st.note.clone(), c.idle(false));
    // the new session's requests end with its session, so the screen's worker can quit
    b.close().wait().unwrap();
    assert!(!on && note.is_none() && !idle, "{on} {note:?} {idle}");
}

/// What an agents' host takes from the screen: the worker's commands and a tee of its reports; an asked command's
/// outcome reaches the tee, and the screen's own channel too.
#[test]
fn host_seams() {
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let tap = Taps::default();
    let mut c = Capture::new(&g, &cx, &egui::Context::default(), tap.clone(), None);
    let (cam, _e, _s) = Camera::sim(|_, _| (200, vec![]), |_| None, 1).unwrap();
    {
        let mut t = tap.lock().unwrap();
        (t.cam, t.sid) = (Some(cam.clone()), 1);
    }
    until(&mut c, 10.0, |c| c.st.on);
    let rx = c.tee();
    let ask = Cmd::Ask {
        n: 5,
        c: Box::new(Cmd::Mark),
        seen: None,
    };
    c.cmds().send(ask).unwrap();
    let t = Instant::now();
    let (sid, out) = loop {
        let (sid, st) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if let Some(o) = st.out {
            break (sid, o);
        }
        assert!(t.elapsed() < Duration::from_secs(10));
    };
    assert_eq!((sid, out.0), (1, 5));
    until(&mut c, 10.0, |c| {
        c.st.out.as_ref().is_some_and(|o| o.0 == 5)
    });
    drop(c);
    cam.close().wait().unwrap();
}

/// A Capture screen and a camera worker on the real X5 (no window), what the worker reported, every notification
/// with when it came, and what to set back.
struct Real {
    // the screen goes first: its worker's requests end before the session closes
    c: Capture,
    w: Worker,
    cam: Camera,
    #[cfg_attr(not(unix), allow(dead_code))]
    notes: Arc<Mutex<Vec<(Instant, Note)>>>,
    album: Vec<Item>,
    albums: usize,
    said: Vec<(String, bool)>,
    /// the capture screen's last note, printed once
    cnote: Option<(String, bool)>,
    /// (mode, setting, value before the first change), in the order of the changes
    undo: Vec<(String, String, String)>,
    /// the captures the test made, as the camera reported them
    made: Vec<String>,
    _g: Arc<Gpu>,
}

impl Real {
    fn open(d: &Path) -> Real {
        let g = Arc::new(Gpu::new().unwrap());
        let cx = Ctx::new(&g.device, &g.queue);
        let tap = Taps::default();
        let q = Arc::new(Mutex::new(dl::Queue::load(None)));
        let w = Worker::spawn(
            Box::new(Camera::usb),
            q,
            Cache::at(Some(d.join("thumbs"))),
            Arc::new(AtomicBool::new(false)),
            false,
            tap.clone(),
            || {},
        );
        w.tx.send(Cc::Connect { clock: true }).unwrap();
        let mut c = Capture::new(&g, &cx, &egui::Context::default(), tap.clone(), None);
        let notes = Arc::new(Mutex::new(vec![]));
        let (t2, n2) = (c.w.tx.clone(), notes.clone());
        tap.lock().unwrap().notes = Some(Box::new(move |n: &Note| {
            n2.lock().unwrap().push((Instant::now(), n.clone()));
            drop(t2.send(Cmd::Note(n.clone())))
        }));
        let t = Instant::now();
        let cam = loop {
            c.tick();
            if let Some(x) = tap.lock().unwrap().cam.clone() {
                break x;
            }
            assert!(t.elapsed() < Duration::from_secs(40), "not connected");
            thread::sleep(Duration::from_millis(10));
        };
        Real {
            c,
            w,
            cam,
            notes,
            album: vec![],
            albums: 0,
            said: vec![],
            cnote: None,
            undo: vec![],
            made: vec![],
            _g: g,
        }
    }

    /// Runs the screen and takes the worker's reports until `f` holds; false after `secs`.
    fn pump(&mut self, secs: f64, f: impl Fn(&Real) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
        loop {
            self.c.tick();
            while let Ok(u) = self.w.rx.try_recv() {
                match u {
                    Up::Album(v, _) => (self.album, self.albums) = (v, self.albums + 1),
                    Up::Note(s, e) => {
                        println!("  camera screen: {s}{}", if e { " (error)" } else { "" });
                        self.said.push((s, e))
                    }
                    _ => {}
                }
            }
            if self.c.st.note.is_some() && self.c.st.note != self.cnote {
                self.cnote = self.c.st.note.clone();
                let (s, e) = self.cnote.as_ref().unwrap();
                println!("  capture screen: {s}{}", if *e { " (error)" } else { "" });
            }
            if f(self) {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn files(&self) -> Result<Vec<String>, String> {
        use pb::{Media as M, Volume::Camera as L};
        let mut v = (self.cam.files(M::VideoPhoto, L).wait()).map_err(|e| format!("files: {e}"))?;
        // the X5 lists a photo's DNG under both media types
        for u in (self.cam.files(M::Raw, L).wait()).map_err(|e| format!("files: {e}"))? {
            if !v.contains(&u) {
                v.push(u)
            }
        }
        Ok(v)
    }

    /// What the tests change and set back: the sub-modes, in-camera stitching, and the params of the
    /// photo and video modes they use (every type the shown settings read).
    fn snap(&self) -> String {
        use pb::Setting::*;
        let o = self.cam.settings(&[PhotoMode, VideoMode, Stitching, Lens]);
        let mut s = format!("{:?}\n", o.wait());
        let mut ts = vec![];
        for (_, sl, _) in conf::KEYS {
            for &t in conf::types(sl, true).iter().chain(conf::types(sl, false)) {
                if !ts.contains(&t) {
                    ts.push(t)
                }
            }
        }
        for fm in [pb::Profile::PhotoSingle, pb::Profile::VideoNormal] {
            let v = self.cam.params(&ts, fm).wait().map(|r| r.params);
            s += &format!("{fm:?}: {v:?}\n");
        }
        s
    }

    fn key(&self, k: &str) -> Option<conf::Key> {
        let s = &self.c.st;
        let m = s.conf.as_ref()?.block(s.both)?.mode(s.mode.as_ref()?)?;
        m.keys.iter().find(|x| x.name == k).cloned()
    }

    /// The value the screen shows for setting `k`.
    fn cur(&self, k: &str) -> Option<String> {
        let s = &self.c.st;
        self.c
            .st
            .cur(s.conf.as_ref()?.block(s.both)?.mode(s.mode.as_ref()?)?, k)
    }

    /// The setting control's change (offered values only), then the value the screen shows and a read of its own.
    fn set(&mut self, k: &str, v: &str) -> Result<(), String> {
        let m = self.c.st.mode.clone().ok_or("no mode")?;
        let al = (self.key(k).map(|x| x.allowed(&|d| self.cur(d)).to_vec()))
            .ok_or(format!("{k}: not a setting of {m}"))?;
        if !al.iter().any(|x| x == v) {
            return Err(format!("{k} = {v}: not offered now ({al:?})"));
        }
        let old = self.cur(k).ok_or(format!("{k}: no value"))?;
        if old == v {
            return Ok(());
        }
        if !self.undo.iter().any(|u| u.0 == m && u.1 == k) {
            self.undo.push((m.clone(), k.into(), old.clone()))
        }
        let t = Instant::now();
        self.c.w.tx.send(Cmd::Set(k.into(), v.into())).unwrap();
        if !self.pump(10.0, |r| r.cur(k).as_deref() == Some(v)) {
            return Err(format!(
                "{k} {old} → {v}: the screen shows {:?} after 10 s",
                self.cur(k)
            ));
        }
        let sl = conf::slot(k).unwrap();
        let photo = conf::photo(&m);
        let po = self
            .cam
            .params(conf::types(sl, photo), conf::func(&m).unwrap())
            .wait();
        let o = self.cam.settings(&[pb::Setting::Stitching]).wait();
        let (po, o) = (
            po.map_err(|e| e.to_string())?,
            o.map_err(|e| e.to_string())?,
        );
        let x = conf::get(sl, &po.params.unwrap_or_default(), o.stitching, photo);
        if !conf::val(sl, v).is_some_and(|y| conf::same(x, y)) {
            return Err(format!("{k} = {v}: the camera reads back {x}"));
        }
        println!(
            "  {m}: {k} {old} → {v} in {:.0} ms, read back",
            t.elapsed().as_secs_f64() * 1e3
        );
        Ok(())
    }

    fn mode(&mut self, m: &str) -> Result<(), String> {
        let (t, was) = (Instant::now(), self.c.st.mode.clone());
        self.c.w.tx.send(Cmd::Mode(m.into())).unwrap();
        if !self.pump(15.0, |r| r.c.st.mode.as_deref() == Some(m)) {
            return Err(format!(
                "mode {m}: the screen shows {:?} after 15 s",
                self.c.st.mode
            ));
        }
        let o = self
            .cam
            .settings(&[pb::Setting::PhotoMode, pb::Setting::VideoMode])
            .wait();
        let o = o.map_err(|e| e.to_string())?;
        if conf::current(&o).as_deref() != Some(m) {
            return Err(format!(
                "mode {m}: the camera reads back {:?}",
                conf::current(&o)
            ));
        }
        println!(
            "  mode {was:?} → {m} in {:.0} ms, read back",
            t.elapsed().as_secs_f64() * 1e3
        );
        Ok(())
    }

    /// The shutter in a photo mode: the new photo's URI (the screen's note).
    #[cfg_attr(not(unix), allow(dead_code))]
    fn photo(&mut self) -> Result<String, String> {
        let (t, prev) = (Instant::now(), self.c.st.note.clone());
        self.c.w.tx.send(Cmd::Shoot).unwrap();
        let got = |r: &Real| r.c.st.note != prev && r.c.st.note.is_some();
        if !self.pump(40.0, got) || self.c.st.note.as_ref().unwrap().1 {
            return Err(format!("photo: {:?}", self.c.st.note));
        }
        let u = self
            .c
            .st
            .note
            .as_ref()
            .unwrap()
            .0
            .trim_start_matches("photo taken ")
            .to_string();
        println!("  photo {u} in {:.1} s", t.elapsed().as_secs_f64());
        self.made.push(u.clone());
        Ok(u)
    }

    /// The shutter in a video mode: start, a highlight mark `mark` s after it, stop after `secs`. The clip's URI, and
    /// when the screen showed the recording.
    fn record(&mut self, secs: f64, mark: Option<f64>) -> Result<(String, f64), String> {
        let t = Instant::now();
        self.c.w.tx.send(Cmd::Start).unwrap();
        // the screen knows it records from the camera's capture status
        if !self.pump(5.0, |r| running(r.c.st.cap)) {
            return Err(format!(
                "recording: no capture state 5 s after the shutter; {:?}",
                self.c.st.note
            ));
        }
        let shown = t.elapsed().as_secs_f64();
        println!(
            "  recording: the screen shows it {:.0} ms after the shutter",
            shown * 1e3
        );
        if let Some(m) = mark {
            self.pump(m - t.elapsed().as_secs_f64(), |_| false);
            self.c.w.tx.send(Cmd::Mark).unwrap();
            let m = |r: &Real| {
                r.c.st
                    .note
                    .as_ref()
                    .is_some_and(|n| n.0.starts_with("highlight"))
            };
            if !self.pump(5.0, m) {
                return Err(format!("highlight: {:?}", self.c.st.note));
            }
        }
        self.pump(secs - t.elapsed().as_secs_f64(), |_| false);
        let prev = self.c.st.note.clone();
        self.c.w.tx.send(Cmd::Stop).unwrap();
        let got = |r: &Real| r.c.st.note != prev && r.c.st.note.is_some();
        if !self.pump(30.0, got) || !self.c.st.note.as_ref().unwrap().0.starts_with("recorded") {
            return Err(format!("stop: {:?}", self.c.st.note));
        }
        let u = self
            .c
            .st
            .note
            .as_ref()
            .unwrap()
            .0
            .trim_start_matches("recorded ")
            .to_string();
        self.made.push(u.clone());
        println!(
            "  recorded {u}, stopped {:.1} s after the shutter",
            t.elapsed().as_secs_f64()
        );
        Ok((u, shown))
    }

    /// The album's Delete of the items holding exactly `files` (what its button sends), then a fresh listing.
    fn delete(&mut self, files: &[String]) -> Result<(), String> {
        let f: HashSet<&String> = files.iter().collect();
        // the album is listed again shortly after the new files' notifications
        self.pump(15.0, |r| {
            f.iter()
                .all(|u| r.album.iter().any(|it| it.uris.contains(u)))
        });
        let items = (self.album.iter())
            .filter(|it| it.uris.iter().any(|u| f.contains(u)))
            .count();
        let u: Vec<String> = (self.album.iter())
            .filter(|it| it.uris.iter().any(|u| f.contains(u)))
            .flat_map(|it| it.uris.clone())
            .collect();
        if u.iter().collect::<HashSet<_>>() != f {
            return Err(format!(
                "delete: the album's items {u:?} are not the files {files:?}"
            ));
        }
        let (t, k) = (Instant::now(), self.said.len());
        self.w.tx.send(Cc::Delete(u)).unwrap();
        if !self.pump(30.0, |r| r.said[k..].iter().any(|s| s.0.contains("delete"))) {
            return Err("delete: no answer in 30 s".into());
        }
        let s = self.said[k..]
            .iter()
            .find(|s| s.0.contains("delete"))
            .unwrap()
            .clone();
        if s.1 || s.0 != format!("deleted {0} of {0} files", files.len()) {
            return Err(format!("delete: {}", s.0));
        }
        println!(
            "  {items} items deleted through the album in {:.0} ms",
            t.elapsed().as_secs_f64() * 1e3
        );
        Ok(())
    }

    /// The camera as the test found it, however the test ended: a running capture stopped, files it made deleted
    /// (only those: [`ours`]), the settings it changed set back (latest first, each in its mode), the mode. Returns
    /// what failed.
    fn restore(&mut self, files0: &[String], mode0: &str) -> Vec<String> {
        let mut bad = vec![];
        if let Ok(s) = self.cam.capture_status().wait()
            && running(s.state)
        {
            bad.push(format!("a capture still ran ({:?}): stopped", s.state()));
            if let Ok(v) = self.cam.stop_capture(pb::RecordMode::Normal).wait() {
                self.made.push(v.uri)
            }
            self.pump(3.0, |_| false);
        }
        match self.files() {
            Ok(v) => {
                let (left, other) = ours(v, files0, &self.made);
                if !other.is_empty() {
                    bad.push(format!(
                        "new files the test did not make, left alone: {other:?}"
                    ));
                }
                if !left.is_empty() {
                    bad.push(format!("files left by the test, deleted: {left:?}"));
                    if let Err(e) = self.cam.delete(left).wait() {
                        bad.push(format!("deleting them: {e}"))
                    }
                }
            }
            Err(e) => bad.push(e),
        }
        while let Some((m, k, v)) = self.undo.pop() {
            if self.c.st.mode.as_deref() != Some(&m)
                && let Err(e) = self.mode(&m)
            {
                bad.push(e)
            }
            let n = self.undo.len();
            if let Err(e) = self.set(&k, &v) {
                bad.push(format!("setting back: {e}"))
            }
            // set pushes nothing for a value it sets back
            self.undo.truncate(n);
        }
        if self.c.st.mode.as_deref() != Some(mode0)
            && let Err(e) = self.mode(mode0)
        {
            bad.push(e)
        }
        bad
    }
}

/// Of the camera's files `now`, the ones a real-camera test may delete: new since `files0` and of a capture it made
/// (`made`, the URIs the camera reported; their recording's other files by the recording key: the proxy, a photo's
/// DNG); and the other new ones, someone else's (a clip shot on the camera meanwhile), which stay.
fn ours(now: Vec<String>, files0: &[String], made: &[String]) -> (Vec<String>, Vec<String>) {
    let key = |u: &str| crate::library::key(crate::album::name(u));
    let ks: HashSet<String> = (made.iter())
        .filter(|u| !u.is_empty())
        .map(|u| key(u))
        .collect();
    (now.into_iter())
        .filter(|u| !files0.contains(u))
        .partition(|u| ks.contains(&key(u)))
}

/// What a real-camera test deletes: the files of the photo and the clip it made, not a clip that appeared meanwhile.
#[test]
fn ours_only() {
    let d = |n: &str| format!("/DCIM/Camera01/{n}");
    let f0 = vec![d("VID_20261025_100000_00_001.insv")];
    let now: Vec<String> = [
        "VID_20261025_100000_00_001.insv",
        "IMG_20261025_101010_00_002.insp",
        "IMG_20261025_101010_00_002.dng",
        "VID_20261025_101100_00_003.insv",
        "LRV_20261025_101100_01_003.lrv",
        "VID_20261025_101200_00_004.insv",
        "LRV_20261025_101200_01_004.lrv",
    ]
    .map(d)
    .into();
    let made = [
        d("IMG_20261025_101010_00_002.insp"),
        d("VID_20261025_101100_00_003.insv"),
        String::new(),
    ];
    let (del, other) = ours(now.clone(), &f0, &made);
    assert_eq!((&del[..], &other[..]), (&now[1..5], &now[5..]));
}

/// The mode cards from a `/CONF` (cam's simulated X5's): its 360 block's modes grouped photo, video, live in its order,
/// by the camera app's names, every one marked untested but the two whose switch ran on an X5 (`real_writes`).
#[test]
fn modes_marked() {
    let cf = conf::Conf::parse(71, cam::sim::CONF.as_bytes()).unwrap();
    let c = cards(cf.block(true).unwrap());
    let got: Vec<(&str, Vec<(&str, bool)>)> = (c.iter())
        .map(|(g, l)| (*g, l.iter().map(|x| (x.1.as_str(), x.2)).collect()))
        .collect();
    assert_eq!(
        got,
        [
            ("Photo", vec![("Photo", true), ("PHOTO_HDR", false)]),
            (
                "Video",
                vec![("Video", true), ("PureVideo", false), ("Timelapse", false)]
            ),
            ("Live", vec![("360° Live", false)]),
        ]
    );
    assert!(
        cards(cf.block(false).unwrap())
            .iter()
            .all(|g| g.0 != "Live")
    );
}

/// The settings of a mode from a `/CONF` (cam's simulated X5's VIDEO_NORMAL, in FULL_AUTO as the replay reports it):
/// the panel's rows in the app's order (ISO with the one value FULL_AUTO allows, Auto), the read-only duration under
/// More settings; the self-timer apart in PHOTO_SINGLE; untested only where the write has not run on an X5.
#[test]
fn settings_rows() {
    let cf = conf::Conf::parse(71, cam::sim::CONF.as_bytes()).unwrap();
    let x = pb::params::Exposure {
        program: pb::params::exposure::Program::FullAuto as i32,
        ..Default::default()
    };
    let st = |m: &str| St {
        on: true,
        conf: Some(Arc::new(cf.clone())),
        both: true,
        mode: Some(m.into()),
        po: pb::Params {
            video_exposure: Some(x),
            photo_exposure: Some(x),
            resolution: conf::val(Slot::Res, "5760_2880_30").unwrap() as i32,
            ..Default::default()
        },
        ..Default::default()
    };
    let b = cf.block(true).unwrap();
    let s = st("VIDEO_NORMAL");
    let ([main, more], timer, other) = rows(&s, b.mode("VIDEO_NORMAL").unwrap(), "VIDEO_NORMAL");
    let names = |v: &[Row]| v.iter().map(|r| r.label).collect::<Vec<_>>();
    assert_eq!(
        names(&main),
        ["Resolution", "Exposure", "ISO", "EV", "White balance"]
    );
    assert_eq!(names(&more), ["Duration"]);
    assert!(timer.is_none() && other.is_empty());
    let r = |l: &str| main.iter().find(|r| r.label == l).unwrap();
    assert_eq!(
        (r("ISO").al.as_slice(), r("ISO").cur.as_deref()),
        (&["0".to_string()][..], Some("0"))
    );
    assert_eq!(r("Resolution").cur.as_deref(), Some("5760_2880_30"));
    assert_eq!(r("Exposure").cur.as_deref(), Some("FULL_AUTO"));
    // untested: EV's write (not in CHECKED); the duration is read only, not untested
    let tags: Vec<(&str, bool)> = (main.iter().chain(&more))
        .map(|r| (r.label, r.wired && !r.ok))
        .collect();
    assert_eq!(
        tags,
        [
            ("Resolution", false),
            ("Exposure", false),
            ("ISO", false),
            ("EV", true),
            ("White balance", false),
            ("Duration", false)
        ]
    );
    assert!(!more[0].wired);
    let s = st("PHOTO_SINGLE");
    let ([main, more], timer, _) = rows(&s, b.mode("PHOTO_SINGLE").unwrap(), "PHOTO_SINGLE");
    assert_eq!(names(&main), ["EV", "White balance"]);
    assert!(more.is_empty());
    let t = timer.unwrap();
    assert_eq!((t.label, t.al.len(), t.ok), ("Self-timer", 2, true));
    assert_eq!(shown(Slot::Prog, "ISO_PRIORITY"), "ISO priority");
    assert_eq!(shown(Slot::Prog, "FULL_AUTO"), "Full auto");
}

/// 360° Live's white balance ran on an X5 (the user, 2027-01-01), its EV didn't: only that one says untested.
#[test]
fn live_rows() {
    let j = r#"{"Sphere06C": {"photo_sub_mode": [], "video_sub_mode": [], "live_sub_mode": ["VIDEO_LIVING_MODE_PANO"],
        "VIDEO_LIVING_MODE_PANO": {
            "exposure_bias": {"depend_on": [], "list": {"default": ["-0.3", "0", "0.3"]}},
            "white_balance": {"depend_on": [], "list": {"default": ["0", "4000"]}}
        }}}"#;
    let cf = conf::Conf::parse(71, j.as_bytes()).unwrap();
    let m = "VIDEO_LIVING_MODE_PANO";
    let s = St {
        on: true,
        conf: Some(Arc::new(cf.clone())),
        both: true,
        mode: Some(m.into()),
        ..Default::default()
    };
    let ([main, _], ..) = rows(&s, cf.block(true).unwrap().mode(m).unwrap(), m);
    let tags: Vec<_> = main.iter().map(|r| (r.label, r.wired && !r.ok)).collect();
    assert_eq!(tags, [("EV", true), ("White balance", false)]);
}

/// AdaptiveTone is one of the panel's rows: in a VIDEO_NORMAL of the X5's settings (`/CONF` cut to them), the rows
/// end with HDR, I-Log and AdaptiveTone, and More settings holds the other three (Max ISO, lens exposure, color).
#[test]
fn adaptive_row() {
    let j = r#"{"Sphere06C": {"photo_sub_mode": [], "video_sub_mode": ["VIDEO_NORMAL"], "live_sub_mode": [],
        "VIDEO_NORMAL": {
            "record_resolution": {"depend_on": [], "list": {"default": ["7680_3840_30", "5760_2880_30"]}},
            "white_balance": {"depend_on": [], "list": {"default": ["0", "4000"]}},
            "video_iso_top_limit": {"depend_on": [], "list": {"default": ["0", "3200"]}},
            "exposure_individual": {"depend_on": [], "list": {"default": ["off", "individual"]}},
            "color_mode": {"depend_on": [], "list": {"default": ["STANDARD", "VIVID", "FLAT"]}},
            "hdr_switch": {"depend_on": [], "list": {"default": ["true", "false"]}},
            "i_log_switch": {"depend_on": [], "list": {"default": ["true", "false"]}},
            "p3_switch": {"depend_on": [], "list": {"default": ["true", "false"]}}
        }}}"#;
    let cf = conf::Conf::parse(71, j.as_bytes()).unwrap();
    let s = St {
        on: true,
        conf: Some(Arc::new(cf.clone())),
        both: true,
        mode: Some("VIDEO_NORMAL".into()),
        ..Default::default()
    };
    let md = cf.block(true).unwrap().mode("VIDEO_NORMAL").unwrap();
    let ([main, more], ..) = rows(&s, md, "VIDEO_NORMAL");
    let names = |v: &[Row]| v.iter().map(|r| r.label).collect::<Vec<_>>();
    assert_eq!(
        names(&main),
        [
            "Resolution",
            "White balance",
            "Active HDR",
            "I-Log",
            "AdaptiveTone"
        ]
    );
    assert_eq!(names(&more), ["Max ISO", "Lens exposure", "Color"]);
}

/// The mode cards for the room the panel has: two rows (6 in three columns), one when two don't fit with the shutter,
/// the main settings and the More settings line in view, never more than the modes; and which: the design's four first
/// (Video, PureVideo, Photo, Timelapse), then the X5's others in its order, the current mode in place of the last when
/// it is not among them.
#[test]
fn mode_cards() {
    let [h, gap] = super::CARD;
    assert_eq!(fits(-100.0, 3, 14), 3);
    assert_eq!(fits(2.0 * h + gap - 1.0, 3, 14), 3);
    assert_eq!(fits(2.0 * h + gap, 3, 14), 6);
    assert_eq!(fits(2.0 * h + gap, 2, 14), 4);
    assert_eq!(fits(10.0 * (h + gap), 3, 14), 6);
    assert_eq!(fits(10.0 * (h + gap), 3, 5), 5);
    // the X5's 360 modes in its /CONF order
    let all: Vec<String> = [
        "PHOTO_STARLAPSE",
        "PHOTO_SINGLE",
        "PHOTO_BURST",
        "PHOTO_INTERVAL",
        "VIDEO_DASHCAM",
        "VIDEO_PURE",
        "VIDEO_GIMBAL",
        "VIDEO_TIMELAPSE",
        "VIDEO_TIMESHIFT",
        "VIDEO_NORMAL",
        "VIDEO_BULLETTIME",
        "VIDEO_LOOPRECORDING",
        "VIDEO_LIVING_MODE_WIDE",
        "VIDEO_LIVING_MODE_PANO",
    ]
    .map(String::from)
    .into();
    let four = [
        "VIDEO_NORMAL",
        "VIDEO_PURE",
        "PHOTO_SINGLE",
        "VIDEO_TIMELAPSE",
    ];
    assert_eq!(pick(&all, "VIDEO_NORMAL", 4), four);
    assert_eq!(pick(&all, "PHOTO_SINGLE", 4), four);
    assert_eq!(
        pick(&all, "VIDEO_NORMAL", 6),
        [&four[..], &["PHOTO_STARLAPSE", "PHOTO_BURST"]].concat()
    );
    // a mode outside them takes the last card's place
    assert_eq!(
        pick(&all, "VIDEO_TIMESHIFT", 4),
        [
            "VIDEO_NORMAL",
            "VIDEO_PURE",
            "PHOTO_SINGLE",
            "VIDEO_TIMESHIFT"
        ]
    );
    assert_eq!(
        pick(&all, "VIDEO_LIVING_MODE_PANO", 6)[4..],
        ["PHOTO_STARLAPSE", "VIDEO_LIVING_MODE_PANO"]
    );
    // the room's rows: two in three columns, one when two don't fit
    let room = |r: f32| fits(r * (h + gap) - gap, 3, all.len());
    assert_eq!(
        pick(&all, "VIDEO_TIMESHIFT", room(2.0)),
        [&four[..], &["PHOTO_STARLAPSE", "VIDEO_TIMESHIFT"]].concat()
    );
    assert_eq!(
        pick(&all, "VIDEO_TIMESHIFT", room(1.5)),
        ["VIDEO_NORMAL", "VIDEO_PURE", "VIDEO_TIMESHIFT"]
    );
    assert_eq!(pick(&all, "VIDEO_NORMAL", room(1.5)), four[..3]);
    assert_eq!(pick(&all, "VIDEO_NORMAL", room(8.0)).len(), 6);
    // a mode the camera doesn't have changes nothing
    assert_eq!(pick(&all, "VIDEO_SUPER", 4), four);
    // a camera without some of the four (a single lens): its own first
    let one: Vec<String> = ["PHOTO_SINGLE", "VIDEO_NORMAL", "VIDEO_SUPER"]
        .map(String::from)
        .into();
    assert_eq!(
        pick(&one, "VIDEO_SUPER", 3),
        ["VIDEO_NORMAL", "PHOTO_SINGLE", "VIDEO_SUPER"]
    );
}

/// The shutter's words: its label and line per kind of mode, running, the self-timer, what fits.
#[test]
fn shutter_words() {
    let w = |m, run, t, left| words(m, run, t, left);
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(
        w("VIDEO_NORMAL", None, None, (0, 16860)),
        s(
            "Start recording",
            "Space bar · 4:41 h fit at this resolution"
        )
    );
    assert_eq!(
        w("VIDEO_NORMAL", Some(42), None, (0, 16860)),
        s("Stop recording", "0:42 · Space bar")
    );
    assert_eq!(
        w("VIDEO_TIMELAPSE", None, None, (0, 0)),
        s("Start timelapse", "Space bar")
    );
    assert_eq!(
        w("VIDEO_TIMELAPSE", Some(3725), None, (0, 0)),
        s("Stop timelapse", "1:02:05 · Space bar")
    );
    assert_eq!(
        w("PHOTO_SINGLE", None, None, (812, 7200)),
        s("Take photo", "Space bar · 812 photos fit")
    );
    assert_eq!(
        w("PHOTO_SINGLE", None, Some(3), (812, 0)),
        s("Cancel self-timer", "Photo in 3 s · Space bar")
    );
    assert_eq!(
        w("PHOTO_INTERVAL", None, None, (90, 7200)),
        s("Start interval", "Space bar · 90 photos fit")
    );
    assert_eq!(
        w("VIDEO_LIVING_MODE_PANO", None, None, (0, 7200)).0,
        "Streamed by this app"
    );
}

/// The shutter sends what its button says: a photo in a photo mode, a start while the screen shows no capture, a stop
/// while it shows one (the worker sends nothing when the camera is otherwise), nothing in a live mode; the self-timer
/// of an interval mode starts it.
#[test]
fn shutter_cmds() {
    let name = |c: Option<Cmd>| match c {
        Some(Cmd::Shoot) => "photo",
        Some(Cmd::Start) => "start",
        Some(Cmd::Stop) => "stop",
        Some(_) => "other",
        None => "none",
    };
    for (m, run, want) in [
        ("PHOTO_SINGLE", false, "photo"),
        ("PHOTO_BURST", true, "photo"),
        ("VIDEO_NORMAL", false, "start"),
        ("VIDEO_NORMAL", true, "stop"),
        ("VIDEO_TIMELAPSE", true, "stop"),
        ("PHOTO_INTERVAL", false, "start"),
        ("VIDEO_LIVING_MODE_PANO", false, "none"),
    ] {
        assert_eq!(name(press(conf::shot(m), run)), want, "{m} {run}");
    }
}

/// The camera's wall clock in a file name (`IMG_20261025_034512_00_123.jpg`) read in this computer's zone, unix s.
#[cfg(unix)]
fn named(u: &str) -> Option<i64> {
    let p: Vec<&str> = crate::album::name(u).split('_').collect();
    let n = |s: &str, a: usize, b: usize| s.get(a..b)?.parse::<i32>().ok();
    let (d, t) = (p.get(1)?, p.get(2)?);
    // SAFETY: mktime only reads and normalises the tm it is given
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        (tm.tm_year, tm.tm_mon, tm.tm_mday) = (n(d, 0, 4)? - 1900, n(d, 4, 6)? - 1, n(d, 6, 8)?);
        (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) =
            (n(t, 0, 2)?, n(t, 2, 4)?, n(t, 4, 6)?, -1);
        Some(libc::mktime(&mut tm) as i64)
    }
}

#[cfg(unix)]
fn unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Notifications by kind, as `kind ×count`.
#[cfg_attr(not(unix), allow(dead_code))]
fn codes(notes: &[(Instant, Note)]) -> String {
    let mut v: Vec<(String, usize)> = vec![];
    for (_, n) in notes {
        let k = match n {
            Note::Other(c, _) => format!("{c}"),
            n => format!("{n:?}").split('(').next().unwrap_or("").to_string(),
        };
        match v.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1 += 1,
            None => v.push((k, 1)),
        }
    }
    v.iter()
        .map(|(k, n)| format!("{k} ×{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The real X5 with the state-changing checks the user allowed (`X5_CAMERA_WRITE=<scratch dir>`), each through the
/// command its control sends, checked with reads of its own on the same session: a setting of the current mode
/// changed and set back; a test photo; a time sync, the clock skew from the photo's name (already after a sync: the
/// worker's connect sets the clock, and the X5 does not report it, so nothing reads it before) and from the clip's
/// after the manual one; a favourite on an existing clip and off again; a 5 s clip in VIDEO_NORMAL with a highlight
/// mark (the clip's HIGHLIGHT trailer record) and the notifications meanwhile; the photo and the clip in the album,
/// then deleted from it. Mode, settings and file list end as they began, also when a check fails.
#[cfg(unix)]
#[test]
fn real_writes() {
    let Some(d) = std::env::var_os("X5_CAMERA_WRITE").map(PathBuf::from) else {
        eprintln!("X5_CAMERA_WRITE not set: skipping");
        return;
    };
    std::fs::create_dir_all(&d).unwrap();
    let mut r = Real::open(&d);
    let ready = |r: &Real| r.c.st.conf.is_some() && r.c.st.mode.is_some() && r.albums > 0;
    assert!(r.pump(60.0, ready), "no /CONF, mode or album in 60 s");
    let (files0, snap0, mode0) = (r.files().unwrap(), r.snap(), r.c.st.mode.clone().unwrap());
    println!("start: mode {mode0}, {} files\n{snap0}", files0.len());
    let mut fav0 = None;
    let res = (|| -> Result<(), String> {
        // a setting of the current mode and back: the first of these it offers a choice in
        let (k, was, to) = ["exposure_bias", "white_balance", "photography_self_timer"]
            .into_iter()
            .find_map(|k| {
                let was = r.cur(k)?;
                let al = r.key(k)?.allowed(&|d| r.cur(d)).to_vec();
                Some((k, was.clone(), al.into_iter().find(|v| *v != was)?))
            })
            .ok_or("no setting to change")?;
        let n = r.notes.lock().unwrap().len();
        r.set(k, &to)?;
        r.pump(1.0, |_| false);
        println!(
            "  notifications after the change: {}",
            codes(&r.notes.lock().unwrap()[n..])
        );
        r.set(k, &was)?;
        r.undo.clear();

        // a favourite on an existing clip (the one the test downloads elsewhere), off again
        let it = (r.album.iter().find(|i| i.key.contains("141148")))
            .or(r.album.iter().find(|i| i.kind == crate::album::Kind::Video))
            .ok_or("no clip")?
            .clone();
        let flag = it.flag().to_string();
        fav0 = Some((flag.clone(), it.fav));
        for on in [!it.fav, it.fav] {
            let (n, k, a) = (r.albums, r.notes.lock().unwrap().len(), r.said.len());
            r.w.tx.send(Cc::Fav(vec![(flag.clone(), on)])).unwrap();
            let said = |r: &Real| {
                r.said[a..]
                    .iter()
                    .find(|s| s.0.starts_with("favorite"))
                    .cloned()
            };
            if !r.pump(10.0, |r| said(r).is_some()) {
                return Err(format!("favourite {on}: no answer"));
            }
            let refused = said(&r).unwrap().1;
            let shown =
                |r: &Real| r.albums > n && r.album.iter().any(|x| x.key == it.key && x.fav == on);
            if !refused && !r.pump(10.0, shown) {
                return Err(format!("favourite {on}: the album does not show it"));
            }
            let l = r.cam.favorites().wait().map_err(|e| e.to_string())?;
            let f = l.marks.iter().find(|e| e.path == flag);
            let f = f.and_then(|e| e.favorite).map(|f| f.on);
            println!(
                "  favourite {on} on {flag}: {}; the camera's list says {f:?} ({} favourites); notifications: {}",
                if refused {
                    "REFUSED by the camera"
                } else {
                    "the album shows it"
                },
                l.marks
                    .iter()
                    .filter(|e| e.favorite.is_some_and(|f| f.on))
                    .count(),
                codes(&r.notes.lock().unwrap()[k..])
            );
            // the X5 (fw v1.13.21) answers SET_FAVORITES with status 400 in every form tried: nothing to set back
            if f.unwrap_or(false) != if refused { it.fav } else { on } {
                return Err(format!("favourite {on}: the camera says {f:?}"));
            }
            if refused {
                break;
            }
        }

        let t = unix();
        let p = r.photo()?;
        let con = named(&p).ok_or("photo name")? - t;
        println!("  clock skew after the connect's sync (photo name): {con:+} s");

        let k = r.said.len();
        r.w.tx.send(Cc::Time).unwrap();
        let synced = |r: &Real| {
            r.said[k..]
                .iter()
                .find(|s| s.0.contains("clock") || s.0.contains("time sync"))
                .cloned()
        };
        match (r.pump(10.0, |r| synced(r).is_some()), synced(&r)) {
            (true, Some((_, false))) => {}
            (_, s) => return Err(format!("time sync: {s:?}")),
        }

        r.mode("VIDEO_NORMAL")?;
        let n = r.notes.lock().unwrap().len();
        let t = unix();
        let (v, shown) = r.record(5.0, Some(3.5))?;
        let after = named(&v).ok_or("clip name")? - t;
        let ns = r.notes.lock().unwrap()[n..].to_vec();
        println!("  clock skew after the manual sync (clip name): {after:+} s");
        println!("  notifications during the clip: {}", codes(&ns));
        for (at, x) in &ns {
            if let Note::Capture(_) | Note::Record(_) | Note::Stopped(_) = x {
                println!(
                    "    +{:.2} s {x:?}",
                    at.duration_since(ns[0].0).as_secs_f64()
                )
            }
        }
        if after.abs() > 2 {
            return Err(format!("clock skew {after:+} s after the sync"));
        }
        let (new, other) = ours(r.files()?, &files0, &r.made);
        println!(
            "  new files: {new:?}, not the test's: {other:?} (the screen showed the clip after {shown:.2} s)"
        );
        let h = r.cam.file_extra(&v, 10).wait();
        println!(
            "  HIGHLIGHT record of the clip: {:?}",
            h.as_ref().map(|b| (
                b.len(),
                b.iter()
                    .take(48)
                    .map(|x| format!("{x:02x}"))
                    .collect::<String>()
            ))
        );
        if h.as_ref().map_or(true, |b| b.is_empty()) {
            return Err(format!("no highlight in the clip: {:?}", h.err()));
        }
        r.delete(&new)?;
        r.mode(&mode0)
    })();
    let mut bad: Vec<String> = res.err().into_iter().collect();
    if let Some((u, f)) = fav0
        && r.cam.favorites().wait().is_ok_and(|l| {
            l.marks
                .iter()
                .any(|e| e.path == u && e.favorite.is_some_and(|x| x.on) != f)
        })
    {
        bad.push(format!("favourite of {u} not back at {f}: set back"));
        let _ = r.w.tx.send(Cc::Fav(vec![(u, f)]));
        r.pump(3.0, |_| false);
    }
    bad.extend(r.restore(&files0, &mode0));
    let (files1, snap1) = (r.files(), r.snap());
    if files1.as_ref() != Ok(&files0) {
        bad.push(format!("file list differs: {files1:?}"))
    }
    if snap1 != snap0 {
        bad.push(format!("settings differ:\n{snap1}"))
    }
    println!(
        "end: mode {:?}, {} files, settings {}",
        r.c.st.mode,
        files1.map_or(0, |v| v.len()),
        if snap1 == snap0 {
            "as at the start"
        } else {
            "CHANGED"
        }
    );
    let t = Instant::now();
    drop(r);
    println!(
        "session closed in {:.0} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    assert!(bad.is_empty(), "{bad:#?}");
}

/// I-Log against the standard colour on the real X5, for the I-Log curve's measurement (`X5_CAMERA_ILOG=<out dir>`):
/// VIDEO_NORMAL at 5.7K30 with Active HDR and AdaptiveTone off (what I-Log needs), manual exposure
/// (`X5_ILOG_EXPO=<iso>,<shutter>`, default 1600,1/30) and a fixed white balance; 3 s in I-Log, then 3 s in the standard
/// colour of the same scene, no highlight marks (their HIGHLIGHT records printed against real_writes' marked clip);
/// both clips' main files downloaded to the out dir and the clips deleted through the album; every setting and the
/// mode set back.
#[test]
fn real_ilog() {
    let Some(d) = std::env::var_os("X5_CAMERA_ILOG").map(PathBuf::from) else {
        eprintln!("X5_CAMERA_ILOG not set: skipping");
        return;
    };
    let ex = std::env::var("X5_ILOG_EXPO").unwrap_or("1600,1/30".into());
    let (iso, sh) = ex.split_once(',').unwrap();
    std::fs::create_dir_all(&d).unwrap();
    let mut r = Real::open(&d);
    let ready = |r: &Real| r.c.st.conf.is_some() && r.c.st.mode.is_some() && r.albums > 0;
    assert!(r.pump(60.0, ready), "no /CONF, mode or album in 60 s");
    let (files0, snap0, mode0) = (r.files().unwrap(), r.snap(), r.c.st.mode.clone().unwrap());
    println!("start: mode {mode0}, {} files\n{snap0}", files0.len());
    let mut clips = vec![];
    let res = (|| -> Result<(), String> {
        r.mode("VIDEO_NORMAL")?;
        let ks = [
            "record_resolution",
            "hdr_switch",
            "p3_switch",
            "i_log_switch",
            "color_mode",
            "exposure_program",
            "exposure_iso",
            "exposure_shutter_speed",
            "white_balance",
            "exposure_bias",
        ];
        println!("  VIDEO_NORMAL: {:?}", ks.map(|k| (k, r.cur(k))));
        for (k, v) in [
            ("record_resolution", "5760_2880_30"),
            ("hdr_switch", "true"),
            ("p3_switch", "false"),
            ("exposure_program", "MANUAL"),
            ("exposure_iso", iso),
            ("exposure_shutter_speed", sh),
            ("white_balance", "4000"),
            ("exposure_bias", "0"),
        ] {
            r.set(k, v)?
        }
        for ilog in ["true", "false"] {
            let f0 = r.files()?;
            r.set("i_log_switch", ilog)?;
            if ilog == "false" {
                r.set("color_mode", "STANDARD")?;
            }
            r.pump(1.0, |_| false);
            let (u, _) = r.record(3.0, None)?;
            let new = ours(r.files()?, &f0, &r.made).0;
            let h = r
                .cam
                .file_extra(&u, 10)
                .wait()
                .map(|b| b.iter().map(|x| format!("{x:02x}")).collect::<String>());
            println!("  I-Log {ilog}: {new:?}; HIGHLIGHT record {h:?}");
            clips.push(new);
        }
        for u in clips.iter().flatten().filter(|u| !u.ends_with(".lrv")) {
            let (t, dst) = (Instant::now(), d.join(crate::album::name(u)));
            let n = r
                .cam
                .download(u, &dst, dl::CONNS)
                .done
                .wait()
                .map_err(|e| format!("{u}: {e}"))?;
            println!(
                "  downloaded {} ({n} B) in {:.1} s",
                dst.display(),
                t.elapsed().as_secs_f64()
            );
        }
        r.delete(&clips.concat())
    })();
    let mut bad: Vec<String> = res.err().into_iter().collect();
    bad.extend(r.restore(&files0, &mode0));
    let (files1, snap1) = (r.files(), r.snap());
    if files1.as_ref() != Ok(&files0) {
        bad.push(format!("file list differs: {files1:?}"))
    }
    if snap1 != snap0 {
        bad.push(format!("settings differ:\n{snap1}"))
    }
    println!(
        "end: mode {:?}, {} files, settings {}",
        r.c.st.mode,
        files1.map_or(0, |v| v.len()),
        if snap1 == snap0 {
            "as at the start"
        } else {
            "CHANGED"
        }
    );
    drop(r);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A RenderState on `g` for one frame of a screen without a window.
pub(crate) fn render(g: &Gpu) -> RenderState {
    let f = wgpu::TextureFormat::Bgra8Unorm;
    RenderState {
        adapter: g.adapter.clone(),
        available_adapters: vec![],
        instance: g.instance.clone(),
        device: g.device.clone(),
        queue: g.queue.clone(),
        target_format: f,
        renderer: Arc::new(egui::mutex::RwLock::new(eframe::egui_wgpu::Renderer::new(
            &g.device,
            f,
            Default::default(),
        ))),
    }
}

/// The views of the 360 picture on offer in one frame of the picture (`ctx` with AccessKit on), by name: the lens
/// presets and the whole sphere.
fn looks(c: &mut Capture, ctx: &egui::Context, rs: &RenderState) -> usize {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 800.0),
        )),
        ..Default::default()
    };
    let mut o = ctx.run_ui(raw, |ui| c.picture(ui, rs));
    o.textures_delta.clear();
    let u = o.platform_output.accesskit_update.expect("AccessKit is on");
    (Lens::ALL.map(Lens::name).iter().chain(&["Whole sphere"]))
        .filter(|n| u.nodes.iter().any(|(_, x)| x.label() == Some(n)))
        .count()
}

/// Webcam Mode pictures replayed (`webcam::tests::synth`; skipped without ffmpeg): with a flat
/// 1920 × 1080 one the screen offers none of the views of the 360 picture (they would do nothing to it), with a 2:1
/// one all five. (A replay's size is known with its first picture; the camera's from the size asked: `real_webcam`.)
#[test]
fn webcam_looks() {
    let t = crate::clip::tests::Tmp::new("webcam-looks");
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let (ctx, rs) = (egui::Context::default(), render(&g));
    ctx.enable_accesskit();
    for (w, h, n) in [(1920, 1080, 0), (2880, 1440, 5)] {
        let Some(f) = webcam::tests::synth(&t.0, w, h, 3) else {
            eprintln!("ffmpeg made no MJPEG: skipping");
            return;
        };
        let hk = Hook {
            on: true,
            webcam: Some(webcam::Input::File(f)),
            ..Default::default()
        };
        let mut c = Capture::new(
            &g,
            &cx,
            &egui::Context::default(),
            Taps::default(),
            Some(hk),
        );
        // the screen's frames draw the viewer, which takes the pictures
        let t0 = Instant::now();
        while c
            .web
            .as_ref()
            .is_none_or(|w| w.lock().unwrap().pano().is_none())
        {
            assert!(
                t0.elapsed() < Duration::from_secs(10),
                "{w} × {h}: no picture"
            );
            c.tick();
            looks(&mut c, &ctx, &rs);
            thread::sleep(Duration::from_millis(16));
        }
        let shown = looks(&mut c, &ctx, &rs);
        println!("{w} × {h}: {shown} views on offer");
        assert_eq!(shown, n);
    }
}

/// The X5 in Webcam Mode (skipped without it; it shows whoever sits there: nothing of its pictures is kept): the
/// screen's stream at 2880 × 1440 with the views of the 360 picture on offer, its size switched to 1920 × 1080 while
/// the Live screen's output holds the source (as during one of its passes) with none on offer, stopped and started,
/// and the device free for a new stream the moment the screen is gone.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn real_webcam() {
    let Ok(dev) = media::uvc::Uvc::find() else {
        eprintln!("no X5 in Webcam Mode: skipping");
        return;
    };
    let _cam = webcam::CAM.lock().unwrap_or_else(|e| e.into_inner());
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let h = Hook {
        on: true,
        webcam: Some(webcam::Input::Uvc(2880, 1440)),
        ..Default::default()
    };
    let mut c = Capture::new(&g, &cx, &egui::Context::default(), Taps::default(), Some(h));
    let t = g.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 640,
            height: 360,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::player::FMT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let tv = t.create_view(&Default::default());
    let (ctx, rs) = (egui::Context::default(), render(&g));
    ctx.enable_accesskit();
    let looks = |c: &mut Capture| looks(c, &ctx, &rs);
    // a viewer at 60 Hz until it showed `n` pictures: how long it took, the picture's shape
    let show = |c: &mut Capture, n: u64, what: &str| {
        let t0 = Instant::now();
        loop {
            c.tick();
            let w = c.web.as_ref().unwrap();
            let mut w = w.lock().unwrap();
            w.show(&tv, [640, 360], false);
            assert!(w.err().is_none(), "{what}: {:?}", w.err());
            if w.shown >= n {
                println!(
                    "{what}: {n} pictures in {:.2} s; {}",
                    t0.elapsed().as_secs_f64(),
                    w.report()
                );
                return w.pano();
            }
            drop(w);
            assert!(
                t0.elapsed() < Duration::from_secs(10),
                "{what}: {} pictures",
                n
            );
            thread::sleep(Duration::from_millis(16));
        }
    };
    assert_eq!(show(&mut c, 60, "2880 × 1440"), Some(true));
    assert_eq!(looks(&mut c), 5);
    // the size combo's switch, timed: the UI thread waits for the reader to stop
    let size = |c: &mut Capture, w| {
        let t0 = Instant::now();
        c.web_in = w;
        c.web_off();
        t0.elapsed().as_secs_f64() * 1e3
    };
    let held = c.source(Src::Webcam).unwrap();
    let ms = size(&mut c, webcam::Input::Uvc(1920, 1080));
    println!("stopped in {ms:.0} ms");
    // none from the switch on: the size asked for is flat
    c.tick();
    assert_eq!(looks(&mut c), 0);
    assert_eq!(
        show(&mut c, 60, "switched to 1920 × 1080 while held"),
        Some(false)
    );
    assert_eq!(looks(&mut c), 0);
    drop(held);
    c.want = false;
    c.tick();
    assert!(c.web.is_none());
    c.want = true;
    assert_eq!(show(&mut c, 30, "stopped and started"), Some(false));
    // switched back and forth within the camera's mode switch (no frames for ~1.7 s)
    size(&mut c, webcam::Input::Uvc(2880, 1440));
    c.tick();
    thread::sleep(Duration::from_millis(300));
    let ms = size(&mut c, webcam::Input::Uvc(1920, 1080));
    println!("stopped within the camera's mode switch in {ms:.0} ms");
    assert!(ms < 150.0);
    assert_eq!(show(&mut c, 30, "switched twice"), Some(false));
    let t0 = Instant::now();
    drop(c);
    let mut u = media::uvc::Uvc::open(&dev, 1920, 1080).unwrap();
    assert!(u.next(&mut vec![], Duration::from_secs(5)).unwrap());
    println!(
        "screen gone, a new stream's first frame {:.2} s later",
        t0.elapsed().as_secs_f64()
    );
}

/// The GPU memory in use on the AMD device (amdgpu's counters for the whole device, every process): VRAM and GTT, MiB.
pub(crate) fn amd_mem() -> Option<[u64; 2]> {
    let d = std::fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .find(|e| {
            let p = e.path().join("device/vendor");
            e.file_name().to_string_lossy().starts_with("card")
                && std::fs::read_to_string(p).is_ok_and(|v| v.trim() == "0x1002")
        })?;
    let r = |f: &str| -> Option<u64> {
        let s = std::fs::read_to_string(d.path().join("device").join(f)).ok()?;
        Some(s.trim().parse::<u64>().ok()? >> 20)
    };
    Some([r("mem_info_vram_used")?, r("mem_info_gtt_used")?])
}

/// A measurement for following someone on the live preview (not built): the subject tracker (`track::Tracker`:
/// VitTrack, YOLOX-nano re-detection, re-ID; the models `ai::MODELS` loads) stepped on the replayed preview's equirect,
/// the newest picture each step, as fast as it goes for 10 s: at the preview's size (2656 × 1328) and at half, alone,
/// then at the preview's size beside the Stream place's 1920 × 1080 30 fps H.264 stream (RTMP to a port nothing listens
/// on: the encoder runs, the publisher retries) taking the same pictures. Per step the equirect's draw and the step (its
/// crops, tracker, detector and re-ID runs waited for: `Ai::timing`), the steps a second, the memory amdgpu counts on
/// the device before and after loading the models and while it runs. The subject: the first person or animal the
/// detector finds over the sphere, else a box ahead. The replayed preview has nobody in it: last, the same on 300 frames
/// of `$X5_SAMPLES/v627.insv` (a square at night, people walking) stitched at the preview's size, following its first
/// person found. Prints only.
#[test]
#[ignore = "a measurement: the subject tracker on the live preview"]
fn follow_cost() {
    use crate::live::Source;
    let Some(r) = recording() else { return };
    let (g, _w, mut c) = rig(&r, true);
    let m0 = amd_mem();
    let t0 = Instant::now();
    until(&mut c, 40.0, |c| {
        (c.feed.as_ref()).is_some_and(|f| f.lock().unwrap().ready())
    });
    println!(
        "preview ready in {:.1} s; {:?}; GPU memory before the models (VRAM, GTT MiB): {m0:?}",
        t0.elapsed().as_secs_f64(),
        c.st.params.as_ref().map(|p| (p.width, p.height, p.fps))
    );
    let feed = c.feed.clone().unwrap();
    let pct = |v: &mut Vec<f64>| -> String {
        if v.is_empty() {
            return "none".into();
        }
        v.sort_by(f64::total_cmp);
        let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
        format!("{:.1} / {:.1} / {:.1}", at(0.5), at(0.95), v[v.len() - 1])
    };
    let tl = Instant::now();
    crate::ai::MODELS
        .with(&g, true, None, |ai| {
            println!(
                "models loaded and warmed up in {:.1} s; GPU memory: {:?}",
                tl.elapsed().as_secs_f64(),
                amd_mem()
            );
            for (w, enc) in [(2656u32, false), (1328, false), (2656, true)] {
                let tex = g.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("follow"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: w / 2,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let v = tex.create_view(&Default::default());
                let p = ai.pano(&v);
                // the stream takes the pictures; alone, the steps take the newest
                let live = enc.then(|| {
                    let cx = Ctx::new(&g.device, &g.queue);
                    let h = crate::live::Hook {
                        rtmp: Some("rtmp://127.0.0.1:9/live/follow".into()),
                        ..Default::default()
                    };
                    let mut l = crate::live::Live::new(&g, &cx, &egui::Context::default(), Some(h));
                    l.tick(Some(feed.clone() as crate::live::Src));
                    l
                });
                let draw = |f: &mut Feed| {
                    if live.is_none() {
                        Source::tick(f, mono());
                    }
                    Source::draw(f, &v, [w, w / 2], true);
                };
                draw(&mut feed.lock().unwrap());
                let found = {
                    let _b = crate::BURN.lock();
                    (ai.detect(&p, &track::sphere(), 0.3).into_iter()).find(|d| track::alive(d.cls))
                };
                let s = found.map_or(
                    track::Subject {
                        dir: glam::Vec3::NEG_X,
                        size: glam::Vec2::new(20.0, 40.0),
                        cls: None,
                    },
                    track::Subject::from,
                );
                let mut tr = {
                    let _b = crate::BURN.lock();
                    track::Tracker::new(ai, &p, s)?
                };
                tr.fps = 30.0;
                ai.timing = true;
                ai.times = Default::default();
                let (mut dt, mut st, mut states) = (vec![], vec![], [0usize; 5]);
                let (k0, t0) = (feed.lock().unwrap().counts(), Instant::now());
                let mut mem = None;
                while t0.elapsed() < Duration::from_secs(10) {
                    c.tick();
                    let a = Instant::now();
                    draw(&mut feed.lock().unwrap());
                    let b = Instant::now();
                    let x = {
                        let _b = crate::BURN.lock();
                        tr.step(ai, &p)
                    };
                    st.push(b.elapsed().as_secs_f64() * 1e3);
                    dt.push((b - a).as_secs_f64() * 1e3);
                    states[x.state as usize] += 1;
                    if st.len() == 100 {
                        mem = amd_mem();
                    }
                }
                let (n, secs) = (st.len(), t0.elapsed().as_secs_f64());
                let k = feed.lock().unwrap().counts();
                let tm = ai.times;
                ai.timing = false;
                println!(
                    "equirect {w} × {}{}: subject {}; {n} steps in {secs:.1} s ({:.1} a second); draw ms median / \
                     p95 / max {}, step {}; per step crop {:.1} ms ({} passes), tracker {:.1} ms ({} runs), detector \
                     {:.1} ms ({} runs), re-ID {:.1} ms ({} runs); states (tracked, checked, missing, lost, found) \
                     {states:?}; preview pictures decoded {}, late {}; GPU memory while it runs: {mem:?}",
                    w / 2,
                    if enc { ", beside the 1080p30 stream" } else { "" },
                    match found {
                        Some(d) => format!("a {} found", track::CLASSES[d.cls as usize]),
                        None => "none found: a box ahead".into(),
                    },
                    n as f64 / secs,
                    pct(&mut dt),
                    pct(&mut st),
                    tm.crop.as_secs_f64() * 1e3 / n as f64,
                    tm.n[0],
                    tm.vit.as_secs_f64() * 1e3 / n as f64,
                    tm.n[1],
                    tm.det.as_secs_f64() * 1e3 / n as f64,
                    tm.n[2],
                    tm.reid.as_secs_f64() * 1e3 / n as f64,
                    tm.n[3],
                    k.dec - k0.dec,
                    k.late - k0.late,
                );
                drop(live);
            }
            // a person, on a recording's frames (decoded and stitched before each step, not timed)
            let f = PathBuf::from(std::env::var_os("X5_SAMPLES").unwrap()).join("v627.insv");
            let clip = effects::Clip::open(&f)?;
            let cx = Ctx::new(&g.device, &g.queue);
            let ks: Vec<usize> = (0..300.min(clip.times.len())).collect();
            let (mut tr, mut st, mut states, mut who) = (None, vec![], [0usize; 5], None);
            ai.times = Default::default();
            clip.frames(&g, &cx, 2656, false, &ks, |k| clip.pose(k, None), |tex, _| {
                let p = ai.pano(&tex.create_view(&Default::default()));
                let _b = crate::BURN.lock();
                match &mut tr {
                    None => {
                        let d = (ai.detect(&p, &track::sphere(), 0.3).into_iter())
                            .find(|d| d.cls == 0)
                            .ok_or("no person on the first frame")?;
                        who = Some(track::yaw_pitch(d.dir));
                        let mut t = track::Tracker::new(ai, &p, d.into())?;
                        t.fps = clip.meta.fps as f32;
                        tr = Some(t);
                        ai.timing = true;
                    }
                    Some(t) => {
                        let a = Instant::now();
                        let x = t.step(ai, &p);
                        st.push(a.elapsed().as_secs_f64() * 1e3);
                        states[x.state as usize] += 1;
                    }
                }
                Ok(())
            })?;
            let (n, tm) = (st.len(), ai.times);
            ai.timing = false;
            println!(
                "v627 at 2656 × 1328, a person at yaw / pitch {who:?}: {n} steps; step ms median / p95 / max {}; per \
                 step crop {:.1} ms ({} passes), tracker {:.1} ms ({} runs), detector {:.1} ms ({} runs), re-ID {:.1} \
                 ms ({} runs); states (tracked, checked, missing, lost, found) {states:?}",
                pct(&mut st),
                tm.crop.as_secs_f64() * 1e3 / n as f64,
                tm.n[0],
                tm.vit.as_secs_f64() * 1e3 / n as f64,
                tm.n[1],
                tm.det.as_secs_f64() * 1e3 / n as f64,
                tm.n[2],
                tm.reid.as_secs_f64() * 1e3 / n as f64,
                tm.n[3],
            );
            Ok(())
        })
        .unwrap();
}

/// The menus' shutter press (`menu::Cmd::Shutter`): it presses only when the shutter is usable and still does what the
/// item showed, so a Stop Recording seen before the recording ended by itself starts no new one; the shutter's face
/// follows its words (a photo, a mode's start or stop, the self-timer's cancel, none in a live mode); the shutter drawn
/// takes the press it asked for by that rule (`Capture::menu_hit`), once; a press no shutter took (not drawn) comes
/// back from `drop_press` once, and the next pass has none.
#[test]
fn menu_press() {
    use crate::menu::{Run, Shutter};
    use pb::{LapseMode as L, RecordMode as R, take_photo::Kind as P};
    let (photo, start, stop) = (
        Shutter::Photo.code(),
        Shutter::Start(Run::Rec).code(),
        Shutter::Stop(Run::Rec).code(),
    );
    assert!(super::menu_press(photo, photo, true));
    assert!(!super::menu_press(photo, photo, false), "not usable");
    assert!(
        !super::menu_press(photo, start, true),
        "Photo against Start"
    );
    assert!(
        !super::menu_press(stop, start, true),
        "the recording ended by itself"
    );
    assert!(super::menu_press(stop, stop, true));
    let cancel = Shutter::Cancel.code();
    assert!(super::menu_press(cancel, cancel, true));
    assert!(
        !super::menu_press(cancel, photo, true),
        "the self-timer ran out"
    );
    assert!(!super::menu_press(0, 0, true), "the placeholder");
    let f = |s, run, timer| super::face(s, run, timer);
    assert_eq!(
        f(Shot::Photo(P::Single), false, false),
        Some(Shutter::Photo)
    );
    assert_eq!(
        f(Shot::Photo(P::Single), false, true),
        Some(Shutter::Cancel)
    );
    assert_eq!(
        f(Shot::Rec(R::Normal), false, false),
        Some(Shutter::Start(Run::Rec))
    );
    assert_eq!(
        f(Shot::Rec(R::Normal), true, false),
        Some(Shutter::Stop(Run::Rec))
    );
    assert_eq!(
        f(Shot::Lapse(L::Video), true, false),
        Some(Shutter::Stop(Run::Lapse))
    );
    assert_eq!(
        f(Shot::Lapse(L::Interval), false, false),
        Some(Shutter::Start(Run::Interval))
    );
    assert_eq!(
        f(Shot::Lapse(L::Starlapse), false, false),
        Some(Shutter::Start(Run::Star))
    );
    assert_eq!(f(Shot::None, false, false), None);
    for c in 0..16 {
        if let Some(s) = Shutter::of(c) {
            assert_eq!(s.code(), c);
        }
    }
    assert_eq!((Shutter::of(0), Shutter::of(3)), (None, None));
    let g = Arc::new(Gpu::new().unwrap());
    let cx = Ctx::new(&g.device, &g.queue);
    let mut c = Capture::new(&g, &cx, &egui::Context::default(), Taps::default(), None);
    assert_eq!(c.drop_press(), None);
    c.menu_shutter(stop);
    assert_eq!(
        c.drop_press(),
        Some(stop),
        "not drawn: dropped at the pass's end"
    );
    assert_eq!(c.drop_press(), None, "the next pass has none");
    // the shutter drawn: Stop Recording seen, the recording ended by itself since
    c.menu_shutter(stop);
    assert!(
        !c.menu_hit(start, true),
        "the shutter drawn: ended by itself"
    );
    assert_eq!(c.drop_press(), None, "taken, though not pressed");
    c.menu_shutter(photo);
    assert!(!c.menu_hit(photo, false), "the shutter drawn: not usable");
    c.menu_shutter(photo);
    assert!(c.menu_hit(photo, true), "the shutter drawn: pressed");
    assert!(!c.menu_hit(photo, true), "pressed once");
    assert!(!c.marking(), "no session");
}

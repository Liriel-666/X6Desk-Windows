use super::*;
use crate::{
    live::{Hook, Live, Pick, live_line},
    webcam::{Input, Webcam},
};
use child::Only;
use std::{path::PathBuf, sync::mpsc};
use track::State::*;

fn samples() -> Option<PathBuf> {
    crate::ai::tests::samples()
}

fn out(name: &str) -> PathBuf {
    let d = std::env::var_os("X5_FIXTURES")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join(format!("x5desk-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A directory of the test's, removed with what it holds when dropped.
struct Rm(PathBuf);

impl Drop for Rm {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn smp(raw: Vec3, score: f32) -> Sample {
    Sample {
        raw,
        dir: raw,
        size: glam::Vec2::new(10.0, 30.0),
        score,
        state: if score > 0.0 { Tracked } else { Miss },
    }
}

/// The causal smoothing: a subject standing still is where it stands; a step to another direction is followed within
/// the window (3 σ) and halfway after about σ / 2; a subject walking evenly is followed σ·√(2/π) behind, as a
/// half Gaussian lags; missing samples hold the direction; nothing before the first sample.
#[test]
fn smooth() {
    let ms = |t: f64| (t * 1e9) as u64;
    let (a, b) = (track::dir(0.0, 0.0), track::dir(40.0, 0.0));
    let mut s = Smooth::default();
    assert_eq!(s.push(ms(1.0), &smp(a, 0.0)), None);
    for k in 0..30 {
        let d = s.push(ms(1.0 + k as f64 / 30.0), &smp(a, 0.9)).unwrap();
        assert!(d.angle_between(a) < 1e-4);
    }
    // the step at 2 s
    let mut at = vec![];
    for k in 0..30 {
        let t = 2.0 + k as f64 / 30.0;
        at.push((t, track::yaw_pitch(s.push(ms(t), &smp(b, 0.9)).unwrap())[0]));
    }
    let half = at.iter().find(|x| x.1 >= 20.0).unwrap().0 - 2.0;
    assert!((0.07..0.2).contains(&half), "halfway after {half} s");
    assert!(at.windows(2).all(|w| w[1].1 >= w[0].1));
    let full = at.iter().find(|x| x.1 >= 39.99).unwrap().0 - 2.0;
    assert!(full <= 3.0 * ai::SIGMA + 0.034, "there after {full} s");
    // missing: it holds
    let d = s.push(ms(3.1), &smp(a, 0.0)).unwrap();
    assert!(d.angle_between(b) < 1e-4);
    // walking at 20°/s: behind by about 20 · 0.2°
    let mut s = Smooth::default();
    let mut lag = 0.0;
    for k in 0..90 {
        let (t, y) = (k as f64 / 30.0, 20.0 * k as f32 / 30.0);
        let d = s.push(ms(t), &smp(track::dir(y, 0.0), 0.8)).unwrap();
        lag = y - track::yaw_pitch(d)[0];
    }
    let want = 20.0 * ai::SIGMA as f32 * (2.0 / std::f32::consts::PI).sqrt();
    assert!((lag - want).abs() < 0.3, "lag {lag}°, {want}° wanted");
    println!(
        "smooth: halfway to a 40° step after {:.0} ms, there after {:.0} ms; 20°/s followed {lag:.2}° behind",
        half * 1e3,
        full * 1e3
    );
}

/// The card's line on a live source in each state: no source, Webcam Mode's flat picture, nobody picked, finding
/// the people, their count, picking, the models held by another job (waiting, for what), following, not following,
/// lost, a failed follower.
#[test]
fn card() {
    let f = |x: Fs| live_line(Some(&x), true, false);
    assert_eq!(
        live_line(None, false, false),
        "Start the live source to follow someone in it."
    );
    assert!(live_line(None, true, true).contains("is flat"));
    assert!(
        live_line(None, true, false).starts_with("Pick someone, then click them on the preview")
    );
    let arm = Fs {
        arm: true,
        follow: true,
        ..Default::default()
    };
    // the models' note is the process's: another test may be loading them meanwhile
    if MODELS.note().is_empty() {
        assert_eq!(f(arm.clone()), "Finding people and animals…");
        let found = Fs {
            dets: Some(vec![]),
            ..arm.clone()
        };
        assert_eq!(
            f(found),
            "Click someone on the preview (0 people and animals found)"
        );
        let pick = Fs {
            at: Some(Vec3::X),
            ..arm.clone()
        };
        assert_eq!(f(pick), "Picking…");
    }
    let wait = Fs {
        wait: true,
        ..arm.clone()
    };
    assert!(f(wait).starts_with("Finding people: "));
    let on = Fs {
        smp: Some(smp(Vec3::X, 0.9)),
        follow: true,
        ..Default::default()
    };
    if MODELS.note().is_empty() {
        assert_eq!(
            f(on.clone()),
            "Following: the view turns with them, so they stay in frame."
        );
        let off = Fs {
            follow: false,
            ..on.clone()
        };
        assert!(f(off).starts_with("Not following"));
        let mut l = on.clone();
        l.smp.as_mut().unwrap().state = Lost;
        assert!(f(l).starts_with("Lost them"));
    }
    assert_eq!(
        f(Fs {
            wait: true,
            ..on.clone()
        }),
        crate::ai::St::Wait.line("Following")
    );
    assert!(
        f(Fs {
            over: true,
            note: Some("Following failed: x".into()),
            ..on
        })
        .starts_with("Pick someone")
    );
}

/// The subject's box on the preview: in its state's look at full strength while the follower steps; dimmed (`DIM`)
/// while it waits for the models, where it was last seen, until it steps again (the wait cleared).
#[test]
fn dim() {
    use crate::theme::{SCRIM, SECOND};
    let ctx = egui::Context::default();
    let r = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
    let f = Follow {
        sh: Arc::new(Sh {
            stop: AtomicBool::new(false),
            fs: Mutex::new(Fs {
                smp: Some(smp(track::dir(0.0, 0.0), 0.9)),
                ..Default::default()
            }),
            n: Mutex::default(),
        }),
        src: Weak::<Mutex<Fake>>::new(),
    };
    // the strokes' alphas drawn, each once, lowest first
    let alphas = |wait| {
        f.fs().wait = wait;
        let mut b = None;
        let mut o = ctx.run_ui(Default::default(), |ui| {
            b = f.boxes(ui.painter(), r, &stitch::View::default())
        });
        o.textures_delta.clear();
        assert!(
            b.is_some_and(|(x, s)| x.is_positive() && s == Tracked),
            "{b:?}"
        );
        let mut a: Vec<u8> = (o.shapes.iter())
            .filter_map(|s| match &s.shape {
                egui::Shape::Path(p) => match p.stroke.color {
                    egui::epaint::ColorMode::Solid(c) => Some(c.a()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        a.sort();
        a.dedup();
        a
    };
    // the halo and the line
    let full = alphas(false);
    assert_eq!(full, [SCRIM.a(), SECOND.a()]);
    let dim = alphas(true);
    assert!(
        dim.len() == 2
            && dim
                .iter()
                .zip(&full)
                .all(|(d, f)| (*d as f32 - *f as f32 * DIM).abs() <= 1.0),
        "{dim:?}"
    );
    assert_eq!(alphas(false), full);
}

/// A live source of one grey picture: its number rises with each tick once it is `on`; `gone` leaves nothing to
/// follow (a failed stream, the camera gone).
struct Fake {
    g: Arc<Gpu>,
    n: u64,
    on: bool,
    gone: bool,
    view: stitch::View,
}

fn fake(g: &Arc<Gpu>, on: bool) -> Arc<Mutex<Fake>> {
    Arc::new(Mutex::new(Fake {
        g: g.clone(),
        n: 0,
        on,
        gone: false,
        view: stitch::View::default(),
    }))
}

impl Source for Fake {
    fn name(&self) -> &str {
        "fake"
    }

    fn tick(&mut self, _: u64) {
        self.n += self.on as u64;
    }

    fn ready(&self) -> bool {
        self.on
    }

    fn draw(&mut self, t: &wgpu::TextureView, _: [u32; 2], _: bool) {
        let mut e = self.g.device.create_command_encoder(&Default::default());
        e.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: t,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.3,
                        g: 0.3,
                        b: 0.3,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        self.g.queue.submit([e.finish()]);
    }

    fn asc(&mut self) -> Option<&[u8]> {
        None
    }

    fn audio(&mut self, _: &mut dyn FnMut(Option<u64>, &[u8])) {}

    fn aim(&mut self) -> Option<(&mut stitch::View, u64, [u32; 2])> {
        (!self.gone).then_some((&mut self.view, self.n, [256, 128]))
    }
}

/// Waits up to `secs` for `f`, ticking `src` every 10 ms as the output clock would.
fn until(src: &Src, secs: f64, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed().as_secs_f64() < secs, "timed out");
        src.lock().unwrap().tick(mono());
        thread::sleep(Duration::from_millis(10));
    }
}

/// The follower's thread ended: nothing holds its state any more.
fn ended(w: &Weak<Sh>) -> bool {
    let t = Instant::now();
    while w.strong_count() > 0 {
        if t.elapsed() > Duration::from_secs(2) {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

/// Following stops on each of its causes, its thread ending within a moment and the models never taken (no picture
/// to step): the source stopping (its last reference gone: the preview stopped, the camera gone, which ends the
/// preview's session); Webcam Mode's stream failing (nothing to follow); another source (the Stream place's pick
/// changed, the preview started again); Stop.
#[test]
fn stops() {
    let g = Arc::new(Gpu::new().unwrap());
    let ctx = egui::Context::default();
    // the source stopped
    let s = fake(&g, false);
    let f = Follow::start(&g, &ctx, &(s.clone() as Src), false);
    let w = Arc::downgrade(&f.sh);
    drop(s);
    let t = Instant::now();
    while !f.fs().over {
        assert!(t.elapsed() < Duration::from_secs(2), "source stopped");
        thread::sleep(Duration::from_millis(5));
    }
    assert!(f.fs().note.is_none());
    drop(f);
    assert!(ended(&w), "source stopped");
    // the stream failed
    let s = fake(&g, false);
    let f = Follow::start(&g, &ctx, &(s.clone() as Src), false);
    s.lock().unwrap().gone = true;
    until(&(s.clone() as Src), 2.0, || f.fs().over);
    // another source, then Stop, in the Stream place
    let cx = stitch::Ctx::new(&g.device, &g.queue);
    let mut l = Live::new(&g, &cx, &ctx, Some(Hook::default()));
    l.pick = Pick::Preview;
    let (a, b) = (fake(&g, false), fake(&g, false));
    l.fol = Some(Follow::start(&g, &ctx, &(a.clone() as Src), false));
    let w = Arc::downgrade(&l.fol.as_ref().unwrap().sh);
    l.tick(Some(a.clone() as Src));
    assert!(l.fol.is_some(), "the same source");
    l.tick(Some(b.clone() as Src));
    assert!(l.fol.is_none() && ended(&w), "another source");
    l.fol = Some(Follow::start(&g, &ctx, &(a.clone() as Src), false));
    let w = Arc::downgrade(&l.fol.as_ref().unwrap().sh);
    l.tick(None);
    assert!(l.fol.is_none() && ended(&w), "no source");
    l.live = true;
    l.fol = Some(Follow::start(&g, &ctx, &(a.clone() as Src), false));
    let w = Arc::downgrade(&l.fol.as_ref().unwrap().sh);
    l.stop();
    assert!(!l.live && l.fol.is_none() && ended(&w), "Stop");
}

/// The models held by another job (as an export's privacy pass holds them): the follower waits, says so, steps no
/// picture; once they are free it goes on (the people found on the grey picture: nobody).
#[test]
fn waiting() {
    // the models stay on one device meanwhile: a follower keeps its tracker from step to step
    let (_one, g, _) = crate::ai::tests::gpu();
    let ctx = egui::Context::default();
    let (go, held) = (mpsc::channel::<()>(), mpsc::channel());
    let g2 = g.clone();
    let job = thread::spawn(move || {
        MODELS.with(&g2, false, None, |_| {
            held.0.send(()).unwrap();
            let _ = go.1.recv();
            Ok(())
        })
    });
    held.1.recv().unwrap();
    let s = fake(&g, true) as Src;
    let f = Follow::start(&g, &ctx, &s, false);
    until(&s, 10.0, || f.fs().wait);
    assert!(f.fs().dets.is_none() && f.stats().waits > 0);
    assert!(live_line(Some(&f.fs()), true, false).starts_with("Finding people: "));
    go.0.send(()).unwrap();
    job.join().unwrap().unwrap();
    // the warm-up of the first use takes up to 40 s
    until(&s, 180.0, || f.fs().dets.is_some());
    let x = f.fs().clone();
    assert!(!x.wait && x.dets.unwrap().is_empty() && !x.over);
}

/// `n` frames of `$X5_SAMPLES/v627.insv` (people walking on a square at night) from frame `k0`, stitched to 2880 × 1440
/// equirects, as a Webcam Mode capture in `d` that plays them there and back: it loops without a jump.
fn capture(g: &Arc<Gpu>, s: &std::path::Path, d: &std::path::Path, k0: usize, n: usize) -> PathBuf {
    let c = effects::Clip::open(&s.join("v627.insv")).unwrap();
    let cx = stitch::Ctx::new(&g.device, &g.queue);
    let ks: Vec<usize> = (k0..k0 + n).collect();
    let mut js = vec![];
    c.frames(
        g,
        &cx,
        2880,
        false,
        &ks,
        |k| c.pose(k, None),
        |t, _| {
            let px = stitch::read_texture(&g.device, &g.queue, t);
            js.push(media::jpeg::encode(&px, 2880, 1440, 80, None)?);
            Ok(())
        },
    )
    .unwrap();
    let f = d.join("v627.mjpg");
    let b: Vec<u8> = (js.iter().chain(js.iter().rev().skip(1)))
        .flatten()
        .copied()
        .collect();
    std::fs::write(&f, b).unwrap();
    f
}

/// The pick on a live picture: Webcam Mode replaying v627 frames, the follower armed finds its people; a click's
/// direction on the most confident one picks them on the picture of the moment, which ends the arming; then each
/// picture is stepped, the subject stays tracked and the source's view turns onto them (within a few degrees: the
/// smoothing lags); with the switch off the view stays where it is while the subject is still tracked.
#[test]
fn pick() {
    let Some(sd) = samples() else { return };
    let (_one, g, cx) = crate::ai::tests::gpu();
    let d = Rm(out("follow-pick"));
    let f = capture(&g, &sd, &d.0, 0, 90);
    let w = Arc::new(Mutex::new(Webcam::new(
        &g,
        &cx,
        Input::File(f),
        true,
        || {},
    )));
    let s = w.clone() as Src;
    let f = Follow::start(&g, &egui::Context::default(), &s, false);
    let mut ds = vec![];
    until(&s, 180.0, || {
        ds = f.fs().dets.clone().unwrap_or_default();
        !ds.is_empty()
    });
    let p = (ds.iter().filter(|d| d.cls == 0))
        .max_by(|a, b| a.score.total_cmp(&b.score))
        .copied()
        .expect("a person");
    println!(
        "pick: {} people and animals found; the most confident person at yaw / pitch {:?}, {:?}°",
        ds.len(),
        track::yaw_pitch(p.dir),
        p.size
    );
    f.fs().at = Some(p.dir);
    // the samples as they come (polled: most of them), the steps they are, when they came (a step may take several
    // pictures: in the suite the models are often held by others)
    let mut seen: Vec<(u64, Vec3, track::State, Instant)> = vec![];
    let mut keep = |x: &Fs| {
        if let Some(m) = x.smp
            && seen.last().is_none_or(|l| l.0 != x.steps)
        {
            seen.push((x.steps, m.raw, m.state, Instant::now()));
        }
    };
    // in the suite other tests hold the models for whole passes meanwhile: the follower waits, and by the time it
    // picks the person may have walked off the click; then clicked again on the newest boxes, as one would
    let (mut tries, mut at) = (0, p.dir);
    until(&s, 300.0, || {
        let mut x = f.fs();
        if x.note.take().is_some() {
            tries += 1;
            assert!(tries < 5, "picked nobody {tries} times");
            if let Some(d) = (x.dets.iter().flatten())
                .filter(|d| d.cls == 0)
                .min_by(|a, b| a.dir.angle_between(at).total_cmp(&b.dir.angle_between(at)))
            {
                (at, x.at) = (d.dir, Some(d.dir));
            }
        }
        keep(&x);
        x.steps >= 60
    });
    // no picture taken meanwhile: the last step's view set
    thread::sleep(Duration::from_millis(200));
    let x = f.fs().clone();
    keep(&x);
    let v = w.lock().unwrap().view;
    assert!(!x.arm && x.at.is_none() && x.dets.is_none() && x.follow);
    // the person clicked, on a picture at most a few frames newer than the one they were found on (or the one nearest
    // the box clicked, within its size)
    let a = |u: Vec3, v: Vec3| u.angle_between(v).to_degrees();
    let (k, d, ..) = seen[0];
    let first = a(d, at);
    assert!(
        first < p.size.max_element().max(10.0) + 3.0 * (k - 1) as f32,
        "{first:.1}° off at step {k}"
    );
    // followed, without a jump while the tracker is sure of them (one found again after a loss may be elsewhere; a
    // person close by crosses at up to some 80°/s, one taken for another moves the box tens of degrees in a frame).
    // Only when the follower had the pictures to itself: in the suite other tests hold the models and the GPU, pictures
    // go unstepped, and the tracker may lose its subject (the tracker's doing, not the follower's)
    let st = f.stats();
    let calm = st.waits == 0 && 10 * st.skip <= x.steps;
    let sure = |s: track::State| matches!(s, Tracked | Checked);
    let held = seen.iter().filter(|s| sure(s.2) || s.2 == Found).count();
    let jump = (seen.windows(2))
        .filter(|w| sure(w[0].2) && sure(w[1].2) && w[1].0 - w[0].0 <= 3)
        .map(|w| a(w[0].1, w[1].1) / (w[1].3 - w[0].3).as_secs_f32().max(1.0 / 30.0))
        .fold(0.0, f32::max);
    if calm {
        assert!(
            2 * held >= seen.len(),
            "followed {held} of {} samples",
            seen.len()
        );
        assert!(jump < 120.0, "{jump:.0}°/s while sure");
    }
    // the view: the subject's direction smoothed over the window (3 σ, 23 steps), within the cone of the window's
    // samples around where it is now (and a little more for the samples the poll missed). The window ends at the last
    // sample with weight: missing and lost ones weigh nothing and repeat the last box, so the view holds where the
    // smoothing had it, which a gap of over 3 σ before the loss (the models held elsewhere) leaves behind that box
    let d = seen.last().unwrap().1;
    let k = (seen.iter().rev())
        .find(|s| sure(s.2) || s.2 == Found)
        .map_or(seen.last().unwrap().0, |s| s.0);
    let cone = (seen.iter())
        .filter(|s| s.0 + 23 > k)
        .map(|s| a(s.1, d))
        .fold(0.0, f32::max);
    let off = a(track::dir(v.yaw, v.pitch), d);
    assert!(
        off <= cone + 2.0,
        "the view {off:.1}° off the subject ({cone:.1}° in the window)"
    );
    // the switch off: tracked on, the view stays
    f.fs().follow = false;
    let n = f.fs().steps;
    until(&s, 300.0, || f.fs().steps >= n + 30);
    let v2 = w.lock().unwrap().view;
    assert_eq!((v2.yaw, v2.pitch), (v.yaw, v.pitch));
    let n = f.stats();
    println!(
        "pick: {first:.1}° off the click ({tries} clicks again), {}followed {} steps ({held} of {} samples sure or found again; the subject \
         {:.1}° from the click, at most {jump:.0}°/s while sure), the view {off:.1}° off the subject ({cone:.1}° \
         in the window); step ms (p50, p99, max) {:?}, picture to view {:?}; {} pictures not stepped",
        if calm {
            ""
        } else {
            "with others holding the models or the GPU: "
        },
        f.fs().steps,
        seen.len(),
        a(d, at),
        n.step.pct(),
        n.lat.pct(),
        n.skip
    );
}

/// A measurement (ignored): the live outputs (RTMP 1920 × 1080 30 fps to a local `ffmpeg -listen`, test tool) on Webcam
/// Mode replaying 300 frames of v627 there and back, and on the replayed live preview when `X5_LIVE` is set (a
/// recording with people in it, e.g. one made of v627's lenses): 30 s without following, then, once the follower
/// follows the most confident person found, 30 s with it. Per stretch the output clock's frames made, those more than
/// a frame late and the latest, its ticks missed, the encoder's drops (frames left out with its input full) and the
/// network's; following's steps, step ms, picture to view set ms, pictures not stepped; the GPU memory amdgpu counts
/// (VRAM, GTT MiB) before the follower and while it follows. Prints only.
#[test]
#[ignore = "a measurement: following on the live outputs"]
fn cost() {
    let Some(sd) = samples() else { return };
    let g = Arc::new(Gpu::new().unwrap());
    let cx = stitch::Ctx::new(&g.device, &g.queue);
    let d = Rm(out("follow-cost"));
    let f = capture(&g, &sd, &d.0, 0, 300);
    let w = Arc::new(Mutex::new(Webcam::new(
        &g,
        &cx,
        Input::File(f),
        true,
        || {},
    )));
    measure("Webcam Mode, 2880 × 1440", &g, w, None);
    if let Some(r) = crate::capture::tests::recording() {
        let (g, _w, mut c) = crate::capture::tests::rig(&r, true);
        crate::capture::tests::until(&mut c, 40.0, |c| {
            (c.feed.as_ref()).is_some_and(|f| f.lock().unwrap().ready())
        });
        let s = c.feed.clone().unwrap();
        measure("the live preview, 2656 × 1328", &g, s, Some(c));
    }
}

/// A test tool under `timeout`: ended (SIGTERM, which `timeout` hands on) and reaped when dropped.
struct Ff(std::process::Child);

impl Drop for Ff {
    fn drop(&mut self) {
        // SAFETY: a signal to our own child, not reaped yet
        #[cfg(unix)]
        unsafe {
            libc::kill(self.0.id() as i32, libc::SIGTERM)
        };
        #[cfg(not(unix))]
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `cost`'s measurement on source `s` (on `g`; `cap`: the Capture screen that runs it, ticked).
fn measure(name: &str, g: &Arc<Gpu>, s: Src, mut cap: Option<crate::capture::Capture>) {
    let port = 20000 + (std::process::id() % 20000) as u16;
    let url = format!("rtmp://127.0.0.1:{port}/live/test");
    // killed and reaped when dropped, also when the test fails: it would hold the GPU lock's descriptor on (a listener
    // left by a failed run held it for an hour); 5 minutes at most anyway
    let _ff = Ff(std::process::Command::new("timeout")
        .stdio_only()
        .args([
            "300",
            "ffmpeg",
            "-hide_banner",
            "-loglevel",
            "error",
            "-listen",
            "1",
            "-i",
            &url,
        ])
        .args(["-c", "copy", "-f", "null", "-"])
        .spawn()
        .unwrap());
    thread::sleep(Duration::from_millis(500));
    let h = Hook {
        rtmp: Some(url),
        ..Default::default()
    };
    let (ctx, cx) = (
        egui::Context::default(),
        stitch::Ctx::new(&g.device, &g.queue),
    );
    // the stream starts once the source has a picture: the first one taken as an output's tick takes them
    until(&s, 10.0, || s.lock().unwrap().ready());
    let mut l = Live::new(g, &cx, &ctx, Some(h));
    l.tick(Some(s.clone()));
    let mut wait = |secs: f64, f: &mut dyn FnMut() -> bool| {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed().as_secs_f64() < secs, "timed out");
            if let Some(c) = cap.as_mut() {
                c.tick();
            }
            thread::sleep(Duration::from_millis(10));
        }
    };
    let sh = l.sh.clone();
    let snap = || {
        let st = sh.lock().unwrap().st.clone();
        let r = st
            .rtmp
            .as_ref()
            .map_or((0, 0, 0), |r| (r.f, r.skip, r.st.drop[0]));
        (st.made, st.missed, r)
    };
    wait(30.0, &mut || snap().2.0 > 30);
    let stretch = |what: &str, wait: &mut dyn FnMut(f64, &mut dyn FnMut() -> bool)| {
        let (m0, x0, r0) = snap();
        let t = Instant::now();
        wait(40.0, &mut || t.elapsed() >= Duration::from_secs(30));
        let (m1, x1, r1) = snap();
        println!(
            "{name}, {what}: 30 s: {} frames made, {} more than a frame late (latest ever {:.1} ms), {} ticks missed; \
             RTMP {} frames encoded, {} left out (encoder input full), {} dropped by the network",
            m1.0 - m0.0,
            m1.1 - m0.1,
            m1.2 as f64 / 1e6,
            x1 - x0,
            r1.0 - r0.0,
            r1.1 - r0.1,
            r1.2 - r0.2
        );
    };
    stretch("not following", &mut wait);
    let m0 = crate::capture::tests::amd_mem();
    let f = Follow::start(g, &ctx, &s, false);
    let t0 = Instant::now();
    wait(180.0, &mut || {
        let mut x = f.fs();
        let best = (x.dets.iter().flatten())
            .filter(|d| d.cls == 0)
            .max_by(|a, b| a.score.total_cmp(&b.score))
            .map(|d| d.dir);
        if x.arm && x.at.is_none() && best.is_some() {
            x.at = best;
        }
        x.steps >= 30
    });
    println!(
        "{name}: following after {:.1} s (the models loaded and warmed up); GPU memory (VRAM, GTT MiB) before {m0:?}, \
         now {:?}",
        t0.elapsed().as_secs_f64(),
        crate::capture::tests::amd_mem()
    );
    let n0 = f.stats();
    stretch("following", &mut wait);
    let (x, n) = (f.fs().clone(), f.stats());
    println!(
        "{name}, following: {} steps in all, {} in the 30 s; step ms (p50, p99, max) {:?}; picture to view set ms \
         {:?}; {} pictures not stepped, {} waits for the models; the subject {:?}; GPU memory {:?}",
        x.steps,
        n.step.n - n0.step.n,
        n.step.pct(),
        n.lat.pct(),
        n.skip,
        n.waits,
        x.smp.map(|s| (s.state, track::yaw_pitch(s.raw))),
        crate::capture::tests::amd_mem()
    );
    drop((f, l));
}

//! Footage tests on `X5_SAMPLES` (skip when unset); outputs (PNG frames, reframed videos, CSV tracks) go to
//! `X5_FIXTURES` (default: the system temp dir). ffmpeg is a test tool here only: it decodes the lens streams to NV12
//! and encodes the PNGs and videos. The lenses are stitched by crate stitch with crate stab's direction-locked poses,
//! so the equirect is level and its heading fixed: what moves in it is the subjects (and parallax). Run with
//! `--release`.
// wgpu's types nest deeper than 128 when checked for Send / Sync (rust-lang/rust#159228)
#![recursion_limit = "256"]

use glam::{Quat, Vec2, Vec3};
use media::insv::{self, Meta, Trailer};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, MutexGuard, OnceLock},
    time::Instant,
};
use stitch::{Calib, Ctx, Frame, Pose, Preview, Src, Stitcher, View};
use track::{
    Ai, Blur, Cam, Emb, Framer, Gallery, Hide, LOW, Region, Sample, Scorer, Seen, Sig, State,
    Subject, Tracker, VEHICLES, face_tiles, iou, plate_crops, sim, sphere, yaw_pitch,
};

/// Lens texture side the streams are scaled to, equirect for the networks, output view.
const S: u32 = 1920;
const EW: u32 = 3072;
const EH: u32 = 1536;
const VW: u32 = 1280;
const VH: u32 = 720;

struct Gpu {
    inst: wgpu::Instance,
    ad: wgpu::Adapter,
    dev: wgpu::Device,
    q: wgpu::Queue,
    /// `hwaccel`'s ffmpeg arguments.
    hw: Vec<String>,
}

/// A device opened like `video::Gpu` (every adapter feature: burn needs them, NV12 among them; the experimental
/// ones), one per test binary; the lock keeps GPU tests (and their timings) apart.
fn gpu() -> MutexGuard<'static, Gpu> {
    static G: OnceLock<Mutex<Gpu>> = OnceLock::new();
    G.get_or_init(|| {
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let ad = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .expect("adapter");
        let (dev, q) = pollster::block_on(
            ad.request_device(&wgpu::DeviceDescriptor {
                required_features: ad
                    .features()
                    .difference(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS),
                required_limits: ad.limits(),
                // SAFETY: cubecl may run passthrough shaders on this device, as on its own
                experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
                ..Default::default()
            }),
        )
        .expect("device");
        let i = ad.get_info();
        let hw = hwaccel(&i);
        eprintln!("GPU: {}, ffmpeg {hw:?}", i.name);
        Mutex::new(Gpu {
            inst,
            ad,
            dev,
            q,
            hw,
        })
    })
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}

/// Skips a test that loads Core ML in this process unless `CFFIXED_USER_HOME` is set: Core ML's ANE cache follows it,
/// not HOME, so it would land in the real `~/Library/Caches`.
fn no_cf_home() -> bool {
    let unset = cfg!(target_os = "macos") && std::env::var_os("CFFIXED_USER_HOME").is_none();
    if unset {
        eprintln!("CFFIXED_USER_HOME unset (Core ML's cache would go to the real home): skipped");
    }
    unset
}

fn samples() -> Option<PathBuf> {
    let d = std::env::var_os("X5_SAMPLES").map(PathBuf::from);
    if d.is_none() {
        eprintln!("X5_SAMPLES unset: skipped");
    }
    d
}

/// A `<clip>_track.csv` of `subject` (a reference track checked by eye): per frame direction, score (0: the subject
/// unseen), box height (degrees).
fn reference(p: &str) -> Vec<(Vec3, f32, f32)> {
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .skip(1)
        .map(|l| {
            let v: Vec<&str> = l.split(',').collect();
            let f = |i: usize| v[i].parse::<f32>().unwrap();
            (track::dir(f(3), f(4)), f(2), f(8))
        })
        .collect()
}

fn fixtures() -> PathBuf {
    let d = std::env::var_os("X5_FIXTURES")
        .map_or_else(|| std::env::temp_dir().join("x5-track"), PathBuf::from);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Clip {
    path: PathBuf,
    m: Meta,
    cal: Calib,
    fr: Frame,
    n: usize,
    fps: f32,
    /// Per frame: direction lock (stab) and the X5's framing (panorama centre on lens 1).
    poses: Vec<Pose>,
    /// `X5_STAB=off`: the poses of an export with stabilisation off (the framing alone), whose horizon tilts with the
    /// camera's mount. The search still stitches level (`poses`, without their rolling-shutter term then, as the
    /// export's own privacy pass), and the plate tests turn regions and labels into this frame (`turn`).
    out: Option<Vec<Pose>>,
}

impl Clip {
    /// Region `r` of frame `k` of the search's equirect in the export's frame (`out`).
    fn turn(&self, k: usize, r: Region) -> Region {
        (self.out.as_ref()).map_or(r, |o| r.turn(o[k].q.inverse() * self.poses[k].q))
    }

    /// The median tilt of the export's horizon over frames `ks` (degrees, the IMU's; 0 without `out`).
    fn tilt(&self, ks: impl Iterator<Item = usize>) -> f64 {
        let Some(o) = &self.out else { return 0.0 };
        let up = |k: usize| o[k].q.inverse() * self.poses[k].q * Vec3::Z;
        let mut t: Vec<f64> =
            (ks.map(|k| up(k).angle_between(Vec3::Z).to_degrees() as f64)).collect();
        pct(&mut t).0
    }
}

fn clip(d: &Path, name: &'static str) -> Clip {
    let path = d.join(format!("{name}.insv"));
    let t = Trailer::open(&path).unwrap();
    let tr = stab::Track::new(&t.imu().unwrap(), stab::KP, stab::KI);
    let ex = t.frames(insv::EXPOSURE).unwrap();
    let fr = Pose::euler(0.0, 0.0, if t.meta.stream == 4 { 180.0 } else { 0.0 });
    let off = std::env::var("X5_STAB").is_ok_and(|v| v == "off");
    let poses = stab::poses(
        &tr,
        &ex,
        &stab::Opts::new(&t.meta, stab::Lock::Direction, 0.5),
    )
    .iter()
    .map(|p| Pose {
        q: p.q * fr.q,
        rs: [if off { Vec3::ZERO } else { p.rs }; 2],
    })
    .collect::<Vec<_>>();
    let n = media::mp4::Mp4::open(&path).unwrap().tracks[0]
        .samples
        .len()
        .min(poses.len());
    Clip {
        out: off.then(|| vec![fr; poses.len()]),
        cal: Calib::parse(&t.meta.calib).unwrap(),
        fr: Frame {
            w: S,
            h: S,
            crop: t.meta.crop,
            shift: t.meta.shift,
        },
        n,
        fps: t.meta.fps as f32,
        poses,
        m: t.meta,
        path,
    }
}

/// ffmpeg's hardware decoder on adapter `ad`: VideoToolbox on macOS; on Linux one whose frames are the software
/// decoder's, so that a test's results don't depend on the decode: NVDEC through CUDA on NVIDIA, whose Vulkan Video
/// decode (620.73, RTX 4090) now and then leaves a picture unfinished and still signals it done, mostly beside
/// host-to-device traffic, which FFmpeg's Vulkan decode doesn't catch (a run of corrupt frames up to the next key frame,
/// which the stitcher's colour fit carried to the end of the clip: other vehicles and plates from run to run); Vulkan
/// Video on that device elsewhere. The software decoder, with a note, where this ffmpeg can't open it.
fn hwaccel(ad: &wgpu::AdapterInfo) -> Vec<String> {
    let mut hw = match () {
        _ if cfg!(target_os = "macos") => vec!["videotoolbox".into()],
        _ if ad.vendor == 0x10de => vec!["cuda".into()],
        _ => vec!["vulkan".into(), "-hwaccel_device".into(), ad.name.clone()],
    };
    hw.insert(0, "-hwaccel".into());
    let ok = Command::new("ffmpeg")
        .args(["-v", "error"])
        .args(&hw)
        .args(["-f", "lavfi", "-i", "nullsrc"])
        .args(["-frames:v", "1", "-f", "null", "-"])
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("ffmpeg can't open {}: software decode", hw[1..].join(" "));
        hw.clear();
    }
    hw
}

/// Both lens streams as NV12 at S × S, frame by frame (two ffmpeg processes).
struct Dec {
    kids: Vec<Child>,
    buf: [Vec<u8>; 2],
}

impl Dec {
    fn new(g: &Gpu, c: &Clip, n: usize) -> Dec {
        Dec::sized(g, c, n, S)
    }

    /// At `ls` × `ls`.
    fn sized(g: &Gpu, c: &Clip, n: usize, ls: u32) -> Dec {
        // reversed dual track (#131 = 4): track 0 holds lens 1
        let tracks = if c.m.stream == 4 { [1, 0] } else { [0, 1] };
        let kids = tracks
            .map(|t| {
                Command::new("ffmpeg")
                    .args(["-v", "error"])
                    .args(&g.hw)
                    .arg("-i")
                    .arg(&c.path)
                    .args(["-map", &format!("0:v:{t}"), "-frames:v", &n.to_string()])
                    .args(["-vf", &format!("scale={ls}:{ls}"), "-f", "rawvideo"])
                    .args(["-pix_fmt", "nv12", "-"])
                    .stdout(Stdio::piped())
                    .spawn()
                    .expect("ffmpeg")
            })
            .into();
        let n = (ls * ls * 3 / 2) as usize;
        Dec {
            kids,
            buf: [vec![0; n], vec![0; n]],
        }
    }

    fn next(&mut self) -> bool {
        (0..2).all(|k| {
            let o = self.kids[k].stdout.as_mut().unwrap();
            o.read_exact(&mut self.buf[k]).is_ok()
        })
    }
}

impl Drop for Dec {
    fn drop(&mut self) {
        for k in &mut self.kids {
            let _ = k.kill();
            let _ = k.wait();
        }
    }
}

/// Lens textures, the equirect stitcher, a preview from the lenses into a VW × VH view. A lens is one NV12 texture,
/// written and sampled through its plane aspects as crate video decodes on Linux, or an R8 and an RG8 texture as on
/// macOS (Metal has no NV12 textures).
struct Rig {
    tex: [[(wgpu::Texture, wgpu::TextureAspect); 2]; 2],
    src: [Src; 2],
    st: Stitcher,
    pv: Preview,
    view: wgpu::Texture,
}

impl Rig {
    fn new(g: &Gpu, c: &Clip) -> Rig {
        Rig::sized(g, c, S, EW)
    }

    /// Lenses `ls` × `ls` (S in `new`), the equirect `ew` × `ew` / 2 (EW × EH).
    fn sized(g: &Gpu, c: &Clip, ls: u32, ew: u32) -> Rig {
        let fr = Frame {
            w: ls,
            h: ls,
            ..c.fr
        };
        let cx = Ctx::new(&g.dev, &g.q);
        let t = |w, h, format, usage| {
            g.dev.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        use wgpu::{TextureAspect as A, TextureFormat as F, TextureUsages as U};
        let tex = [0, 1].map(|_| match cfg!(target_os = "macos") {
            true => [(F::R8Unorm, 1), (F::Rg8Unorm, 2)].map(|(f, s)| {
                (
                    t(ls / s, ls / s, f, U::TEXTURE_BINDING | U::COPY_DST),
                    A::All,
                )
            }),
            false => {
                let nv = t(ls, ls, F::NV12, U::TEXTURE_BINDING | U::COPY_DST);
                [(nv.clone(), A::Plane0), (nv, A::Plane1)]
            }
        });
        let planes = |l: &[(wgpu::Texture, A); 2]| {
            l.each_ref().map(|(t, aspect)| {
                t.create_view(&wgpu::TextureViewDescriptor {
                    aspect: *aspect,
                    ..Default::default()
                })
            })
        };
        let blend = c.m.blend.unwrap_or(6.0);
        let o = stitch::Opts {
            blend,
            ..Default::default()
        };
        let rgba = wgpu::TextureFormat::Rgba8Unorm;
        Rig {
            src: [0, 1].map(|l| cx.rect(&planes(&tex[l]), [0, 0, ls, ls])),
            st: Stitcher::new(&cx, &c.cal, fr, ew, ew / 2, o).unwrap(),
            pv: Preview::new(&cx, &c.cal, fr, blend, Some(0.1), rgba),
            view: t(VW, VH, rgba, U::RENDER_ATTACHMENT | U::COPY_SRC),
            tex,
        }
    }

    fn upload(&self, g: &Gpu, nv: &[Vec<u8>; 2]) {
        let ls = self.tex[0][0].0.width();
        let n = (ls * ls) as usize;
        for (l, nv) in self.tex.iter().zip(nv) {
            for ((t, aspect), data, w, bpp) in
                [(&l[0], &nv[..n], ls, 1), (&l[1], &nv[n..], ls / 2, 2)]
            {
                g.q.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: t,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: *aspect,
                    },
                    data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * bpp),
                        rows_per_image: None,
                    },
                    wgpu::Extent3d {
                        width: w,
                        height: w,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
    }

    /// Stitches the uploaded lenses into the equirect for pose `p` (submitted).
    fn stitch(&self, g: &Gpu, p: &Pose) {
        self.st.pose(p);
        let mut enc = g.dev.create_command_encoder(&Default::default());
        self.st.encode(&mut enc, [&self.src[0], &self.src[1]]);
        g.q.submit([enc.finish()]);
    }

    /// The flat view `v` (16:9) for pose `p`, from the lenses, read back as RGBA8.
    fn view(&self, g: &Gpu, p: &Pose, v: &View) -> Vec<u8> {
        self.pv.pose(p);
        let mut enc = g.dev.create_command_encoder(&Default::default());
        self.pv.colour(&mut enc, [&self.src[0], &self.src[1]], false);
        let tv = self.view.create_view(&Default::default());
        self.pv
            .render(&mut enc, &tv, [VW, VH], v, [&self.src[0], &self.src[1]]);
        g.q.submit([enc.finish()]);
        stitch::read_texture(&g.dev, &g.q, &self.view)
    }
}

/// An ffmpeg process that encodes raw RGBA frames of w × h to `file` (H.264).
fn encoder(file: &Path, w: u32, h: u32, fps: f32) -> Child {
    Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .args(["-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"])
        .args([
            "-c:v", "libx264", "-preset", "medium", "-crf", "21", "-pix_fmt", "yuv420p",
        ])
        .arg(file)
        .stdin(Stdio::piped())
        .spawn()
        .expect("ffmpeg")
}

fn png(file: &Path, px: &[u8], w: u32, h: u32) {
    let mut e = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .args(["-s", &format!("{w}x{h}"), "-i", "-", "-frames:v", "1"])
        .arg(file)
        .stdin(Stdio::piped())
        .spawn()
        .expect("ffmpeg");
    e.stdin.as_mut().unwrap().write_all(px).unwrap();
    drop(e.stdin.take());
    assert!(e.wait().unwrap().success());
}

/// Draws the outline of box (centre, angular size) as seen by `pt` (direction -> pixel) into an RGBA image.
fn outline(
    px: &mut [u8],
    w: u32,
    h: u32,
    b: (Vec3, Vec2),
    col: [u8; 3],
    pt: impl Fn(Vec3) -> Option<Vec2>,
) {
    let t = (b.1 / 2.0).to_array().map(|a| a.to_radians().tan());
    let c = Cam::new(b.0, Vec3::Z, Vec2::new(t[0], t[1]));
    for i in 0..400 {
        let s = i as f32 / 100.0;
        let (e, f) = (s as usize, s.fract() * 2.0 - 1.0);
        let p = [
            Vec2::new(f, -1.0),
            Vec2::new(1.0, f),
            Vec2::new(-f, 1.0),
            Vec2::new(-1.0, -f),
        ][e];
        let Some(q) = pt(c.ray(p)) else { continue };
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (x, y) = (q.x as i64 + dx, q.y as i64 + dy);
            if x >= 0 && y >= 0 && x < w as i64 && y < h as i64 {
                px[(y as usize * w as usize + x as usize) * 4..][..3].copy_from_slice(&col);
            }
        }
    }
}

/// Equirect pixel of direction `d`.
fn epx(d: Vec3) -> Option<Vec2> {
    let t = (-d.y).atan2(d.x) / std::f32::consts::TAU;
    Some(Vec2::new(
        t.rem_euclid(1.0) * EW as f32,
        d.z.clamp(-1.0, 1.0).acos() / std::f32::consts::PI * (EH - 1) as f32,
    ))
}

/// The view pixel of direction `d` for view `v`.
fn vpx(v: &View) -> impl Fn(Vec3) -> Option<Vec2> {
    let c = Cam::view(v.yaw, v.pitch, v.roll, v.fov, VW as f32 / VH as f32);
    move |d| {
        c.px(d)
            .map(|p| (p + 1.0) / 2.0 * Vec2::new(VW as f32, VH as f32))
    }
}

/// Frames `ks` of `$X5_LOOK` (v606, v635, default v627) stitched, with the detections over `sphere()` drawn, as PNGs:
/// to pick subjects by eye and to see what the detector finds.
#[test]
fn look() {
    let Some(d) = samples() else { return };
    let name = match std::env::var("X5_LOOK").as_deref() {
        Ok("v606") => "v606",
        Ok("v635") => "v635",
        _ => "v627",
    };
    let ks: Vec<usize> = std::env::var("X5_LOOK_FRAMES")
        .map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect())
        .unwrap_or_else(|_| vec![0, 150, 300]);
    let g = gpu();
    let c = clip(&d, name);
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let (rig, mut dec) = (
        Rig::new(&g, &c),
        Dec::new(&g, &c, ks.iter().max().unwrap() + 1),
    );
    let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
    for k in 0.. {
        if !dec.next() || k > *ks.iter().max().unwrap() {
            break;
        }
        if !ks.contains(&k) {
            continue;
        }
        rig.upload(&g, &dec.buf);
        rig.stitch(&g, &c.poses[k]);
        let t = Instant::now();
        let dets = ai.detect(&pano, &sphere(), 0.3);
        eprintln!(
            "{name} frame {k}: {} detections in {:.0} ms",
            dets.len(),
            t.elapsed().as_secs_f64() * 1e3
        );
        let mut px = stitch::read_texture(&g.dev, &g.q, &rig.st.out);
        for x in &dets {
            let [y, p] = yaw_pitch(x.dir);
            eprintln!(
                "  {:>12} {:.2} yaw {y:7.1} pitch {p:6.1} size {:5.1} x {:5.1}",
                track::CLASSES[x.cls as usize],
                x.score,
                x.size.x,
                x.size.y
            );
            outline(&mut px, EW, EH, x.on(), [255, 40, 40], epx);
        }
        png(&fixtures().join(format!("{name}_{k}_det.png")), &px, EW, EH);
    }
}

/// Median, 95th percentile and maximum.
fn pct(v: &mut [f64]) -> (f64, f64, f64) {
    if v.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    (v[n / 2], v[(n * 95 / 100).min(n - 1)], v[n - 1])
}

/// Horizontal field of view (degrees, 16:9) in which a subject `h`° tall fills 45 % of the height.
fn fit(h: f32) -> f32 {
    let v = (h / 0.45).clamp(1.0, 170.0).to_radians() / 2.0;
    (2.0 * (v.tan() * VW as f32 / VH as f32).atan())
        .to_degrees()
        .clamp(40.0, 110.0)
}

/// Tracks one subject through a clip and frames the clip automatically, then renders both as 1280 × 720 videos
/// (with the track and the auto-framing path as CSV).
/// `X5_TRACK` = `clip:yaw:pitch` picks the subject as a user taps it, with `Ai::pick` on frame 0 (default
/// `v606:-71:-43`, the woman in the purple coat, close at the start, then left behind as the camera walks through the
/// gate). Per frame, the detector also looks at the tracker's area: how often its box
/// of the subject's class overlaps the tracker's (IoU > 0.5) measures agreement. Auto framing detects over
/// `sphere()` every 10 frames. `X5_BLANK` = `start:len` hands the tracker a black panorama for those
/// frames (the subject walks on unseen), to make it lose the subject and find it again by detection. With `X5_REF` (a
/// reference track of the subject, see `reid`) the tracker must keep the subject itself on half the frames, not just a
/// box: on someone else it keeps a box too.
#[test]
fn subject() {
    let Some(d) = samples() else { return };
    let arg = std::env::var("X5_TRACK").unwrap_or_else(|_| "v606:-71:-43".into());
    let a: Vec<&str> = arg.split(':').collect();
    let name = match a[0] {
        "v627" => "v627",
        "v635" => "v635",
        _ => "v606",
    };
    let at = track::dir(a[1].parse().unwrap(), a[2].parse().unwrap());
    let n: usize = std::env::var("X5_FRAMES").map_or(usize::MAX, |v| v.parse().unwrap());
    let blank = std::env::var("X5_BLANK").map_or(0..0, |v| {
        let (a, b) = v.split_once(':').unwrap();
        let a: usize = a.parse().unwrap();
        a..a + b.parse::<usize>().unwrap()
    });
    let g = gpu();
    let c = clip(&d, name);
    let n = n.min(c.n);
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let t = Instant::now();
    ai.warm().unwrap();
    eprintln!("warm-up {:.1} s", t.elapsed().as_secs_f64());
    let rig = Rig::new(&g, &c);
    let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
    let black = g.dev.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 64,
            height: 32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let black = ai.pano(&black.create_view(&Default::default()));
    let tiles = sphere();
    let mut fm = Framer::new(VW as f32 / VH as f32);
    let (mut tr, mut log) = (None::<Tracker>, vec![]);
    // per frame: sample, best IoU with a detection of the subject's class, times (ms): crop, tracker, detector in
    // the step, the agreement check
    let mut rows: Vec<(Sample, f32, [f64; 5])> = vec![];
    // detections above the ring's reach (pitch > 32.5°: the zenith tile's alone)
    let (mut cls, mut ring_ms, mut up) = (0, vec![], 0);
    // re-ID calibration: every key frame's people scored against the tracker's gallery (frame, yaw, pitch, height,
    // similarity to the subject, to the others)
    let (mut keyd, mut reid) = (vec![], String::new());
    let mut dec = Dec::new(&g, &c, n);
    let t0 = Instant::now();
    for k in 0..n {
        assert!(dec.next(), "decode frame {k}");
        rig.upload(&g, &dec.buf);
        rig.stitch(&g, &c.poses[k]);
        // the stitch done, so that the times below are the networks' and crops' alone
        let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
        if k % 10 == 0 {
            let t = Instant::now();
            let ds = ai.detect(&pano, &tiles, 0.3);
            ring_ms.push(t.elapsed().as_secs_f64() * 1e3);
            up += ds.iter().filter(|x| yaw_pitch(x.dir)[1] > 32.5).count();
            keyd = ds.iter().filter(|x| x.cls == 0).map(|x| x.on()).collect();
            fm.push(k, ds);
        }
        let Some(t) = tr.as_mut() else {
            let s = ai
                .pick(&pano, at)
                .expect("a detection at the picked direction");
            let [y, p] = yaw_pitch(s.dir);
            eprintln!(
                "{name}: subject {} at yaw {y:.1} pitch {p:.1}, {:.1}° × {:.1}°",
                track::CLASSES[s.cls as usize],
                s.size.x,
                s.size.y
            );
            cls = s.cls;
            let mut t = Tracker::new(&mut ai, &pano, Subject::from(s)).unwrap();
            t.fps = c.fps;
            tr = Some(t);
            rows.push((
                Sample {
                    raw: s.dir,
                    dir: s.dir,
                    size: s.size,
                    score: 1.0,
                    state: State::Found,
                },
                1.0,
                [0.0; 5],
            ));
            continue;
        };
        ai.timing = true;
        ai.times = Default::default();
        let tp = if blank.contains(&k) { &black } else { &pano };
        let s = t.step(&mut ai, tp);
        let tm = ai.times;
        if k % 10 == 0 && !blank.contains(&k) {
            for (b, e) in keyd.iter().zip(ai.embed(&pano, &keyd)) {
                if let Some((me, not)) = t.appearance(&e) {
                    let [y, p] = yaw_pitch(b.0);
                    reid += &format!("{k},{y:.2},{p:.2},{:.2},{me:.4},{not:.4}\n", b.1.y);
                }
            }
        }
        // agreement: the detector on a crop around the tracker's box (at least 40° wide)
        let e = (2.0 * (s.size.element_product().sqrt() / 2.0).to_radians().tan()).max(0.364);
        let ta = Instant::now();
        let ds = ai.detect(&pano, &[Cam::new(s.raw, Vec3::Z, Vec2::splat(e))], 0.3);
        let ta = ta.elapsed().as_secs_f64() * 1e3;
        ai.timing = false;
        let best = ds
            .iter()
            .filter(|x| x.cls == cls)
            .map(|x| iou((s.raw, s.size), x.on(), false))
            .fold(0f32, f32::max);
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
        rows.push((
            s,
            best,
            [ms(tm.crop), ms(tm.vit), ms(tm.det), ta, ms(tm.reid)],
        ));
        if s.state != rows[rows.len() - 2].0.state {
            let [y, p] = yaw_pitch(s.raw);
            log.push(format!(
                "frame {k}: {:?} (score {:.2}, yaw {y:.1} pitch {p:.1}, {:.1}° × {:.1}°)",
                s.state, s.score, s.size.x, s.size.y
            ));
        }
    }
    drop(dec);
    eprintln!(
        "{name}: analysed {n} frames in {:.1} s",
        t0.elapsed().as_secs_f64()
    );
    for l in &log {
        eprintln!("  {l}");
    }
    let sm: Vec<Sample> = rows.iter().map(|r| r.0).collect();
    // over the tracked frames: frame 0 is the pick
    let boxed = sm[1..].iter().filter(|s| s.score > 0.0).count();
    let agree = rows[1..]
        .iter()
        .filter(|r| r.0.score > 0.0 && r.1 > 0.5)
        .count();
    if !blank.is_empty() {
        let b = &sm[blank.start - 1];
        let back = (blank.end..n).find(|&k| sm[k].score > 0.0);
        eprintln!(
            "{name}: blank frames {blank:?}; subject back at frame {back:?} ({:?}), {:.1}° from where it was last seen",
            back.map(|k| sm[k].state),
            back.map_or(0.0, |k| sm[k].raw.angle_between(b.raw).to_degrees())
        );
    }
    // frames from the gap's end (else 1) with the box on the subject: its centre within half the reference box's height
    // (2° at least) of the reference's, a frame the reference has no subject on taking the nearest one that has
    let on = std::env::var("X5_REF").ok().map(|rp| {
        let rf = reference(&rp);
        let has: Vec<usize> = (0..rf.len()).filter(|&k| rf[k].1 > 0.0).collect();
        let ks = blank.end.max(1)..n.min(rf.len());
        let on = ks
            .clone()
            .filter(|&k| {
                let r = rf[*has.iter().min_by_key(|&&i| (i.abs_diff(k), i)).unwrap()];
                sm[k].score > 0.0
                    && sm[k].raw.angle_between(r.0).to_degrees() <= (0.5 * r.2).max(2.0)
            })
            .count();
        eprintln!(
            "{name}: box on the subject (X5_REF) on {on}/{} frames from frame {} ({:.1} %)",
            ks.len(),
            ks.start,
            100.0 * on as f64 / ks.len().max(1) as f64
        );
        (on, ks.len())
    });
    let lost = sm
        .windows(2)
        .filter(|w| w[1].state == State::Lost && w[0].state != State::Lost)
        .count();
    let found = sm
        .iter()
        .skip(1)
        .filter(|s| s.state == State::Found)
        .count();
    let col = |i: usize| -> Vec<f64> {
        rows[1..]
            .iter()
            .map(|r| r.2[i])
            .filter(|v| *v > 0.0)
            .collect()
    };
    let (c0, v0, d0, a0, r0) = (
        pct(&mut col(0)),
        pct(&mut col(1)),
        pct(&mut col(2)),
        pct(&mut col(3)),
        pct(&mut col(4)),
    );
    eprintln!(
        "{name}: box on {boxed}/{} frames; detector agrees (IoU > 0.5) on {agree}/{boxed} ({:.1} %); lost {lost}×, \
         found again {found}×",
        n - 1,
        100.0 * agree as f64 / boxed.max(1) as f64
    );
    eprintln!(
        "per frame, ms median / p95 / max: crop {:.2} / {:.2} / {:.1} ({} frames), tracker {:.2} / {:.2} / {:.1}, \
         detector in the step {:.2} / {:.2} / {:.1} ({} runs), re-ID in the step {:.2} / {:.2} / {:.1} ({} runs), \
         agreement check (1 tile) {:.2} / {:.2} / {:.1}",
        c0.0,
        c0.1,
        c0.2,
        col(0).len(),
        v0.0,
        v0.1,
        v0.2,
        d0.0,
        d0.1,
        d0.2,
        col(2).len(),
        r0.0,
        r0.1,
        r0.2,
        col(4).len(),
        a0.0,
        a0.1,
        a0.2
    );
    let csv: String = rows
        .iter()
        .enumerate()
        .map(|(k, (s, i, t))| {
            let [y, p] = yaw_pitch(s.raw);
            let [ys, ps] = yaw_pitch(s.dir);
            format!(
                "{k},{:?},{:.3},{y:.2},{p:.2},{ys:.2},{ps:.2},{:.2},{:.2},{i:.3},{:.2},{:.2},{:.2},{:.2},{:.2}\n",
                s.state, s.score, s.size.x, s.size.y, t[0], t[1], t[2], t[3], t[4]
            )
        })
        .collect();
    std::fs::write(
        fixtures().join(format!("{name}_reid.csv")),
        "frame,yaw,pitch,h,me,not\n".to_string() + &reid,
    )
    .unwrap();
    std::fs::write(
        fixtures().join(format!("{name}_track.csv")),
        "frame,state,score,yaw,pitch,yaw_s,pitch_s,w,h,iou,crop_ms,vit_ms,det_ms,agree_ms,reid_ms\n"
            .to_string() + &csv,
    )
    .unwrap();

    // render: the track smoothed for keyframes (σ 5 frames), and the auto-framing path
    let dirs = track::smooth(&sm, 5.0);
    let mut h = sm[0].size.y;
    let path = fm.path(n, c.fps);
    let subj: Vec<usize> = path
        .iter()
        .filter_map(|s| s.subject)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let r = pct(&mut ring_ms);
    let csv: String = path
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let [y, p] = yaw_pitch(s.dir);
            format!("{k},{y:.2},{p:.2},{:.2},{:?}\n", s.fov, s.subject)
        })
        .collect();
    std::fs::write(
        fixtures().join(format!("{name}_path.csv")),
        "frame,yaw,pitch,fov,subject\n".to_string() + &csv,
    )
    .unwrap();
    // the lowest pitch any view's lower edge reaches
    let edge = path
        .iter()
        .map(|s| {
            let v = ((s.fov / 2.0).to_radians().tan() * VH as f32 / VW as f32).atan();
            yaw_pitch(s.dir)[1] - v.to_degrees()
        })
        .fold(90f32, f32::min);
    eprintln!(
        "auto framing: {} key frames, detection over 9 tiles {:.1} / {:.1} / {:.1} ms (median / p95 / max), {up} \
         detections above pitch 32.5; tracklets framed: {subj:?}; lowest view edge {edge:.1}°",
        n.div_ceil(10),
        r.0,
        r.1,
        r.2
    );
    assert!(edge >= LOW - 0.01, "a view reaches into the nadir zone");
    let files = [format!("{name}_track.mp4"), format!("{name}_auto.mp4")];
    let mut enc = files
        .clone()
        .map(|f| encoder(&fixtures().join(f), VW, VH, c.fps));
    let mut dec = Dec::new(&g, &c, n);
    let sample = [n / 8, n / 3, n / 2, 2 * n / 3, n - 1];
    for k in 0..n {
        assert!(dec.next());
        rig.upload(&g, &dec.buf);
        let s = &sm[k];
        if s.score > 0.0 {
            h += 0.1 * (s.size.y - h);
        }
        for (i, (d, fov)) in [(dirs[k], fit(h)), (path[k].dir, path[k].fov)]
            .into_iter()
            .enumerate()
        {
            let [yaw, pitch] = yaw_pitch(d);
            let v = View {
                yaw,
                pitch,
                fov,
                ..Default::default()
            };
            let mut px = rig.view(&g, &c.poses[k], &v);
            if i == 0 {
                let col = match s.state {
                    State::Tracked => [40, 255, 40],
                    State::Checked => [255, 220, 0],
                    State::Found => [60, 120, 255],
                    _ => [255, 40, 40],
                };
                outline(&mut px, VW, VH, (s.raw, s.size), col, vpx(&v));
            }
            if sample.contains(&k) {
                png(
                    &fixtures().join(format!("{name}_{}_{k}.png", ["track", "auto"][i])),
                    &px,
                    VW,
                    VH,
                );
            }
            enc[i].stdin.as_mut().unwrap().write_all(&px).unwrap();
        }
    }
    for e in enc {
        assert!(e.wait_with_output().unwrap().status.success());
    }
    eprintln!(
        "videos: {}",
        files
            .map(|f| fixtures().join(f).display().to_string())
            .join(", ")
    );
    let (kept, of) = on.unwrap_or((boxed, n));
    assert!(
        kept as f64 >= 0.5 * of as f64,
        "the tracker kept the subject on half the frames at least"
    );
    assert!(agree as f64 >= 0.5 * boxed as f64, "detector agreement");
}

/// Re-identification after a gap against a reference track of the subject (`X5_REF`, a `<clip>_track.csv` of
/// `subject` checked by eye; v627 or v606): the people of every 10th frame embedded; the subject's features of the
/// first 4 s (and those of the people within 30° of it then) make a `Gallery` as the tracker's (the newest 24 a side);
/// from 8 s on, the subject and everyone else are scored by it. Then again with the subject's features alone (the
/// tracker's gallery while nobody has been seen next to the subject) and with the first 1 to 20 features of the people
/// next to it (plain cosine below 12). Prints the similarity distributions, how many pass the tracker's rules (the
/// subject's, the others'), how often the subject is the most similar person in the frame (what finding it again in a
/// crowd needs) and whom `find()` would take; for the tracker's gallery and the subject's features alone also with the
/// speed the subject needs to be each box (`Seen::speed`) since the gallery last saw it (frame 110 of the reference,
/// heading as it did then): who is beyond its reach, the rules and `find()` on similarities less its prior
/// (`Seen::prior`), and the ROC AUC of the subject against the others without and with it.
#[test]
fn reid() {
    let (Some(d), Ok(rp)) = (samples(), std::env::var("X5_REF")) else {
        eprintln!("X5_REF unset: skipped");
        return;
    };
    let rf = reference(&rp);
    let name = if rp.ends_with("v606_track.csv") {
        "v606"
    } else {
        "v627"
    };
    let g = gpu();
    let c = clip(&d, name);
    let n = c.n.min(rf.len());
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let rig = Rig::new(&g, &c);
    let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
    let mut dec = Dec::new(&g, &c, n);
    // per key frame: (frame, is the subject, feature, box)
    let mut v: Vec<(usize, bool, Emb, (Vec3, Vec2))> = vec![];
    for (k, &(rd, rs, _)) in rf.iter().enumerate().take(n) {
        assert!(dec.next());
        if k % 10 != 0 || rs <= 0.0 {
            continue;
        }
        rig.upload(&g, &dec.buf);
        rig.stitch(&g, &c.poses[k]);
        let ps: Vec<_> = ai
            .detect(&pano, &sphere(), 0.3)
            .into_iter()
            .filter(|x| x.cls == 0)
            .map(|x| x.on())
            .collect();
        let near = |b: &(Vec3, Vec2), a: f32| b.0.angle_between(rd).to_degrees() < a;
        for (b, e) in ps.iter().zip(ai.embed(&pano, &ps)) {
            if near(b, 4.0) {
                v.push((k, true, e, *b));
            } else if !near(b, 8.0) && (k >= 240 || near(b, 30.0)) {
                v.push((k, false, e, *b));
            }
        }
    }
    // the subject where the gallery last saw it, heading as over the half second before
    let (d0, _, h0) = rf[110];
    let w0 = (d0 - rf[95].0) / 15.0;
    let seen = Seen {
        d: d0,
        h: 2.0 * (h0 / 2.0).to_radians().tan(),
        w: w0 - w0.dot(d0) * d0,
        k: 110,
    };
    // the tracker's gallery, then one of the subject's features alone (nobody seen next to it: plain cosine), then
    // with the first features of the people seen next to it
    for nb in [usize::MAX, 0, 1, 2, 3, 4, 6, 8, 12, 16, 20] {
        let mut gal = Gallery::default();
        let (me, not) = v
            .iter()
            .filter(|x| x.0 < 120)
            .partition::<Vec<&(usize, bool, Emb, (Vec3, Vec2))>, _>(|x| x.1);
        let g0: Vec<_> = me.into_iter().chain(not.into_iter().take(nb)).collect();
        for x in &g0 {
            gal.add(x.2, x.1);
        }
        // (frame, is the subject, similarities, speed the subject needs, its prior: None beyond its reach)
        type Sc = (usize, bool, (f32, f32), f32, Option<f32>);
        let sc: Vec<Sc> = v
            .iter()
            .filter(|x| x.0 >= 240)
            .map(|x| {
                (
                    x.0,
                    x.1,
                    gal.score(&x.2),
                    seen.speed(x.3, x.0 as u32, c.fps),
                    seen.prior(x.3, x.0 as u32, c.fps),
                )
            })
            .collect();
        // the similarity to the subject under the prior; beyond the reach -2
        let pr = |x: &Sc| (x.4.map_or(-2.0, |q| x.2.0 - q), x.2.1);
        let n = g0.iter().filter(|x| x.1).count();
        eprintln!(
            "gallery: {n} subject and {} neighbour features from frames 0..120",
            g0.len() - n
        );
        for who in [true, false] {
            let mut m: Vec<f64> = sc
                .iter()
                .filter(|x| x.1 == who)
                .map(|x| x.2.0 as f64)
                .collect();
            let n = m.len();
            let (p50, p95, mx) = pct(&mut m);
            eprintln!(
                "  {}: {n} samples, similarity to the gallery: 5 % {:.3}, median {p50:.3}, 95 % {p95:.3}, 99 % {:.3}, \
                 max {mx:.3}",
                ["others", "subject"][who as usize],
                m[n / 20],
                m[(n * 99 / 100).min(n - 1)]
            );
        }
        let pass = |who: bool, f: &dyn Fn((f32, f32)) -> bool| {
            let t: Vec<_> = sc.iter().filter(|x| x.1 == who).collect();
            format!("{}/{}", t.iter().filter(|x| f(x.2)).count(), t.len())
        };
        let ss: &[f32] = match nb {
            0 => &[0.5, 0.55, 0.6, 0.63, 0.65, 0.68, 0.7],
            usize::MAX => &[0.45, 0.5, 0.55, 0.6, 0.65],
            _ => &[],
        };
        for (s, mg) in ss.iter().flat_map(|&s| [(s, 0.02), (s, 0.05)]) {
            let f = |(m, n): (f32, f32)| m >= s && m >= n + mg;
            eprintln!(
                "  rule me >= {s}, me >= not + {mg}: subject passes {}, others {}",
                pass(true, &f),
                pass(false, &f)
            );
        }
        // per key frame: is the subject the most similar person, and whom find() takes (the most similar of those the
        // tracker's rule passes; here of everyone on the sphere, not only the 8 nearest within reach)
        let ks: BTreeSet<usize> = sc.iter().map(|x| x.0).collect();
        let (mut top, mut sub, mut me, mut other) = (0, 0, 0, 0);
        let (mut mp, mut op) = (0, 0);
        for k in ks.iter() {
            let m = sc.iter().filter(|x| x.0 == *k);
            let s = m
                .clone()
                .filter(|x| x.1)
                .map(|x| x.2.0)
                .fold(-2f32, f32::max);
            sub += (s > -2.0) as usize;
            top += (s > -2.0 && m.clone().filter(|x| !x.1).all(|x| x.2.0 < s)) as usize;
            match m
                .clone()
                .filter(|x| gal.is(x.2))
                .max_by(|a, b| a.2.0.total_cmp(&b.2.0))
            {
                Some(x) if x.1 => me += 1,
                Some(_) => other += 1,
                None => {}
            }
            match m
                .filter(|x| gal.is(pr(x)))
                .max_by(|a, b| pr(a).0.total_cmp(&pr(b).0))
            {
                Some(x) if x.1 => mp += 1,
                Some(_) => op += 1,
                None => {}
            }
        }
        eprintln!(
            "  the tracker's rule (threshold {}): subject passes {}, others {}; taken for someone seen next to it: \
             subject {}, others {}; the subject is the most similar person on {top}/{sub} key frames from 240 on; \
             find() would take the subject on {me}, someone else on {other} of {}",
            gal.same(),
            pass(true, &|s| gal.is(s)),
            pass(false, &|s| gal.is(s)),
            pass(true, &|s| gal.other(s)),
            pass(false, &|s| gal.other(s)),
            ks.len()
        );
        if nb == usize::MAX || nb == 0 {
            let cnt = |who: bool, f: &dyn Fn(&Sc) -> bool| {
                let t: Vec<_> = sc.iter().filter(|x| x.1 == who).collect();
                format!("{}/{}", t.iter().filter(|x| f(x)).count(), t.len())
            };
            // the chance that the subject scores above someone else
            let auc = |f: &dyn Fn(&Sc) -> f32| {
                let (a, b): (Vec<&Sc>, Vec<&Sc>) = sc.iter().partition(|x| x.1);
                let w: f64 = a
                    .iter()
                    .flat_map(|x| {
                        b.iter()
                            .map(move |y| f(x).total_cmp(&f(y)) as i8 as f64 / 2.0 + 0.5)
                    })
                    .sum();
                w / (a.len() * b.len()).max(1) as f64
            };
            let mut u: Vec<f64> = sc.iter().filter(|x| x.1).map(|x| x.3 as f64).collect();
            let (u50, _, umx) = pct(&mut u);
            eprintln!(
                "  with the speed the subject needs since frame 110: the subject median {u50:.3}, max {umx:.3} heights \
                 a second; beyond its reach subject {}, others {}; the rule passes subject {}, others {}; find() would \
                 take the subject on {mp}, someone else on {op}; ROC AUC subject against others {:.4} by similarity, \
                 {:.4} with the prior",
                cnt(true, &|x| x.4.is_none()),
                cnt(false, &|x| x.4.is_none()),
                cnt(true, &|x| gal.is(pr(x))),
                cnt(false, &|x| gal.is(pr(x))),
                auc(&|x| x.2.0),
                auc(&|x| pr(x).0)
            );
        }
    }
}

/// Same person against different people over everyone in a clip, without a reference (`X5_SEP`, default v627 and
/// v606): the people (score ≥ 0.3) of every frame over `sphere()` are linked into tracklets, a box taking over the
/// tracklet of the previous frame's box it overlaps most (IoU ≥ 0.5, one to one); a box overlapping another person's
/// ends its tracklet (which is which is unsure then, and its crop holds both). Every 5th frame's tracked people are
/// embedded. Same person: two features of one tracklet at least 2 s apart; different people: features of two
/// tracklets seen on one frame, whenever taken. Prints both similarity distributions, the ROC AUC, the share of
/// same-person pairs above the 1 % false-match threshold, and re-acquisition among people: how often a tracklet's
/// feature is more like its features from 2 s and more before than every other person on that frame is (rank 1).
#[test]
fn sep() {
    let Some(d) = samples() else { return };
    let names = std::env::var("X5_SEP").unwrap_or_else(|_| "v627,v606".into());
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let st = sphere();
    for name in names.split(',') {
        let name: &'static str = match name {
            "v635" => "v635",
            "v606" => "v606",
            _ => "v627",
        };
        let c = clip(&d, name);
        let gap = (2.0 * c.fps).round() as usize;
        let rig = Rig::new(&g, &c);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut dec = Dec::new(&g, &c, c.n);
        // open tracklets (id, box); features (frame, tracklet, feature); tracklet pairs seen on one frame
        let (mut open, mut next) = (Vec::<(usize, (Vec3, Vec2))>::new(), 0);
        let (mut fs, mut co) = (Vec::<(usize, usize, Emb)>::new(), HashSet::new());
        for k in 0..c.n {
            assert!(dec.next());
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let ps: Vec<(Vec3, Vec2)> = ai
                .detect(&pano, &st, 0.3)
                .into_iter()
                .filter(|x| x.cls == 0)
                .map(|x| x.on())
                .collect();
            let mut m: Vec<(f32, usize, usize)> = open
                .iter()
                .enumerate()
                .flat_map(|(a, o)| {
                    ps.iter()
                        .enumerate()
                        .map(move |(i, b)| (iou(o.1, *b, false), a, i))
                })
                .filter(|x| x.0 >= 0.5)
                .collect();
            m.sort_by(|a, b| b.0.total_cmp(&a.0));
            let (mut ids, mut used) = (vec![None; ps.len()], vec![false; open.len()]);
            for (_, a, i) in m {
                if !used[a] && ids[i].is_none() {
                    (used[a], ids[i]) = (true, Some(open[a].0));
                }
            }
            open = (0..ps.len())
                .filter(|&i| (0..ps.len()).all(|j| j == i || iou(ps[i], ps[j], true) < 0.1))
                .map(|i| {
                    let id = ids[i].unwrap_or_else(|| {
                        next += 1;
                        next - 1
                    });
                    (id, ps[i])
                })
                .collect();
            for (i, a) in open.iter().enumerate() {
                for b in &open[i + 1..] {
                    co.insert((a.0.min(b.0), a.0.max(b.0)));
                }
            }
            if k % 5 == 0 && !open.is_empty() {
                let b: Vec<_> = open.iter().map(|o| o.1).collect();
                for (o, e) in open.iter().zip(ai.embed(&pano, &b)) {
                    fs.push((k, o.0, e));
                }
            }
        }
        drop(dec);
        let (mut same, mut diff) = (vec![], vec![]);
        for (i, a) in fs.iter().enumerate() {
            for b in &fs[i + 1..] {
                if a.1 == b.1 {
                    if a.0.abs_diff(b.0) >= gap {
                        same.push(sim(&a.2, &b.2) as f64);
                    }
                } else if co.contains(&(a.1.min(b.1), a.1.max(b.1))) {
                    diff.push(sim(&a.2, &b.2) as f64);
                }
            }
        }
        same.sort_by(f64::total_cmp);
        diff.sort_by(f64::total_cmp);
        // per mille
        let at = |v: &[f64], p: usize| v[(v.len() * p / 1000).min(v.len() - 1)];
        // the chance that a same-person pair is more similar than a different-people one
        let mut all: Vec<(f64, bool)> = same.iter().map(|&s| (s, true)).collect();
        all.extend(diff.iter().map(|&s| (s, false)));
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut below, mut sum) = (0u64, 0u64);
        for x in &all {
            if x.1 {
                sum += below;
            } else {
                below += 1;
            }
        }
        let auc = sum as f64 / (same.len() * diff.len()).max(1) as f64;
        let t1 = at(&diff, 990);
        let tpr = same.iter().filter(|&&s| s > t1).count() as f64 / same.len().max(1) as f64;
        let (mut hit, mut tot, mut crowd) = (0, 0, 0);
        for q in &fs {
            let gal: Vec<&Emb> = fs
                .iter()
                .filter(|x| x.1 == q.1 && x.0 + gap <= q.0)
                .map(|x| &x.2)
                .collect();
            let others: Vec<&Emb> = fs
                .iter()
                .filter(|x| x.0 == q.0 && x.1 != q.1)
                .map(|x| &x.2)
                .collect();
            if gal.is_empty() || others.is_empty() {
                continue;
            }
            let best = |e: &Emb| gal.iter().map(|g| sim(g, e)).fold(-1f32, f32::max);
            let me = best(&q.2);
            tot += 1;
            crowd += others.len();
            hit += others.iter().all(|o| best(o) < me) as usize;
        }
        let ids: HashSet<usize> = fs.iter().map(|x| x.1).collect();
        eprintln!(
            "{name}: {} tracklets embedded, {} features (every 5th frame); same person {gap} frames apart and more",
            ids.len(),
            fs.len()
        );
        eprintln!(
            "  same person: {} pairs, similarity 5 % {:.3}, median {:.3}, 95 % {:.3}",
            same.len(),
            at(&same, 50),
            at(&same, 500),
            at(&same, 950)
        );
        eprintln!(
            "  different people: {} pairs, median {:.3}, 99 % {:.3}, 99.9 % {:.3}, max {:.3}",
            diff.len(),
            at(&diff, 500),
            t1,
            at(&diff, 999),
            diff.last().copied().unwrap_or(0.0)
        );
        eprintln!(
            "  ROC AUC {auc:.4}; same-person pairs above the 1 % false-match threshold {t1:.3}: {:.1} %; rank 1 among \
             the people of the frame {hit}/{tot} ({:.1} %, {:.1} others each)",
            100.0 * tpr,
            100.0 * hit as f64 / tot.max(1) as f64,
            crowd as f64 / tot.max(1) as f64
        );
    }
}

/// Whether direction `w` lies in region `r`'s ellipse (the one `Blur` blurs, without its feather).
fn inside(r: &Region, w: Vec3) -> bool {
    let t = (r.size / 2.0).to_array().map(|a| a.to_radians().tan());
    Cam::new(r.dir, r.up, Vec2::new(t[0], t[1]))
        .px(w)
        .is_some_and(|p| p.length() <= 1.0)
}

/// Whether face `x` is covered by regions `r`: its centre and 8 points around the ellipse inscribed in its box each
/// lie in one.
fn covered(r: &[Region], x: &Region) -> bool {
    let t = (x.size / 2.0).to_array().map(|a| a.to_radians().tan());
    let c = Cam::new(x.dir, x.up, Vec2::new(t[0], t[1]));
    std::iter::once(x.dir)
        .chain((0..8).map(|i| c.ray(Vec2::from_angle(i as f32 * std::f32::consts::FRAC_PI_4))))
        .all(|w| r.iter().any(|r| inside(r, w)))
}

/// Privacy blur on the sample clips (`X5_PRIVACY` = comma-separated clip names, default all three; `X5_FRAMES`
/// caps the frames): faces on every frame (score ≥ 0.6, every one of the first pass in `<clip>_faces.txt` with the
/// score the second look found it again with, -1: not); the blur regions are built from the detections of every 3rd
/// frame alone (`Hide::looked`) and checked against all frames: flicker = a face of the first pass in a track kept
/// that the regions do not cover on its frame (`covered`; its centre outside every region, counted too). The raw
/// detector's flicker, for comparison: frames inside a track of every-frame detections where the detector missed it.
/// Fails if more than 1 % of the confident faces (≥ 0.8) are not covered.
/// Writes blurred equirects of four frames per clip (`<clip>_blur_<k>.png`, and `_orig_`) with the regions outlined
/// in the original. macOS: faces through Core ML, `X5_YUNET=burn` for burn's YuNet.
#[test]
fn privacy() {
    let Some(d) = samples() else { return };
    if no_cf_home() {
        return;
    }
    let names = std::env::var("X5_PRIVACY").unwrap_or_else(|_| "v635,v606,v627".into());
    let cap: usize = std::env::var("X5_FRAMES").map_or(usize::MAX, |v| v.parse().unwrap());
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    // macOS: Core ML's YuNet, or X5_YUNET=burn for burn's
    #[cfg(target_os = "macos")]
    {
        ai.coreml = std::env::var("X5_YUNET").map_or(true, |v| v != "burn");
    }
    let ft = face_tiles();
    let mut blur = Blur::new(&g.dev, wgpu::TextureFormat::Rgba8Unorm);
    for name in names.split(',') {
        let name: &'static str = match name {
            "v635" => "v635",
            "v606" => "v606",
            _ => "v627",
        };
        let c = clip(&d, name);
        let n = c.n.min(cap);
        let rig = Rig::new(&g, &c);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let out = g.dev.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: rig.st.out.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let (sv, ov) = (
            rig.st.out.create_view(&Default::default()),
            out.create_view(&Default::default()),
        );
        // pass 1: detections per frame; from the second frame on, the crops' and the network's own times (each
        // waited for), the first compiling the kernels
        let mut dec = Dec::new(&g, &c, n);
        let (mut all, mut fms, mut crops, mut nets) = (vec![], vec![], vec![], vec![]);
        for k in 0..n {
            (ai.timing, ai.times) = (k > 0, Default::default());
            assert!(dec.next());
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
            let t = Instant::now();
            all.push(ai.looked(&pano, &ft, 0.6).unwrap());
            fms.push(t.elapsed().as_secs_f64() * 1e3);
            if k > 0 {
                let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
                crops.push(ms(ai.times.crop));
                nets.push(ms(ai.times.det) / ai.times.n[2].max(1) as f64);
            }
        }
        ai.timing = false;
        // a model that won't load falls back to burn's quietly: the run says which it measured
        #[cfg(target_os = "macos")]
        {
            let on = ai.coreml_used();
            eprintln!("  YuNet: {}", if on { "Core ML" } else { "burn" });
            assert_eq!(on, ai.coreml, "Core ML asked for, burn ran");
        }
        drop(dec);
        let mut f = std::io::BufWriter::new(
            std::fs::File::create(fixtures().join(format!("{name}_faces.txt"))).unwrap(),
        );
        for (k, v) in all.iter().enumerate() {
            for (x, a) in v {
                let (d, s, a) = (x.dir, x.size, a.unwrap_or(-1.0));
                writeln!(
                    f,
                    "{k} {} {} {} {} {} {} {a}",
                    d.x, d.y, d.z, s.x, s.y, x.score
                )
                .unwrap();
            }
        }
        drop(f);
        // regions from every 3rd frame's faces
        let mut h = Hide::new();
        for (k, f) in all.iter().enumerate().step_by(3) {
            h.looked(k, f.clone());
        }
        let reg = h.regions(n, c.fps);
        // the raw detector: tracks over every frame's faces, frames inside one without its detection
        let mut raw = Hide::new();
        for (k, f) in all.iter().enumerate() {
            raw.looked(k, f.clone());
        }
        let tr = raw.tracks(c.fps);
        // faces of the raw tracks holding a detection of a track the regions come from: `Hide` drops a track as the
        // searched frames show it (none found again, or `BIG` or wider throughout the shot: the holder's own face stays
        // unblurred), and a face near that width or the second look's threshold falls either side on the frames between
        let ht = h.tracks(c.fps);
        let has = |t: &Vec<(usize, Region)>, k: usize, x: &Region| {
            t.iter().any(|(j, y)| *j == k && y.dir == x.dir)
        };
        let keep: Vec<_> = (tr.iter())
            .filter(|t| t.iter().any(|(j, y)| ht.iter().any(|u| has(u, *j, y))))
            .collect();
        let kept = |k: usize, x: &Region| keep.iter().any(|t| has(t, k, x));
        let conf: Vec<(usize, Region)> = (0..n)
            .flat_map(|k| {
                all[k]
                    .iter()
                    .filter(move |(x, _)| x.score >= 0.8 && kept(k, x))
                    .map(move |x| (k, x.0))
            })
            .collect();
        let off = conf.iter().filter(|(k, _)| k % 3 != 0).count();
        let centre = |k: usize, x: &Region| reg[k].iter().any(|r| inside(r, x.dir));
        let miss: Vec<_> = conf.iter().filter(|(k, x)| !covered(&reg[*k], x)).collect();
        let cmiss = conf.iter().filter(|(k, x)| !centre(*k, x)).count();
        // every face the detector saw (≥ 0.6) in a track kept, off the frames the regions come from
        let mut w = [0; 3];
        for k in (0..n).filter(|k| k % 3 != 0) {
            for (x, _) in all[k].iter().filter(|(x, _)| kept(k, x)) {
                w[0] += 1;
                w[1] += !covered(&reg[k], x) as usize;
                w[2] += !centre(k, x) as usize;
            }
        }
        let long = tr.iter().filter(|t| t.len() >= 10).count();
        let gaps: usize = tr
            .iter()
            .map(|t| t[t.len() - 1].0 + 1 - t[0].0 - t.len())
            .sum();
        let nf: usize = all.iter().map(|v| v.len()).sum();
        let na = all.iter().flatten().filter(|x| x.1.is_some()).count();
        let nr: usize = reg.iter().map(|v| v.len()).sum();
        let (f50, f95, fmx) = pct(&mut fms);
        eprintln!(
            "{name}: {n} frames; faces (≥ 0.6) {nf} ({na} found again; {:.2} per frame, {} frames with one), {} \
             tracks ({long} of 10 frames or more); blur regions {nr} ({:.2} per frame)",
            nf as f64 / n as f64,
            all.iter().filter(|v| !v.is_empty()).count(),
            tr.len(),
            nr as f64 / n as f64
        );
        eprintln!(
            "  flicker: {} of {} confident faces (≥ 0.8) not covered, centre outside every region {cmiss} ({off} \
             of them on frames without detection); of all {} faces (≥ 0.6) on frames without detection {} not \
             covered, centre outside {}; raw detector: {gaps} missed frames inside its tracks",
            miss.len(),
            conf.len(),
            w[0],
            w[1],
            w[2]
        );
        for (k, x) in miss.iter().take(5) {
            let [y, p] = yaw_pitch(x.dir);
            eprintln!(
                "    frame {k}: face {:.2} at yaw {y:.1} pitch {p:.1}, {:.1}° × {:.1}°",
                x.score, x.size.x, x.size.y
            );
        }
        eprintln!(
            "  ms per frame, median / p95 / max: faces ({} tiles) {f50:.1} / {f95:.1} / {fmx:.1}",
            ft.len()
        );
        let (c50, _, _) = pct(&mut crops);
        let (y50, y95, _) = pct(&mut nets);
        eprintln!(
            "  of it (median, waited for): crops {c50:.1} ms per frame; YuNet and its read {y50:.1} ms (p95 {y95:.1}) \
             per run of up to 8 tiles of 640²"
        );
        assert!(
            miss.len() * 100 <= conf.len(),
            "{name}: {} of {} confident faces not covered",
            miss.len(),
            conf.len()
        );
        // pass 2: blurred frames where most faces are
        let mut ks: Vec<usize> = (0..n).collect();
        ks.sort_by_key(|&k| std::cmp::Reverse(reg[k].len()));
        let mut pick: Vec<usize> = vec![];
        for k in ks {
            if pick.len() < 4 && pick.iter().all(|p| p.abs_diff(k) > n / 8) {
                pick.push(k);
            }
        }
        let mut dec = Dec::new(&g, &c, pick.iter().max().unwrap() + 1);
        for (k, reg) in reg.iter().enumerate().take(pick.iter().max().unwrap() + 1) {
            assert!(dec.next());
            if !pick.contains(&k) {
                continue;
            }
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let mut enc = g.dev.create_command_encoder(&Default::default());
            blur.run(&g.dev, &g.q, &mut enc, &sv, &ov, reg);
            g.q.submit([enc.finish()]);
            let mut o = stitch::read_texture(&g.dev, &g.q, &rig.st.out);
            for r in reg {
                outline(&mut o, EW, EH, r.on(), [255, 40, 40], epx);
            }
            png(&fixtures().join(format!("{name}_orig_{k}.png")), &o, EW, EH);
            let b = stitch::read_texture(&g.dev, &g.q, &out);
            png(&fixtures().join(format!("{name}_blur_{k}.png")), &b, EW, EH);
            eprintln!("  frame {k}: {} regions blurred", reg.len());
        }
    }
}

/// Labelled frames; plates with their frames.
type Labels = (Vec<usize>, Vec<(usize, Region)>);

/// The plate of a fixture line (`v[2..5]` its direction, `v[5..7]` its angular width and height on the equirect it
/// was labelled on, `v[q..q + 4]` that equirect's pose, `Pose::q` x y z w) with its direction in the body. That is
/// what stays put when the levelling changes (stab's gravity filter of 2026-11-20 moved the rides' labelled plates by
/// up to 12° in the equirect); `c.poses[k].q.inverse()` turns it into today's equirect, upright there (the plate's
/// up is the world's, which a level equirect's Z is).
fn plate(v: &[&str], q: usize) -> Region {
    assert_eq!(v.len(), q + 4, "a labelled plate without its pose");
    let x = |i: usize| v[i].parse::<f32>().unwrap();
    Region {
        dir: Quat::from_xyzw(x(q), x(q + 1), x(q + 2), x(q + 3))
            * Vec3::new(x(2), x(3), x(4)).normalize(),
        size: Vec2::new(x(5), x(6)),
        score: 1.0,
        up: Vec3::Z,
    }
}

/// The ring's half (`track::plate_ring`) `Ai::plates` searches beside the vehicle crops on a clip's `i`-th searched
/// frame, as an export does (every 3rd frame from the first: `i` is the frame / 3); none with `X5_RING=off` (the
/// search before the ring, to compare with).
fn ring(i: usize) -> Vec<Cam> {
    match std::env::var("X5_RING").is_ok_and(|v| v == "off") {
        true => vec![],
        false => track::plate_ring(Some(i)),
    }
}

/// Plates of a clip labelled by eye (`<clip>_plates.txt` in `X5_FIXTURES`: `f <k>` for each labelled frame, every plate
/// on it as `p <k> <x> <y> <z> <w> <h> <qx> <qy> <qz> <qw>`, `plate`'s); None without the file.
fn labels(name: &str) -> Option<Labels> {
    let s = std::fs::read_to_string(fixtures().join(format!("{name}_plates.txt"))).ok()?;
    let (mut f, mut p) = (vec![], vec![]);
    for l in s.lines() {
        let v: Vec<&str> = l.split_whitespace().collect();
        match v.first() {
            Some(&"f") => f.push(v[1].parse().unwrap()),
            Some(&"p") => p.push((v[1].parse().unwrap(), plate(&v, 7))),
            _ => {}
        }
    }
    Some((f, p))
}

/// Licence plates against plates labelled by eye (`labels`; `X5_PLATES` = comma-separated clip names, default all
/// three; clips without labels are skipped): lenses at full resolution, the equirect at the export's 7680 (a plate is
/// a few pixels wide), plates every 3rd frame (`plates`, score ≥ 0.1 as the export, or `X5_PMIN`) linked by `Hide`.
/// Prints per width bin (pixels at 7680) the labelled plates the regions leave uncovered (`covered`), the area of the
/// regions on labelled frames that hold no labelled plate, and the time per searched frame of the plate pass against
/// the face pass on the same equirect; with `X5_STAB=off` in the frame of an export with stabilisation off
/// (`Clip::out`), and how far its horizon tilts. Fails if more than 10 % of the labelled plates 30 px wide or more
/// (where characters start to read) are left uncovered. These labels hold none that wide, the widest is 27 px, so this
/// check passes on nothing and only the printed bins measure anything: `plates_rides` tests the plates that wide.
/// macOS: faces through Core ML, `X5_YUNET=burn` for burn's YuNet.
#[test]
fn plates() {
    let Some(d) = samples() else { return };
    if no_cf_home() {
        return;
    }
    let names = std::env::var("X5_PLATES").unwrap_or_else(|_| "v635,v606,v627".into());
    let all: Vec<_> = (names.split(','))
        .filter_map(|n| match n {
            "v635" => Some("v635"),
            "v606" => Some("v606"),
            "v627" => Some("v627"),
            _ => None,
        })
        .filter_map(|n| match labels(n) {
            Some(l) => Some((n, l)),
            None => {
                eprintln!("{n}: no {n}_plates.txt in X5_FIXTURES: skipped");
                None
            }
        })
        .collect();
    if all.is_empty() {
        return;
    }
    const W: u32 = 7680;
    let ppd = W as f32 / 360.0;
    let bins = [0.0, 10.0, 20.0, 40.0, f32::MAX];
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    // macOS: Core ML's YuNet, or X5_YUNET=burn for burn's
    #[cfg(target_os = "macos")]
    {
        ai.coreml = std::env::var("X5_YUNET").map_or(true, |v| v != "burn");
    }
    let ft = face_tiles();
    let pmin = std::env::var("X5_PMIN").map_or(0.1, |v| v.parse().unwrap());
    let mut big = [0; 2];
    for (name, (lf, mut lp)) in all {
        let c = clip(&d, name);
        for (k, x) in lp.iter_mut().filter(|p| p.0 < c.n) {
            x.dir = c.poses[*k].q.inverse() * x.dir;
            *x = c.turn(*k, *x);
        }
        let rig = Rig::sized(&g, &c, 3840, W);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut dec = Dec::sized(&g, &c, c.n, 3840);
        let (mut h, mut tp, mut tf, mut found) = (Hide::plates(W), vec![], vec![], 0);
        for k in 0..c.n {
            assert!(dec.next());
            if k % 3 != 0 {
                continue;
            }
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
            let t = Instant::now();
            let [r, o] = ai.plates(&pano, pmin, &ring(k / 3)).unwrap();
            tp.push(t.elapsed().as_secs_f64() * 1e3);
            found += r.len() + o.len();
            h.push(k, r);
            h.ring(k, o);
            let t = Instant::now();
            ai.faces(&pano, &ft, 0.5).unwrap();
            tf.push(t.elapsed().as_secs_f64() * 1e3);
        }
        // a model that won't load falls back to burn's quietly: the run says which it measured
        #[cfg(target_os = "macos")]
        {
            let on = ai.coreml_used();
            eprintln!("  YuNet: {}", if on { "Core ML" } else { "burn" });
            assert_eq!(on, ai.coreml, "Core ML asked for, burn ran");
        }
        drop(dec);
        let reg: Vec<Vec<Region>> = (h.regions(c.n, c.fps).into_iter().enumerate())
            .map(|(k, r)| r.into_iter().map(|x| c.turn(k, x)).collect())
            .collect();
        // per width bin: labelled, uncovered
        let mut b = [[0usize; 2]; 4];
        for (k, x) in lp.iter().filter(|p| p.0 < c.n) {
            let i = bins.windows(2).position(|w| x.size.x * ppd < w[1]).unwrap();
            let miss = !covered(&reg[*k], x);
            b[i][0] += 1;
            b[i][1] += miss as usize;
            if x.size.x * ppd >= 30.0 {
                big[0] += 1;
                big[1] += miss as usize;
            }
            if miss {
                let [y, p] = yaw_pitch(x.dir);
                eprintln!(
                    "  {name} frame {k}: plate at yaw {y:.1} pitch {p:.1}, {:.0} px wide, uncovered",
                    x.size.x * ppd
                );
            }
        }
        let lf: Vec<usize> = lf.into_iter().filter(|&k| k < c.n).collect();
        let fp: f32 = (lf.iter())
            .flat_map(|&k| reg[k].iter().map(move |r| (k, r)))
            .filter(|(k, r)| !lp.iter().any(|(j, x)| j == k && inside(r, x.dir)))
            .map(|(_, r)| std::f32::consts::FRAC_PI_4 * r.size.x * r.size.y)
            .fold(0.0, |a, x| a + x);
        let ((p50, p95, _), (f50, f95, _)) = (pct(&mut tp), pct(&mut tf));
        eprintln!(
            "{name}: {} frames searched, {found} plates, {} tracks; {} labelled frames, {} plates; uncovered per width \
             (px at {W}) <10 / 10-20 / 20-40 / 40+: {}; regions holding no labelled plate {:.2} deg² per labelled frame; \
             ms per searched frame, median / p95: plates {p50:.1} / {p95:.1}, faces {f50:.1} / {f95:.1}; the export's \
             horizon tilted {:.1}°",
            tp.len(),
            h.tracks(c.fps).len(),
            lf.len(),
            lp.len(),
            b.map(|[n, m]| format!("{m} of {n}")).join(" / "),
            fp / lf.len().max(1) as f32,
            c.tilt(lf.iter().copied()),
        );
    }
    assert!(
        big[1] * 10 <= big[0],
        "{} of {} labelled plates 30 px wide or more uncovered",
        big[1],
        big[0]
    );
}

/// Licence plates 30 px wide or more, which the clips of `plates` lack, against plates labelled by eye on bike rides
/// (`X5_RIDES` = their folder; `rides_plates.txt` in `X5_FIXTURES`, never in git; skipped without either). A line a
/// plate: clip, frame, direction, width and height in degrees, tier (A all characters legible, B some, C a bar), set
/// (`held`: a ride the detector never trained on; `ride`: a ride it trained on, away from its training tiles), the
/// pose it was labelled under (`plate`). Searched as in `plates` (`X5_STAB` too), but only within half a second of a
/// labelled frame, as the rides are long. Prints the plates the regions leave uncovered per set, tier and width; fails
/// if there are no plates, or more than 10 % of all of them or of the readable ones (A, B) are left uncovered.
#[test]
fn plates_rides() {
    let Some(d) = std::env::var_os("X5_RIDES").map(PathBuf::from) else {
        eprintln!("X5_RIDES unset: skipped");
        return;
    };
    let Ok(s) = std::fs::read_to_string(fixtures().join("rides_plates.txt")) else {
        eprintln!("no rides_plates.txt in X5_FIXTURES: skipped");
        return;
    };
    let mut clips = BTreeMap::<&str, Vec<(usize, Region, &str, &str)>>::new();
    for l in s.lines() {
        let v: Vec<&str> = l.split_whitespace().collect();
        (clips.entry(v[0]).or_default()).push((v[1].parse().unwrap(), plate(&v, 9), v[7], v[8]));
    }
    const W: u32 = 7680;
    let ppd = W as f32 / 360.0;
    let pmin = std::env::var("X5_PMIN").map_or(0.1, |v| v.parse().unwrap());
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let mut by = BTreeMap::<String, [usize; 2]>::new();
    let (mut all, mut read) = ([0; 2], [0; 2]);
    for (name, mut ps) in clips {
        let c = clip(&d, name.to_string().leak());
        for p in &mut ps {
            p.1.dir = c.poses[p.0].q.inverse() * p.1.dir;
            p.1 = c.turn(p.0, p.1);
        }
        if c.out.is_some() {
            let t = c.tilt(ps.iter().map(|p| p.0));
            eprintln!(
                "{name}: the export's horizon tilted {t:.1}° (median of the labelled frames)"
            );
        }
        let near = (c.fps / 2.0) as usize;
        let last = (ps.iter().map(|p| p.0 + near).max().unwrap()).min(c.n - 1);
        let rig = Rig::sized(&g, &c, 3840, W);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut dec = Dec::sized(&g, &c, last + 1, 3840);
        let mut h = Hide::plates(W);
        for k in 0..=last {
            assert!(dec.next());
            if k % 3 != 0 || !ps.iter().any(|p| p.0.abs_diff(k) <= near) {
                continue;
            }
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
            let [r, o] = ai.plates(&pano, pmin, &ring(k / 3)).unwrap();
            h.push(k, r);
            h.ring(k, o);
        }
        drop(dec);
        let reg: Vec<Vec<Region>> = (h.regions(c.n, c.fps).into_iter().enumerate())
            .map(|(k, r)| r.into_iter().map(|x| c.turn(k, x)).collect())
            .collect();
        for (k, x, tier, set) in &ps {
            let (miss, w) = (!covered(&reg[*k], x) as usize, x.size.x * ppd);
            let bin = match w {
                ..50.0 => "30-50 px",
                ..80.0 => "50-80 px",
                _ => "80+ px",
            };
            for key in [format!("{set} {tier}"), format!("{set} {bin}")] {
                let e = by.entry(key).or_default();
                e[0] += 1;
                e[1] += miss;
            }
            all[0] += 1;
            all[1] += miss;
            if *tier != "C" {
                read[0] += 1;
                read[1] += miss;
            }
            if miss == 1 {
                let [y, p] = yaw_pitch(x.dir);
                eprintln!(
                    "  {name} frame {k}: {set} {tier} plate at yaw {y:.1} pitch {p:.1}, {w:.0} px wide, uncovered"
                );
            }
        }
    }
    for (k, [n, m]) in &by {
        eprintln!("{k}: {m} of {n} uncovered");
    }
    eprintln!(
        "all: {} of {} uncovered; readable: {} of {}",
        all[1], all[0], read[1], read[0]
    );
    assert!(
        all[0] > 0 && all[1] * 10 <= all[0] && read[1] * 10 <= read[0],
        "{} of {} labelled plates 30 px wide or more uncovered, {} of {} readable ones",
        all[1],
        all[0],
        read[1],
        read[0]
    );
}

/// The plate regions against flags set by eye on 41 clips (`flags_regions.txt`, `flags_marks.txt` in `X5_FIXTURES`,
/// from plates-train's scripts/flags_fx.py with the galleries' poses appended, never in git; `X5_FLAGS` = the folders
/// holding the clips, `:`-separated; skipped without either): plates searched as in `plates_rides` (every 3rd frame
/// within half a second of a flagged frame) and linked by `Hide`; the regions the export blurred in two galleries (a
/// line each: clip, frame, direction, width in degrees, 1 if flagged as holding no plate in every view showing it
/// whole, 0 if in none, the rest left out; the pose of the gallery's equirect, `plate`), still blurred where a region's
/// centre lies within 0.4 of their width; the readable plates marked as missed (clip, frame, direction, width and
/// height, pose). Fails if more than 10 % of the regions without a plate are still blurred, fewer than 90 % of the
/// others 30 px wide or more (at 7680; their box, without `Hide`'s growth of 1.5 and 1°) are, or a marked plate is
/// uncovered.
#[test]
fn plates_flags() {
    let Some(dirs) = std::env::var_os("X5_FLAGS") else {
        eprintln!("X5_FLAGS unset: skipped");
        return;
    };
    let fx = |f: &str| std::fs::read_to_string(fixtures().join(f));
    let (Ok(r), Ok(m)) = (fx("flags_regions.txt"), fx("flags_marks.txt")) else {
        eprintln!("no flags_*.txt in X5_FIXTURES: skipped");
        return;
    };
    let rows = |s: &'static str| s.lines().map(|l| l.split_whitespace().collect::<Vec<_>>());
    // per clip the regions, each `plate`'s line with its label for the height, and the marked plates
    let mut clips = BTreeMap::<&str, (Vec<(usize, Region, &str)>, Vec<(usize, Region)>)>::new();
    for v in rows(r.leak()) {
        (clips.entry(v[0]).or_default().0).push((v[1].parse().unwrap(), plate(&v, 7), v[6]));
    }
    for v in rows(m.leak()) {
        (clips.entry(v[0]).or_default().1).push((v[1].parse().unwrap(), plate(&v, 7)));
    }
    const W: u32 = 7680;
    let pmin = std::env::var("X5_PMIN").map_or(0.1, |v| v.parse().unwrap());
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let (mut wrong, mut big, mut missed) = ([0; 2], [0; 2], 0);
    for (name, (rs, ms)) in clips {
        let d = (std::env::split_paths(&dirs).find(|d| d.join(format!("{name}.insv")).exists()))
            .unwrap_or_else(|| panic!("{name}.insv in no folder of X5_FLAGS"));
        let c = clip(&d, name);
        let ks: BTreeSet<usize> = (rs.iter().map(|x| x.0))
            .chain(ms.iter().map(|x| x.0))
            .collect();
        let near = (c.fps / 2.0) as usize;
        let last = (ks.last().unwrap() + near).min(c.n - 1);
        let rig = Rig::sized(&g, &c, 3840, W);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut dec = Dec::sized(&g, &c, last + 1, 3840);
        let (mut h, mut n) = (Hide::plates(W), [0; 2]);
        for k in 0..=last {
            assert!(dec.next());
            if k % 3 != 0 || !ks.iter().any(|f| f.abs_diff(k) <= near) {
                continue;
            }
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
            let [r, o] = ai.plates(&pano, pmin, &ring(k / 3)).unwrap();
            n = [n[0] + 1, n[1] + r.len() + o.len()];
            h.push(k, r);
            h.ring(k, o);
        }
        drop(dec);
        eprintln!("{name}: {} frames searched, {} plates", n[0], n[1]);
        let reg = h.regions(c.n, c.fps);
        let at = |k: usize, w: Vec3| c.poses[k].q.inverse() * w;
        for (k, x, lab) in rs {
            let (p, w) = (at(k, x.dir), x.size.x);
            let on =
                (reg[k].iter()).any(|r| r.dir.angle_between(p).to_degrees() <= (0.4 * w).max(0.5));
            let e = match lab {
                "1" => &mut wrong,
                _ if (w - 1.0) / 1.5 * W as f32 / 360.0 >= 30.0 => &mut big,
                _ => continue,
            };
            e[0] += 1;
            e[1] += on as usize;
        }
        for (k, mut x) in ms {
            x.dir = at(k, x.dir);
            if !covered(&reg[k], &x) {
                missed += 1;
                eprintln!("  {name} frame {k}: marked plate uncovered");
            }
        }
    }
    eprintln!(
        "regions without a plate still blurred: {} of {}; plates 30 px wide or more still blurred: {} of {}; marked \
         plates uncovered: {missed}",
        wrong[1], wrong[0], big[1], big[0]
    );
    assert!(wrong[1] * 10 <= wrong[0] && big[1] * 10 >= big[0] * 9 && missed == 0);
}

/// Views to flag plates in by hand, the plates no detector proposes among them (`X5_VIEWS` = output folder,
/// `X5_VIEWS_LIST` = a file of lines `<footage dir> <clip> <frame>`; skipped without either): per listed frame 8 views
/// around the horizon (60° wide, 16:9, pitch −8°, yaw −180° to 135° every 45°) from the lenses, as
/// `<clip>_<frame>_<yaw>.png`, and per view in `views.jsonl` the regions the export would blur there (plates searched
/// on every 3rd frame within half a second, score ≥ 0.1 as the export, linked by `Hide`): each as its direction and
/// size, and as outline points 0..1 of the view (y down), with the pose of the frame's equirect (`q`, `Pose::q` x y z
/// w, which a flag's fixture line carries: `plates_flags`). Views already there are kept. For telling the wrong regions
/// from the right ones: `dets.txt`, a line per plate detection (clip, frame rate, frame, direction, width and height in
/// degrees, score; the ones only the ring found with the clip as `<clip>#r`), and `vehicles.jsonl`, the vehicles of each searched frame (direction, size, class, score).
#[test]
fn plate_views() {
    let (Some(out), Some(list)) = (
        std::env::var_os("X5_VIEWS").map(PathBuf::from),
        std::env::var_os("X5_VIEWS_LIST"),
    ) else {
        eprintln!("X5_VIEWS or X5_VIEWS_LIST unset: skipped");
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let s = std::fs::read_to_string(list).unwrap();
    let mut clips = BTreeMap::<(&str, &str), BTreeSet<usize>>::new();
    for l in s.lines() {
        let v: Vec<&str> = l.split_whitespace().collect();
        clips
            .entry((v[0], v[1]))
            .or_default()
            .insert(v[2].parse().unwrap());
    }
    const W: u32 = 7680;
    const PITCH: f32 = -8.0;
    const FOV: f32 = 60.0;
    let yaws = (0..8).map(|i| -180.0 + 45.0 * i as f32);
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let [mut log, mut det, mut veh] = ["views.jsonl", "dets.txt", "vehicles.jsonl"]
        .map(|f| std::fs::File::create(out.join(f)).unwrap());
    for ((dir, name), ks) in clips {
        let c = clip(Path::new(dir), name.to_string().leak());
        let near = (c.fps / 2.0) as usize;
        let last = (ks.last().unwrap() + near).min(c.n - 1);
        let rig = Rig::sized(&g, &c, 3840, W);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut dec = Dec::sized(&g, &c, last + 1, 3840);
        let mut h = Hide::plates(W);
        for k in 0..=last {
            assert!(dec.next());
            let (search, show) = (
                k % 3 == 0 && ks.iter().any(|&f| f.abs_diff(k) <= near),
                ks.contains(&k),
            );
            if !search && !show {
                continue;
            }
            rig.upload(&g, &dec.buf);
            if search {
                rig.stitch(&g, &c.poses[k]);
                let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
                // `Ai::plates` in its two steps, for the vehicles (0.1: its `VMIN`)
                let v = ai.detect(&pano, &sphere(), 0.1);
                let vs: Vec<String> = (v.iter().filter(|d| VEHICLES.contains(&d.cls)))
                    .map(|d| {
                        let (p, s) = d.on();
                        format!(
                            "[{:.5},{:.5},{:.5},{:.3},{:.3},{},{:.3}]",
                            p.x, p.y, p.z, s.x, s.y, d.cls, d.score
                        )
                    })
                    .collect();
                writeln!(
                    veh,
                    "{{\"clip\":\"{name}\",\"frame\":{k},\"v\":[{}]}}",
                    vs.join(",")
                )
                .unwrap();
                let [r, o] = ai
                    .plates_on(&pano, &plate_crops(&v), &ring(k / 3), 0.1)
                    .unwrap();
                // the ring's own as `<clip>#r`: linked apart (`Hide::ring`)
                for (x, t) in (r.iter().map(|x| (x, ""))).chain(o.iter().map(|x| (x, "#r"))) {
                    let (p, s) = x.on();
                    writeln!(
                        det,
                        "{name}{t} {:.5} {k} {:.5} {:.5} {:.5} {:.3} {:.3} {:.3}",
                        c.fps, p.x, p.y, p.z, s.x, s.y, x.score
                    )
                    .unwrap();
                }
                h.push(k, r);
                h.ring(k, o);
            }
            if show {
                for yaw in yaws.clone() {
                    let f = out.join(format!("{name}_{k:05}_{yaw:.0}.png"));
                    if f.exists() {
                        continue;
                    }
                    let v = View {
                        yaw,
                        pitch: PITCH,
                        fov: FOV,
                        ..Default::default()
                    };
                    png(&f, &rig.view(&g, &c.poses[k], &v), VW, VH);
                }
            }
        }
        drop(dec);
        let reg = h.regions(c.n, c.fps);
        for &k in &ks {
            for yaw in yaws.clone() {
                let cam = Cam::view(yaw, PITCH, 0.0, FOV, VW as f32 / VH as f32);
                let rs: Vec<String> = (reg[k].iter())
                    .filter_map(|r| {
                        let t = (r.size / 2.0).to_array().map(|a| a.to_radians().tan());
                        let e = Cam::new(r.dir, Vec3::Z, Vec2::new(t[0], t[1]));
                        let p: Vec<Vec2> = (0..48)
                            .filter_map(|i| {
                                let a = i as f32 * std::f32::consts::TAU / 48.0;
                                cam.px(e.ray(Vec2::from_angle(a)))
                            })
                            .map(|p| (p + 1.0) / 2.0)
                            .collect();
                        let seen = p.iter().any(|q| q.cmpge(Vec2::ZERO).all() && q.cmple(Vec2::ONE).all());
                        seen.then(|| {
                            let pts: Vec<String> =
                                p.iter().map(|q| format!("[{:.4},{:.4}]", q.x, q.y)).collect();
                            format!(
                                "{{\"dir\":[{:.5},{:.5},{:.5}],\"size\":[{:.3},{:.3}],\"pts\":[{}]}}",
                                r.dir.x,
                                r.dir.y,
                                r.dir.z,
                                r.size.x,
                                r.size.y,
                                pts.join(",")
                            )
                        })
                    })
                    .collect();
                let q = c.poses[k].q;
                writeln!(
                    log,
                    "{{\"file\":\"{name}_{k:05}_{yaw:.0}.png\",\"dir\":\"{dir}\",\"clip\":\"{name}\",\"frame\":{k},\"yaw\":{yaw},\
                     \"pitch\":{PITCH},\"fov\":{FOV},\"q\":[{},{},{},{}],\"regions\":[{}]}}",
                    q.x,
                    q.y,
                    q.z,
                    q.w,
                    rs.join(",")
                )
                .unwrap();
            }
        }
        eprintln!("{name}: {} frames", ks.len());
    }
}

/// Training crops for the plate detector (`X5_PLATE_DUMP` = output folder; skipped without): the clips named in
/// `X5_DUMP_CLIPS` (comma-separated, in `X5_SAMPLES`), every `X5_DUMP_EVERY`th frame (default 60) stitched as
/// `plates` does, each plate crop as the detector sees it (`<clip>_<frame>_<i>.ppm`, RGB) with its candidate boxes of
/// score ≥ 0.05 in `crops.jsonl` (crop pixels, the crop's direction and tangent extent, the pose of the equirect it was
/// cut from: `Pose::q` x y z w, which a label made from it carries, `plate`). With `X5_DUMP_LIST` (`plate_views`' list)
/// instead: the frames that test searches around the listed ones (within `X5_DUMP_NEAR` frames, default half a
/// second). Every 3rd frame is stitched as the export's search stitches it, dumped or not. With `X5_DUMP_RING` set
/// (mining the ring's hits) the ring's half (`ring`) is searched too, last on each frame (`"ring":true`), and of the
/// images only those of ring crops holding a box ≥ 0.1 (the export's) are written, and of every `X5_DUMP_EMPTY`th one holding none ≥ 0.05 (default 20): the
/// boxes of every crop go into `crops.jsonl` (`"img"`: whether its image was written).
#[test]
fn plate_dump() {
    let Some(out) = std::env::var_os("X5_PLATE_DUMP").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let every: usize = std::env::var("X5_DUMP_EVERY").map_or(60, |v| v.parse().unwrap());
    let empty: usize = std::env::var("X5_DUMP_EMPTY").map_or(20, |v| v.parse().unwrap());
    let mine = std::env::var_os("X5_DUMP_RING").is_some();
    let names = std::env::var("X5_DUMP_CLIPS").unwrap_or_default();
    let list = std::env::var_os("X5_DUMP_LIST").map(|l| std::fs::read_to_string(l).unwrap());
    // the frames listed of each clip: none = every `every`th
    let mut clips = BTreeMap::<(PathBuf, &str), BTreeSet<usize>>::new();
    match &list {
        Some(s) => {
            for l in s.lines() {
                let v: Vec<&str> = l.split_whitespace().collect();
                clips
                    .entry((v[0].into(), v[1]))
                    .or_default()
                    .insert(v[2].parse().unwrap());
            }
        }
        None => {
            let d = samples().unwrap();
            clips.extend(names.split(',').map(|n| ((d.clone(), n), BTreeSet::new())));
        }
    }
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let mut log = std::fs::File::create(out.join("crops.jsonl")).unwrap();
    for ((d, name), ks) in &clips {
        let c = clip(d, name.to_string().leak());
        let near =
            std::env::var("X5_DUMP_NEAR").map_or((c.fps / 2.0) as usize, |v| v.parse().unwrap());
        let last = (ks.last()).map_or(c.n - 1, |k| (k + near).min(c.n - 1));
        let rig = Rig::sized(&g, &c, 3840, 7680);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut dec = Dec::sized(&g, &c, last + 1, 3840);
        let (mut n, mut e) = (0, 0);
        for k in 0..=last {
            assert!(dec.next());
            let want = match ks.is_empty() {
                true => k % every == 0,
                false => k % 3 == 0 && ks.iter().any(|&f| f.abs_diff(k) <= near),
            };
            // the stitcher smooths its colour fit and flow over the frames it stitches: a crop is the export's only
            // after the same ones
            if !want && k % 3 != 0 {
                continue;
            }
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
            if !want {
                continue;
            }
            let rc = match mine {
                true => ring(k / 3),
                false => vec![],
            };
            let pi = ai.plate_inputs(&pano, 0.05, &rc).unwrap();
            let v = pi.len() - rc.len();
            for (i, (cam, bgr, b)) in pi.into_iter().enumerate() {
                let file = format!("{name}_{k:05}_{i:02}.ppm");
                let r = i >= v;
                let img = rc.is_empty()
                    || r && (b.iter().any(|x| x.1 >= 0.1)
                        || b.is_empty() && {
                            e += 1;
                            e % empty == 0
                        });
                if img {
                    let s = ((bgr.len() / 3) as f64).sqrt() as usize;
                    let mut ppm = format!("P6\n{s} {s}\n255\n").into_bytes();
                    ppm.extend(bgr.chunks(3).flat_map(|p| [p[2], p[1], p[0]]));
                    std::fs::write(out.join(&file), ppm).unwrap();
                }
                let boxes: Vec<String> = (b.iter())
                    .map(|(b, sc)| {
                        format!("[{:.1},{:.1},{:.1},{:.1},{sc:.3}]", b[0], b[1], b[2], b[3])
                    })
                    .collect();
                let q = c.poses[k].q;
                writeln!(
                    log,
                    "{{\"file\":\"{file}\",\"clip\":\"{name}\",\"frame\":{k},\"dir\":[{:.5},{:.5},{:.5}],\"ext\":[{:.5},{:.5}],\
                     \"boxes\":[{}],\"q\":[{},{},{},{}],\"ring\":{r},\"img\":{img}}}",
                    cam.f.x,
                    cam.f.y,
                    cam.f.z,
                    cam.ext.x,
                    cam.ext.y,
                    boxes.join(","),
                    q.x,
                    q.y,
                    q.z,
                    q.w
                )
                .unwrap();
                n += img as usize;
            }
        }
        eprintln!("{name}: {n} crops");
    }
}

/// The privacy pass's detections over whole clips, for review cards (`X5_DET_DUMP` = output folder; skipped without):
/// the clips of `X5_DUMP_CLIPS` (comma-separated, in `X5_RIDES`, else `X5_SAMPLES`), every 3rd frame (the first
/// `X5_FRAMES` only) stitched as `plates` does, plates (≥ 0.1) and faces (≥ 0.5) as the export finds them on its
/// 7680 equirect (`X5_STAB=off`: level, as an export's pass with stabilisation off searches); of faces, every one of
/// the first pass, the ones the second look drops too. `<clip>.txt`: the frame rate and count, then a line a
/// detection: `p` (`r`: only the ring found it) or `f`, frame, the equirect's pose (`Pose::q` x y z w), direction, width and height (degrees), score,
/// for faces the score the second look found it again with (-1: not, `Ai::faces` keeps the others); last `Hide`'s
/// plate and face tracks (faces: `Hide::looked`). Written at the end: a clip with one is done. Logged per clip: the
/// time `Ai::plates` takes a searched frame (vehicle detection and plate search; the first clip of a process warms up).
#[test]
fn det_dump() {
    let Some(out) = std::env::var_os("X5_DET_DUMP").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let d = (std::env::var_os("X5_RIDES").map(PathBuf::from))
        .or_else(samples)
        .unwrap();
    let cap: usize = std::env::var("X5_FRAMES").map_or(usize::MAX, |v| v.parse().unwrap());
    const W: u32 = 7680;
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let ft = face_tiles();
    let names = std::env::var("X5_DUMP_CLIPS").unwrap_or_default();
    for name in names.split(',').filter(|n| !n.is_empty()) {
        let f = out.join(format!("{name}.txt"));
        if f.exists() {
            continue;
        }
        let c = clip(&d, name.to_string().leak());
        let n = c.n.min(cap);
        let rig = Rig::sized(&g, &c, 3840, W);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut dec = Dec::sized(&g, &c, n, 3840);
        let (mut s, mut h, mut m, mut tp, t) = (
            vec![],
            [Hide::plates(W), Hide::new()],
            [0; 2],
            vec![],
            Instant::now(),
        );
        writeln!(s, "{} {n}", c.fps).unwrap();
        for k in 0..n {
            assert!(dec.next());
            if k % 3 != 0 {
                continue;
            }
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
            let q = c.poses[k].q;
            let tk = Instant::now();
            let [pl, po] = ai.plates(&pano, 0.1, &ring(k / 3)).unwrap();
            tp.push(tk.elapsed().as_secs_f64() * 1e3);
            let fl = ai.looked(&pano, &ft, 0.5).unwrap();
            let all = (pl.iter().map(|x| ("p", x, String::new())))
                .chain(po.iter().map(|x| ("r", x, String::new())))
                .chain(
                    fl.iter()
                        .map(|(x, a)| ("f", x, format!(" {:.4}", a.unwrap_or(-1.0)))),
                );
            for (t, x, a) in all {
                writeln!(
                    s,
                    "{t} {k} {} {} {} {} {:.6} {:.6} {:.6} {:.4} {:.4} {:.4}{a}",
                    q.x, q.y, q.z, q.w, x.dir.x, x.dir.y, x.dir.z, x.size.x, x.size.y, x.score
                )
                .unwrap();
            }
            m = [m[0] + pl.len() + po.len(), m[1] + fl.len()];
            h[0].push(k, pl);
            h[0].ring(k, po);
            h[1].looked(k, fl);
        }
        drop(dec);
        let tr = h.each_ref().map(|h| h.tracks(c.fps).len());
        writeln!(s, "tracks {} {}", tr[0], tr[1]).unwrap();
        std::fs::write(out.join(format!("{name}.part")), s).unwrap();
        std::fs::rename(out.join(format!("{name}.part")), f).unwrap();
        let (p50, p95, _) = pct(&mut tp);
        eprintln!(
            "{name}: {} frames searched, {} plates ({} tracks hidden), {} faces ({} tracks), {:.0} s; vehicles and \
             plates {p50:.1} ms a searched frame (median, p95 {p95:.1})",
            n.div_ceil(3),
            m[0],
            tr[0],
            m[1],
            tr[1],
            t.elapsed().as_secs_f64()
        );
    }
}

/// Camera `c`'s view of equirect `e` (RGBA, `w` × `w` / 2, the stitcher's layout) at `s` pixels, RGB, sampled as
/// `crop.wgsl` samples it for the networks (a box of taps an output pixel, bilinear, the columns wrapping): a face tile
/// drawn here is the one YuNet saw, which `Ai` hands out for plates only (`plate_inputs`).
fn draw(e: &[u8], w: usize, c: &Cam, s: [usize; 2]) -> Vec<u8> {
    use std::f32::consts::{PI, TAU};
    let (h, sz) = (w / 2, Vec2::new(s[0] as f32, s[1] as f32));
    let k = ((2.0 * c.ext / sz).max_element() * w as f32 / TAU)
        .ceil()
        .clamp(1.0, 4.0) as usize;
    let v = |x: usize, y: usize| {
        let p = &e[(y * w + x % w) * 4..];
        Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32)
    };
    let mut o = Vec::with_capacity(s[0] * s[1] * 3);
    for y in 0..s[1] {
        for x in 0..s[0] {
            let mut a = Vec3::ZERO;
            for t in 0..k * k {
                let d = (Vec2::new((t % k) as f32, (t / k) as f32) + 0.5) / k as f32;
                let r = c.ray((Vec2::new(x as f32, y as f32) + d) / sz * 2.0 - 1.0);
                let p = Vec2::new(
                    (-r.y).atan2(r.x) / TAU * w as f32,
                    r.z.clamp(-1.0, 1.0).acos() / PI * (h - 1) as f32,
                );
                let f = p - p.floor();
                let x0 = (p.x.floor() as i64).rem_euclid(w as i64) as usize;
                let (y0, y1) = ((p.y as usize).min(h - 1), (p.y as usize + 1).min(h - 1));
                a += (v(x0, y0).lerp(v(x0 + 1, y0), f.x))
                    .lerp(v(x0, y1).lerp(v(x0 + 1, y1), f.x), f.y);
            }
            o.extend((a / (k * k) as f32).to_array().map(|v| v.round() as u8));
        }
    }
    o
}

/// The box (x0, y0, x1, y1 in −1..1) that `Cam::boxed` turns into `r`'s centre and size on `c`.
fn unbox(c: &Cam, r: &Region) -> [f32; 4] {
    let m = c.px(r.dir).unwrap();
    let half = |e: Vec2, deg: f32| {
        let (mut a, mut b) = (0.0f32, 4.0f32);
        for _ in 0..40 {
            let h = (a + b) / 2.0;
            match c
                .ray(m - h * e)
                .angle_between(c.ray(m + h * e))
                .to_degrees()
                < deg
            {
                true => a = h,
                false => b = h,
            }
        }
        (a + b) / 2.0
    };
    let h = Vec2::new(half(Vec2::X, r.size.x), half(Vec2::Y, r.size.y));
    [m.x - h.x, m.y - h.y, m.x + h.x, m.y + h.y]
}

fn ppm(f: &Path, rgb: &[u8], w: usize, h: usize) {
    let mut p = format!("P6\n{w} {h}\n255\n").into_bytes();
    p.extend(rgb);
    std::fs::write(f, p).unwrap();
}

/// Review cards of `det_dump`'s detections (`X5_DET_CARDS` = output folder, `X5_CARDS_LIST` = a file of lines `<id>
/// <p|f> <clip> <frame>` and the detection's direction, width, height and score as `det_dump` wrote them; skipped
/// without either): the frames stitched again as there and the detection found again where the detector saw it, a plate
/// among `Ai::plate_inputs`' crops, a face among the first pass's faces (one the second look drops too) on the face
/// tiles searched one at a time. Per card `<id>_in.ppm`, the detector's input (the plate crop as `plate_inputs` gives
/// it, the face tile as `draw` draws it), and `<id>_cx.ppm`, a wider view around it; in `cards.jsonl` the box in the
/// input's pixels, its outline in the wider view, the input's camera (and tile), the score it was found again with (-1:
/// not found, `det_dump`'s box kept), how far the box lies from `det_dump`'s (degrees) and, for plates, `draw`'s mean
/// difference from the crop the detector saw.
#[test]
fn det_cards() {
    let (Some(out), Some(list)) = (
        std::env::var_os("X5_DET_CARDS").map(PathBuf::from),
        std::env::var_os("X5_CARDS_LIST"),
    ) else {
        eprintln!("X5_DET_CARDS or X5_CARDS_LIST unset: skipped");
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let d = (std::env::var_os("X5_RIDES").map(PathBuf::from))
        .or_else(samples)
        .unwrap();
    let s = std::fs::read_to_string(list).unwrap();
    let mut clips = BTreeMap::<&str, BTreeMap<usize, Vec<(&str, bool, Region)>>>::new();
    for l in s.lines() {
        let v: Vec<&str> = l.split_whitespace().collect();
        let x = |i: usize| v[i].parse::<f32>().unwrap();
        let r = Region {
            dir: Vec3::new(x(4), x(5), x(6)).normalize(),
            size: Vec2::new(x(7), x(8)),
            score: x(9),
            up: Vec3::Z,
        };
        (clips.entry(v[2]).or_default())
            .entry(v[3].parse().unwrap())
            .or_default()
            .push((v[0], v[1] == "p", r));
    }
    const W: u32 = 7680;
    const CX: [usize; 2] = [768, 432];
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let ft = face_tiles();
    let mut log = std::fs::File::create(out.join("cards.jsonl")).unwrap();
    let js = |v: &[f32]| (v.iter().map(|x| format!("{x:.6}")).collect::<Vec<_>>()).join(",");
    for (name, ks) in &clips {
        let c = clip(&d, name.to_string().leak());
        let last = *ks.keys().last().unwrap();
        let rig = Rig::sized(&g, &c, 3840, W);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut dec = Dec::sized(&g, &c, last + 1, 3840);
        for k in 0..=last {
            assert!(dec.next());
            // every frame det_dump stitched: the stitcher smooths its colour fit and flow over the frames it stitches
            if k % 3 != 0 {
                continue;
            }
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
            let Some(cs) = ks.get(&k) else { continue };
            let e = stitch::read_texture(&g.dev, &g.q, &rig.st.out);
            let pi = match cs.iter().any(|x| x.1) {
                true => ai.plate_inputs(&pano, 0.1, &ring(k / 3)).unwrap(),
                false => vec![],
            };
            let fs: Vec<Vec<Region>> = match cs.iter().any(|x| !x.1) {
                true => (ft.iter())
                    .map(|t| {
                        (ai.looked(&pano, std::slice::from_ref(t), 0.5)
                            .unwrap()
                            .into_iter())
                        .map(|x| x.0)
                        .collect()
                    })
                    .collect(),
                false => vec![],
            };
            for (id, pl, r) in cs {
                let far = |x: &Region| {
                    x.dir.angle_between(r.dir).to_degrees() + (x.score - r.score).abs()
                };
                let on = |c: &Cam, b: &([f32; 4], f32)| {
                    let (dir, size) = c.boxed(b.0.map(|v| 2.0 * v / 256.0 - 1.0));
                    Region {
                        dir,
                        size,
                        score: b.1,
                        up: Vec3::Z,
                    }
                };
                let px = |b: [f32; 4], s: f32| b.map(|v| (v + 1.0) / 2.0 * s);
                // `r`'s box on `c` (−1..1), if inside it
                let fit = |c: &Cam| {
                    (c.f.dot(r.dir) > 0.3)
                        .then(|| unbox(c, r))
                        .filter(|b| b.iter().all(|v| v.abs() < 0.98))
                };
                // the detector's input (camera, side, RGB), the box on it (pixels), the score found again (-1: not
                // found; scores move a little from process to process, so one near the threshold can be gone: then
                // det_dump's box on the input holding it finest, the plate crop of the fewest degrees, the face tile
                // with it nearest the centre), the face tile, `draw`'s difference
                let (cam, side, img, b, s2, tile, diff) = if *pl {
                    let m = (pi.iter())
                        .flat_map(|(c, i, bs)| bs.iter().map(move |b| (c, i, b)))
                        .min_by(|x, y| far(&on(x.0, x.2)).total_cmp(&far(&on(y.0, y.2))))
                        .filter(|x| far(&on(x.0, x.2)) < 0.5);
                    let Some((cam, bgr, b, s2)) =
                        m.map(|(c, i, b)| (c, i, b.0, b.1)).or_else(|| {
                            (pi.iter())
                                .filter_map(|(c, i, _)| Some((c, i, px(fit(c)?, 256.0), -1.0)))
                                .min_by(|x, y| x.0.ext.x.total_cmp(&y.0.ext.x))
                        })
                    else {
                        eprintln!("{id}: frame {k}: the plate on no crop, left out");
                        continue;
                    };
                    let rgb: Vec<u8> = bgr.chunks(3).flat_map(|p| [p[2], p[1], p[0]]).collect();
                    let l = draw(&e, W as usize, cam, [256; 2]);
                    let diff = (l.iter().zip(&rgb))
                        .map(|(a, b)| a.abs_diff(*b) as f64)
                        .sum::<f64>()
                        / rgb.len() as f64;
                    (*cam, 256, rgb, b, s2, -1, diff)
                } else {
                    let m = (fs.iter().enumerate())
                        .flat_map(|(t, xs)| xs.iter().map(move |x| (t, x)))
                        .min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
                        .filter(|(_, x)| far(x) < 0.5);
                    let mid = |b: &[f32; 4]| (b[0] + b[2]).abs().max((b[1] + b[3]).abs());
                    let Some((t, b, s2)) =
                        m.map(|(t, x)| (t, unbox(&ft[t], x), x.score)).or_else(|| {
                            (0..ft.len())
                                .filter_map(|t| Some((t, fit(&ft[t])?, -1.0)))
                                .min_by(|x, y| mid(&x.1).total_cmp(&mid(&y.1)))
                        })
                    else {
                        eprintln!("{id}: frame {k}: the face on no tile, left out");
                        continue;
                    };
                    let img = draw(&e, W as usize, &ft[t], [640; 2]);
                    (ft[t], 640, img, px(b, 640.0), s2, t as i32, -1.0)
                };
                let off = (cam.boxed(b.map(|v| 2.0 * v / side as f32 - 1.0)).0)
                    .angle_between(r.dir)
                    .to_degrees();
                // three crops wide around a plate; around a face eight faces, fewer for the rider's own hands and face
                let fov = match pl {
                    true => (6.0 * cam.ext.x.atan().to_degrees()).clamp(40.0, 100.0),
                    false => (r.size.max_element() * 8.0)
                        .min(r.size.max_element() * 2.5 + 35.0)
                        .clamp(16.0, 120.0),
                };
                let t = (fov / 2.0f32).to_radians().tan();
                let cx = Cam::new(
                    r.dir,
                    Vec3::Z,
                    Vec2::new(t, t * CX[1] as f32 / CX[0] as f32),
                );
                let n = b.map(|v| 2.0 * v / side as f32 - 1.0);
                let cn = [(n[0], n[1]), (n[2], n[1]), (n[2], n[3]), (n[0], n[3])].map(Vec2::from);
                let edge = |i: usize| cn[i / 16].lerp(cn[(i / 16 + 1) % 4], (i % 16) as f32 / 16.0);
                let pts: Vec<String> = (0..64)
                    .filter_map(|i| cx.px(cam.ray(edge(i))))
                    .map(|p| (p + 1.0) / 2.0 * Vec2::new(CX[0] as f32, CX[1] as f32))
                    .map(|p| format!("[{:.1},{:.1}]", p.x, p.y))
                    .collect();
                ppm(&out.join(format!("{id}_in.ppm")), &img, side, side);
                ppm(
                    &out.join(format!("{id}_cx.ppm")),
                    &draw(&e, W as usize, &cx, CX),
                    CX[0],
                    CX[1],
                );
                let q = c.poses[k].q;
                writeln!(
                    log,
                    "{{\"id\":\"{id}\",\"kind\":\"{}\",\"clip\":\"{name}\",\"frame\":{k},\"q\":[{}],\"dir\":[{}],\
                     \"size\":[{}],\"score\":{},\"side\":{side},\"box\":[{}],\"cam\":{{\"f\":[{}],\"r\":[{}],\"u\":[{}],\
                     \"ext\":[{}]}},\"tile\":{tile},\"fov\":{fov:.2},\"pts\":[{}],\"off\":{off:.4},\"found\":{s2:.4},\
                     \"diff\":{diff:.3}}}",
                    ["f", "p"][*pl as usize],
                    js(&q.to_array()),
                    js(&r.dir.to_array()),
                    js(&r.size.to_array()),
                    r.score,
                    js(&b),
                    js(&cam.f.to_array()),
                    js(&cam.r.to_array()),
                    js(&cam.u.to_array()),
                    js(&cam.ext.to_array()),
                    pts.join(",")
                )
                .unwrap();
            }
        }
        eprintln!("{name}: {} cards", ks.values().map(Vec::len).sum::<usize>());
    }
}

/// The faces `Ai::faces` keeps of `det_dump`'s (`X5_FACE_CHECK` = output folder, `X5_DET_DUMP` = det_dump's folder,
/// the clips of `X5_DUMP_CLIPS` in `X5_RIDES`; skipped without either): every 3rd frame stitched as there, the faces
/// searched again (≥ 0.5) on the frames with faces in the dump. `<clip>.txt`: a line a face kept, frame, direction,
/// width, height, score; last the wall time of the searches (s) and the faces in the dump on those frames.
#[test]
fn face_check() {
    let (Some(out), Some(dump)) = (
        std::env::var_os("X5_FACE_CHECK").map(PathBuf::from),
        std::env::var_os("X5_DET_DUMP").map(PathBuf::from),
    ) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let d = (std::env::var_os("X5_RIDES").map(PathBuf::from))
        .or_else(samples)
        .unwrap();
    const W: u32 = 7680;
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let ft = face_tiles();
    let names = std::env::var("X5_DUMP_CLIPS").unwrap_or_default();
    for name in names.split(',').filter(|n| !n.is_empty()) {
        let f = out.join(format!("{name}.txt"));
        if f.exists() {
            continue;
        }
        let mut want = BTreeMap::<usize, usize>::new();
        for l in std::fs::read_to_string(dump.join(format!("{name}.txt")))
            .unwrap()
            .lines()
            .filter(|l| l.starts_with("f "))
        {
            *want
                .entry(l.split(' ').nth(1).unwrap().parse().unwrap())
                .or_default() += 1;
        }
        let Some(&last) = want.keys().last() else {
            continue;
        };
        let c = clip(&d, name.to_string().leak());
        let rig = Rig::sized(&g, &c, 3840, W);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut dec = Dec::sized(&g, &c, last + 1, 3840);
        let (mut s, mut t, mut n) = (vec![], 0.0, 0);
        for k in 0..=last {
            assert!(dec.next());
            if k % 3 != 0 {
                continue;
            }
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let _ = g.dev.poll(wgpu::PollType::wait_indefinitely());
            if !want.contains_key(&k) {
                continue;
            }
            let t0 = Instant::now();
            let fs = ai.faces(&pano, &ft, 0.5).unwrap();
            t += t0.elapsed().as_secs_f64();
            n += fs.len();
            for x in fs {
                writeln!(
                    s,
                    "{k} {:.6} {:.6} {:.6} {:.4} {:.4} {:.4}",
                    x.dir.x, x.dir.y, x.dir.z, x.size.x, x.size.y, x.score
                )
                .unwrap();
            }
        }
        drop(dec);
        let m: usize = want.values().sum();
        writeln!(s, "time {t:.3} dump {m}").unwrap();
        std::fs::write(&f, s).unwrap();
        eprintln!(
            "{name}: {} frames searched, {m} faces in the dump, {n} kept, {t:.1} s",
            want.len()
        );
    }
}

/// Highlights and auto edit on the sample clips (`X5_HIGH`, default all three): every 10th frame the detector over
/// `sphere()` (auto framing and people), faces and a thumbnail (visual change); camera motion from the gyro, audio
/// from the AAC track. Prints the signals of each pick, checks the timeline with crate edit (`Timeline::check`, a
/// `Project` over it) and renders each highlight's first, middle and last frame through the timeline's view
/// (`<clip>_high_<i>_<k>.png`) to look at.
#[test]
fn highlights() {
    let Some(d) = samples() else { return };
    if no_cf_home() {
        return;
    }
    let names = std::env::var("X5_HIGH").unwrap_or_else(|_| "v635,v606,v627".into());
    let g = gpu();
    let mut ai = Ai::new(&g.inst, &g.ad, &g.dev, &g.q).unwrap();
    let (ft, st) = (face_tiles(), sphere());
    for name in names.split(',') {
        let name: &'static str = match name {
            "v635" => "v635",
            "v606" => "v606",
            _ => "v627",
        };
        let c = clip(&d, name);
        let m = media::mp4::Mp4::open(&c.path).unwrap();
        let vt = &m.tracks[0];
        let fps = edit::Rate {
            num: vt.timescale,
            den: vt.samples[0].dur,
        };
        let n = c.n;
        let dur = n as f64 * fps.t(1);
        let rig = Rig::new(&g, &c);
        let pano = ai.pano(&rig.st.out.create_view(&Default::default()));
        let mut sc = Scorer::new(dur);
        let mut fm = Framer::new(VW as f32 / VH as f32);
        let mut dec = Dec::new(&g, &c, n);
        let t0 = Instant::now();
        for k in 0..n {
            assert!(dec.next());
            if k % 10 != 0 {
                continue;
            }
            rig.upload(&g, &dec.buf);
            rig.stitch(&g, &c.poses[k]);
            let t = fps.t(k as u64);
            let ds = ai.detect(&pano, &st, 0.3);
            let fs = ai.faces(&pano, &ft, 0.6).unwrap();
            sc.people(t, &ds, &fs);
            sc.frame(t, ai.thumb(&pano).unwrap());
            fm.push(k, ds);
        }
        drop(dec);
        let tr = Trailer::open(&c.path).unwrap();
        let ex = tr.frames(insv::EXPOSURE).unwrap();
        let tk = stab::Track::new(&tr.imu().unwrap(), stab::KP, stab::KI);
        sc.gyro(&tk, ex[0].t as f64 * 1e-6 - 0.5 * ex[0].time + stab::OFFSET);
        sc.audio(&c.path).unwrap();
        let total = (0.3 * dur).max(2.0);
        let hs = sc.pick(total);
        let sig = sc.signals();
        let score = sc.score();
        eprintln!(
            "{name}: {dur:.1} s analysed in {:.1} s; {} highlights for {total:.1} s:",
            t0.elapsed().as_secs_f64(),
            hs.len()
        );
        let mean = |a: f64, b: f64, f: &dyn Fn(usize) -> f32| {
            let r = (a / track::BIN) as usize..((b / track::BIN).ceil() as usize).min(sig.len());
            r.clone().map(f).sum::<f32>() / r.len().max(1) as f32
        };
        let names = ["motion", "change", "people", "audio"];
        eprintln!(
            "  clip mean: score {:.2}, {}",
            mean(0.0, dur, &|i| score[i]),
            (0..4)
                .map(|s| format!("{} {:.2}", names[s], mean(0.0, dur, &|i| sig[i][s])))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for h in &hs {
            eprintln!(
                "  {:5.1}–{:5.1} s: score {:.2}, {}",
                h.a,
                h.b,
                h.score,
                (0..4)
                    .map(|s| format!("{} {:.2}", names[s], mean(h.a, h.b, &|i| sig[i][s])))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        let _ = Sig::Motion;
        let path = fm.path(n, c.fps);
        let tl = track::timeline(
            &c.path.display().to_string(),
            dur,
            fps,
            fps.num as f64 / fps.den as f64,
            &hs,
            &path,
        )
        .unwrap();
        tl.check().unwrap();
        let tl = edit::Project::with(tl).unwrap().tl().clone();
        let total_out = tl.dur();
        eprintln!(
            "  timeline: {} clips, {} frames ({total_out:.2} s), {} view keys, {} decode runs; checks pass",
            tl.clips.len(),
            tl.len(),
            tl.clips.iter().map(|c| c.view.len()).sum::<usize>(),
            tl.segs().len()
        );
        assert_eq!(tl.clips.len(), hs.len());
        assert!((total_out - hs.iter().map(|h| h.b - h.a).sum::<f64>()).abs() < 0.1);
        // the frames to look at: each clip's first, middle and last output frame, rendered from the source frame the
        // timeline shows with its view
        let mut want: Vec<(u64, usize, usize)> = vec![];
        for i in 0..tl.clips.len() {
            let r = tl.frames(i);
            for o in [r.start, (r.start + r.end) / 2, r.end - 1] {
                let e = tl.frame(o).unwrap();
                want.push((
                    o,
                    i,
                    ((e.src * fps.num as f64 / fps.den as f64).round() as usize).min(n - 1),
                ));
            }
        }
        let last = want.iter().map(|w| w.2).max().unwrap();
        let mut dec = Dec::new(&g, &c, last + 1);
        for k in 0..=last {
            assert!(dec.next());
            for &(o, i, _) in want.iter().filter(|w| w.2 == k) {
                rig.upload(&g, &dec.buf);
                let v = tl.frame(o).unwrap().view;
                let [yaw, pitch, roll] = v.ypr();
                let view = View {
                    yaw,
                    pitch,
                    roll,
                    fov: v.fov,
                    ..Default::default()
                };
                let px = rig.view(&g, &c.poses[k], &view);
                png(
                    &fixtures().join(format!("{name}_high_{i}_{k}.png")),
                    &px,
                    VW,
                    VH,
                );
            }
        }
    }
}

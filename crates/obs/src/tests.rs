#[cfg(target_os = "linux")]
use crate::drm::*;
use crate::{ffi::*, *};
#[cfg(not(windows))]
use std::{mem::offset_of, process::Command};

#[cfg(windows)]
pub mod win;

/// simde's SSE2 as far as libobs's vec3.h and vec4.h use it, in clang vector extensions: they type-check, nothing runs.
#[cfg(target_os = "macos")]
const SSE2: &str = "typedef float __m128 __attribute__((__vector_size__(16), __aligned__(16)));
#define _MM_SHUFFLE(z, y, x, w) 0
#define _mm_add_ps(a, b) ((a) + (b))
#define _mm_sub_ps(a, b) ((a) - (b))
#define _mm_mul_ps(a, b) ((a) * (b))
#define _mm_div_ps(a, b) ((a) / (b))
#define _mm_min_ps(a, b) (a)
#define _mm_max_ps(a, b) (a)
#define _mm_movehl_ps(a, b) (a)
#define _mm_shuffle_ps(a, b, i) (a)
#define _mm_set1_ps(f) ((__m128){(f), (f), (f), (f)})
#define _mm_set_ps(d, c, b, a) ((__m128){(a), (b), (c), (d)})
#define _mm_setzero_ps() ((__m128){0, 0, 0, 0})
";

/// Every layout, offset and constant the FFI relies on, as (C expression, our value): a C program built against
/// libobs's headers (Linux: the installed ones and the kernel's; macOS: obs-studio's source in `X5_OBS_SRC`, its
/// `libobs` directory, since OBS.app ships none) prints the expressions, and they must match; the API version we
/// declare must be one that libobs loads (`obs_open_module`: its major.minor no newer than libobs'), on macOS 33 or
/// later. Not on Windows: neither a C compiler nor the headers are at hand there; Linux checks its constants.
#[cfg(not(windows))]
#[test]
fn layout() {
    #[cfg(target_os = "macos")]
    let Some(src) = std::env::var_os("X5_OBS_SRC") else {
        println!("X5_OBS_SRC (obs-studio 33.0.3's libobs directory) not set; skipped");
        return;
    };
    type I = SourceInfo;
    let p = size_of::<usize>();
    let si = |f: &str| format!("offsetof(struct obs_source_info, {f})");
    let mut t: Vec<(String, u64)> = [
        ("id", offset_of!(I, id)),
        ("type", offset_of!(I, ty)),
        ("output_flags", offset_of!(I, output_flags)),
        ("get_name", offset_of!(I, get_name)),
        ("create", offset_of!(I, create)),
        ("destroy", offset_of!(I, destroy)),
        ("get_width", offset_of!(I, get_width)),
        ("get_height", offset_of!(I, get_height)),
        ("get_defaults", offset_of!(I, get_defaults)),
        ("get_properties", offset_of!(I, get_properties)),
        ("update", offset_of!(I, update)),
        ("activate", offset_of!(I, activate)),
        ("deactivate", offset_of!(I, deactivate)),
        ("show", offset_of!(I, show)),
        ("hide", offset_of!(I, hide)),
        ("video_tick", offset_of!(I, video_tick)),
        ("video_render", offset_of!(I, video_render)),
        ("filter_video", offset_of!(I, _b)),
        ("filter_remove", offset_of!(I, _b) + 10 * p),
        ("type_data", offset_of!(I, type_data)),
        ("free_type_data", offset_of!(I, free_type_data)),
        ("audio_render", offset_of!(I, _c)),
        ("audio_mix", offset_of!(I, _c) + 6 * p),
        ("icon_type", offset_of!(I, icon_type)),
        // what obs_register_source_s copies ends where the next field starts
        ("media_play_pause", size_of::<I>()),
    ]
    .into_iter()
    .map(|(f, v)| (si(f), v as u64))
    .collect();
    let a = |f: &str| format!("offsetof(struct obs_source_audio, {f})");
    for (e, v) in [
        (a("data"), offset_of!(Audio, data)),
        (a("frames"), offset_of!(Audio, frames)),
        (a("speakers"), offset_of!(Audio, speakers)),
        (a("format"), offset_of!(Audio, format)),
        (a("samples_per_sec"), offset_of!(Audio, samples_per_sec)),
        (a("timestamp"), offset_of!(Audio, timestamp)),
        ("sizeof(struct obs_source_audio)".into(), size_of::<Audio>()),
        ("MAX_AV_PLANES".into(), 8),
    ] {
        t.push((e, v as u64));
    }
    #[cfg(target_os = "linux")]
    for (e, v) in [
        ("sizeof(struct vec4)".into(), size_of::<Vec4>()),
        ("_Alignof(struct vec4)".into(), align_of::<Vec4>()),
        ("sizeof(struct drm_get_cap)".into(), size_of::<Cap>()),
        (
            "sizeof(struct drm_syncobj_create)".into(),
            size_of::<Create>(),
        ),
        (
            "sizeof(struct drm_syncobj_destroy)".into(),
            size_of::<Create>(),
        ),
        (
            "sizeof(struct drm_syncobj_handle)".into(),
            size_of::<Handle>(),
        ),
        (
            "offsetof(struct drm_syncobj_handle, fd)".into(),
            offset_of!(Handle, fd),
        ),
        (
            "offsetof(struct drm_syncobj_handle, point)".into(),
            offset_of!(Handle, point),
        ),
        (
            "sizeof(struct drm_syncobj_timeline_wait)".into(),
            size_of::<Wait>(),
        ),
        (
            "offsetof(struct drm_syncobj_timeline_wait, timeout_nsec)".into(),
            offset_of!(Wait, timeout_nsec),
        ),
        (
            "offsetof(struct drm_syncobj_timeline_wait, count_handles)".into(),
            offset_of!(Wait, count_handles),
        ),
        (
            "offsetof(struct drm_syncobj_timeline_wait, deadline_nsec)".into(),
            offset_of!(Wait, deadline_nsec),
        ),
    ] {
        t.push((e, v as u64));
    }
    for (e, v) in [
        ("OBS_SOURCE_TYPE_INPUT", OBS_SOURCE_TYPE_INPUT as u64),
        ("OBS_SOURCE_VIDEO", OBS_SOURCE_VIDEO as u64),
        ("OBS_SOURCE_AUDIO", OBS_SOURCE_AUDIO as u64),
        ("OBS_SOURCE_CUSTOM_DRAW", OBS_SOURCE_CUSTOM_DRAW as u64),
        ("OBS_ICON_TYPE_CAMERA", OBS_ICON_TYPE_CAMERA as u64),
        ("OBS_COMBO_TYPE_LIST", OBS_COMBO_TYPE_LIST as u64),
        ("OBS_COMBO_FORMAT_STRING", OBS_COMBO_FORMAT_STRING as u64),
        ("OBS_TEXT_DEFAULT", OBS_TEXT_DEFAULT as u64),
        ("OBS_TEXT_INFO", OBS_TEXT_INFO as u64),
        ("OBS_EFFECT_DEFAULT", OBS_EFFECT_DEFAULT as u64),
        ("AUDIO_FORMAT_FLOAT", AUDIO_FORMAT_FLOAT as u64),
        // channel count = speaker layout for the counts the plugin passes
        ("SPEAKERS_MONO", 1),
        ("SPEAKERS_STEREO", 2),
        ("SPEAKERS_2POINT1", 3),
        ("SPEAKERS_4POINT0", 4),
        ("SPEAKERS_4POINT1", 5),
        ("SPEAKERS_5POINT1", 6),
        ("SPEAKERS_7POINT1", 8),
        ("LOG_WARNING", LOG_WARNING as u64),
        ("LOG_INFO", LOG_INFO as u64),
        ("LIBOBS_API_VER", LIBOBS_API_VER as u64),
    ] {
        t.push((e.into(), v));
    }
    #[cfg(target_os = "linux")]
    for (e, v) in [
        ("GS_R8", GS_R8 as u64),
        ("GS_RGBA", GS_RGBA as u64),
        ("GS_BGRA", GS_BGRA as u64),
        ("GS_R8G8", GS_R8G8 as u64),
        ("DRM_FORMAT_ABGR8888", AB24 as u64),
        ("DRM_FORMAT_ARGB8888", AR24 as u64),
        ("DRM_FORMAT_NV12", NV12 as u64),
        ("DRM_FORMAT_R8", R8 as u64),
        ("DRM_FORMAT_GR88", GR88 as u64),
        ("DRM_FORMAT_MOD_INVALID", MOD_INVALID),
        ("DRM_FORMAT_MOD_LINEAR", proto::MOD_LINEAR),
        ("DRM_CAP_SYNCOBJ_TIMELINE", CAP_SYNCOBJ_TIMELINE),
        ("DRM_IOCTL_GET_CAP", GET_CAP),
        ("DRM_IOCTL_SYNCOBJ_CREATE", CREATE),
        ("DRM_IOCTL_SYNCOBJ_DESTROY", DESTROY),
        ("DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD", HANDLE_TO_FD),
        ("DRM_IOCTL_SYNCOBJ_TIMELINE_WAIT", TIMELINE_WAIT),
    ] {
        t.push((e.into(), v));
    }
    for (e, v) in [
        ("GS_DEVICE_DIRECT3D_11", GS_DEVICE_DIRECT3D_11 as u64),
        ("GS_BGRA_UNORM", GS_BGRA_UNORM as u64),
    ] {
        t.push((e.into(), v));
    }
    #[cfg(target_os = "macos")]
    for (e, v) in [
        ("OBS_EFFECT_DEFAULT_RECT", OBS_EFFECT_DEFAULT_RECT as u64),
        ("GS_DEVICE_OPENGL", GS_DEVICE_OPENGL as u64),
        ("GS_DEVICE_METAL", GS_DEVICE_METAL as u64),
        ("kCVPixelFormatType_32BGRA", mac::BGRA as u64),
    ] {
        t.push((e.into(), v));
    }
    let dir = std::env::temp_dir().join(format!("x5desk-obs-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(target_os = "linux")]
    let (inc, h) = (
        ["-I/usr/include/obs"],
        "#include <graphics/vec4.h>\n#include <drm/drm.h>\n#include <drm/drm_fourcc.h>\n",
    );
    // OBS's build provides simde (obs-deps, which sse-intrin.h takes SSE from on arm64) and generates obsconfig.h
    // (install paths): stand-ins in `dir` just good enough for the headers to parse. No value checked here depends on
    // them (struct vec4 is Linux's only).
    #[cfg(target_os = "macos")]
    let (inc, h) = {
        std::fs::create_dir_all(dir.join("simde/x86")).unwrap();
        std::fs::write(dir.join("simde/x86/sse2.h"), SSE2).unwrap();
        std::fs::write(dir.join("obsconfig.h"), "").unwrap();
        let i =
            |p: &std::ffi::OsStr| [std::ffi::OsStr::new("-I"), p].join(std::ffi::OsStr::new(""));
        (
            [i(&src), i(dir.as_os_str())],
            "#include <CoreVideo/CVPixelBuffer.h>\n",
        )
    };
    let mut c = format!(
        "#include <stddef.h>\n#include <stdio.h>\n#include <obs-module.h>\n{h}int main(void) {{\n"
    );
    for (e, _) in &t {
        c += &format!("\tprintf(\"%llu\\n\", (unsigned long long)({e}));\n");
    }
    c += "\treturn 0;\n}\n";
    std::fs::write(dir.join("l.c"), c).unwrap();
    let out = Command::new("cc")
        .args(inc)
        .arg("-o")
        .arg(dir.join("l"))
        .arg(dir.join("l.c"))
        .output()
        .expect("cc");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = Command::new(dir.join("l")).output().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let got = String::from_utf8(out.stdout).unwrap();
    let got: Vec<u64> = got.lines().map(|l| l.parse().unwrap()).collect();
    assert_eq!(got.len(), t.len());
    let bad: Vec<_> = t
        .iter()
        .zip(&got)
        .filter(|((e, v), g)| match e.as_str() {
            "LIBOBS_API_VER" => v & 0xffff0000 > **g,
            _ => v != *g,
        })
        .map(|((e, v), g)| format!("{e}: ours {v:#x}, C {g:#x}"))
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
    let api = got[t.iter().position(|(e, _)| e == "LIBOBS_API_VER").unwrap()];
    #[cfg(target_os = "macos")]
    const {
        assert!(LIBOBS_API_VER >> 24 >= 33, "the oldest OBS on macOS is 33")
    };
    println!(
        "{} layouts and constants match; API {}.{} declared, libobs {}.{}.{} loads it",
        t.len() - 1,
        LIBOBS_API_VER >> 24,
        LIBOBS_API_VER >> 16 & 0xff,
        api >> 24,
        api >> 16 & 0xff,
        api & 0xffff
    );
}

/// The YUV matrix against libobs' own BT.709 limited-range one (video_format_get_parameters_for_format) and
/// BT.601 full range.
#[cfg(target_os = "linux")]
#[test]
fn matrix() {
    let m = yuv(proto::BT709);
    let obs = [
        [1.164384, 0.000000, 1.792741, -0.972945],
        [1.164384, -0.213249, -0.532909, 0.301483],
        [1.164384, 2.112402, 0.000000, -1.133402],
    ];
    for (r, o) in m.iter().zip(obs) {
        for (a, b) in r.0.iter().zip(o) {
            assert!((a - b).abs() < 1e-5, "{:?} vs {o:?}", r.0);
        }
    }
    // full-range BT.601 grey and red
    let m = yuv(proto::BT601 | proto::FULL);
    let rgb = |y: f32, u: f32, v: f32| {
        m.each_ref()
            .map(|r| r.0[0] * y + r.0[1] * u + r.0[2] * v + r.0[3])
    };
    let c = 128. / 255.;
    for (a, b) in rgb(0.5, c, c).iter().zip([0.5; 3]) {
        assert!((a - b).abs() < 1e-6);
    }
    let red = rgb(0.299, (128. - 0.168736 * 255.) / 255., 1.);
    assert!(
        (red[0] - 1.).abs() < 0.01 && red[1].abs() < 0.01 && red[2].abs() < 0.01,
        "{red:?}"
    );
}

/// The syncobj's points report signalled only once the fence imported there has.
#[cfg(target_os = "linux")]
#[test]
fn syncobj() {
    let Some(o) = Obj::new() else {
        println!("no render node with timeline syncobjs; skipped");
        return;
    };
    // point 1 without a fence: an error other than ETIME, so it counts as signalled (never pins a buffer)
    assert!(o.signaled(1));
}

/// Polls `s` until `f` holds; fails after 5 s.
#[cfg(not(target_os = "linux"))]
fn until(s: &mut live::obs::Server, what: &str, mut f: impl FnMut(&live::obs::Server) -> bool) {
    let t = Instant::now();
    loop {
        s.poll();
        if f(s) {
            return;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "timed out: {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// The user references of `port`'s send right in this task.
#[cfg(target_os = "macos")]
fn send_refs(port: u32) -> u32 {
    unsafe extern "C" {
        fn mach_port_get_refs(task: u32, name: u32, right: u32, refs: *mut u32) -> i32;
    }
    let mut n = 0;
    let r = unsafe {
        let task = mach2::traps::mach_task_self();
        mach_port_get_refs(task, port, mach2::port::MACH_PORT_RIGHT_SEND, &mut n)
    };
    assert_eq!(r, 0, "mach_port_get_refs");
    n
}

/// OpenGL draws the surface's rectangle texture with the RECT effect; Metal, and what else might come, the default.
#[cfg(target_os = "macos")]
#[test]
fn effect() {
    assert_eq!(base_effect(GS_DEVICE_OPENGL), OBS_EFFECT_DEFAULT_RECT);
    assert_eq!(base_effect(GS_DEVICE_METAL), OBS_EFFECT_DEFAULT);
    assert_eq!(base_effect(2), OBS_EFFECT_DEFAULT);
}

/// How many entries of the log sink are `level` and contain `m`.
#[cfg(not(target_os = "linux"))]
fn logged(level: c_int, m: &str) -> usize {
    let l = LOG.lock().unwrap();
    l.iter()
        .filter(|(v, t)| *v == level && t.contains(m))
        .count()
}

/// The receive thread `run()` on macOS, without OBS: against live's Mach server on a test service and an IOSurface
/// ring, the test plays OBS (`update` and `show`, `video_tick`'s tick and fence reads, `video_render`'s queue pops and
/// releases). Queued frames carry the sender's surfaces; a replaced frame's `done` reaches the server only once OBS's
/// fence for it signalled (OpenGL), however many ticks pass first, or two ticks after its replacement (Metal:
/// `Gfx::hold` without GL); of three frames not yet shown the oldest goes back at once and two stay queued; a
/// frame that is not one AR24 plane of a BGRA surface of its announced size goes back at once with one warning per
/// connection; each frame's port rights and surface references go again; audio reaches `obs_source_output_audio` (the
/// test sink) with its timestamps, rate and channels; the server's BYE(0) ends the connection. The log and audio sinks
/// keep libobs out of it.
#[cfg(target_os = "macos")]
#[test]
fn mac_rx() {
    use live::{iosurf::Ring, obs as lo};
    use mach2::{mach_port::*, message::MACH_MSG_TYPE_MAKE_SEND, port::MACH_PORT_RIGHT_RECEIVE};
    use objc2_core_foundation::{CFDictionary, CFNumber, CFString};
    use objc2_io_surface::{
        IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat,
        kIOSurfaceWidth,
    };
    const W: u32 = 1280;
    const H: u32 = 640;
    let g = video::Gpu::new().expect("GPU");
    let name = format!("io.github.anlumo.x5desk.test.mac-rx.{}", std::process::id());
    let ring = Ring::new(&g, W, H, 4).unwrap();
    let serve = || {
        let mut s = lo::Server::bind(std::path::Path::new(&name)).unwrap();
        s.add(1, "view");
        let f = lo::Format {
            w: W,
            h: H,
            fourcc: AR24,
            fps: [30, 1],
            rate: 48000,
            ch: 2,
            ..Default::default()
        };
        s.format(1, f);
        s
    };
    let frame = |s: &mut lo::Server, buf: u32, (w, h, fourcc), ports: &[lo::PortRef<'_>]| {
        let f = lo::Frame {
            ts: buf as u64,
            w,
            h,
            fourcc,
            buf,
            stride: [W * 4, 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(s.frame(1, &f, ports, None), 1, "frame {buf} not sent");
    };
    let ok = (W, H, AR24);
    // an IOSurface of the right size in 'RGBA'
    let rgba = {
        let keys: [&CFString; 4] = unsafe {
            [
                kIOSurfaceWidth,
                kIOSurfaceHeight,
                kIOSurfaceBytesPerElement,
                kIOSurfacePixelFormat,
            ]
        };
        let vals = [W as i32, H as i32, 4, 0x5247_4241].map(CFNumber::new_i32);
        let vals: Vec<&CFNumber> = vals.iter().map(|v| &**v).collect();
        let d = CFDictionary::<CFString, CFNumber>::from_slices(&keys, &vals);
        unsafe { IOSurfaceRef::new(d.as_opaque()) }.expect("IOSurfaceCreate")
    };
    let rgba_port = unsafe { lo::Port::from_raw(rgba.create_mach_port()) };
    // a port that names no surface: a receive right of ours with one send right
    let (task, mut odd) = (unsafe { mach2::traps::mach_task_self() }, 0);
    let kr = unsafe {
        let a = mach_port_allocate(task, MACH_PORT_RIGHT_RECEIVE, &mut odd);
        let b = mach_port_insert_right(task, odd, odd, MACH_MSG_TYPE_MAKE_SEND);
        (a, b)
    };
    assert_eq!(kr, (0, 0), "a port without a surface");
    let odd_port = unsafe { lo::Port::from_raw(odd) };
    let mut s = serve();
    let sh = Arc::new(Sh {
        st: Default::default(),
        quit: AtomicBool::new(false),
        size: AtomicU64::new(0),
        tick: AtomicU64::new(0),
        src: ptr::null_mut(),
        fmts: vec![],
        pend: AtomicBool::new(false),
    });
    {
        // as `update` and `show`
        let mut st = sh.st.lock().unwrap();
        (st.socket, st.shown) = (name.clone(), true);
        st.rev += 1;
    }
    let th = thread::spawn({
        let sh = sh.clone();
        move || run(&sh)
    });
    until(&mut s, "the plugin selects the source", |s| {
        s.watched(1) && sh.st.lock().unwrap().fmt.is_some()
    });
    // `video_render`: the next queued frame, the shown one before it replaced with release point `due`
    let mut cur = None;
    let mut render = |due: u64| {
        let mut st = sh.st.lock().unwrap();
        let n = st.q.pop_front().expect("a queued frame");
        assert_eq!(n.epoch, st.epoch);
        let ep = st.epoch;
        if let Some(c) = cur.replace(n.f.buf) {
            st.supersede(c, ep, due);
        }
        n
    };
    let queued = |_: &lo::Server| !sh.st.lock().unwrap().q.is_empty();
    // `buf` stays held for `ms` (longer than the receive thread's idle wait, 100 ms)
    let held = |s: &mut lo::Server, buf: u32, ms: u64, what: &str| {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) {
            s.poll();
            assert!(s.busy(1, buf), "{what}");
            thread::sleep(Duration::from_millis(1));
        }
    };
    // OpenGL: frame 0, replaced at tick 1 behind fence 1
    for i in 0..2 {
        frame(&mut s, i, ok, &[ring.imgs[i as usize].port.as_ref()]);
        until(&mut s, "a frame queued", queued);
        let n = render(FENCED | 1);
        let id = ring.imgs[i as usize].surf.id();
        assert_eq!(
            (n.f.buf, n.ino, n.surf.id(), n.surf.size()),
            (i, id as u64, id as u64, (W, H))
        );
        // one frame per tick
        if i == 0 {
            sh.tick.fetch_add(1, Relaxed);
        }
    }
    // held through ticks while its fence has not signalled (OBS's GPU behind), and another fence's signal
    for _ in 0..3 {
        held(&mut s, 0, 150, "done before OBS's fence signalled");
        sh.tick.fetch_add(1, Relaxed);
    }
    sh.st.lock().unwrap().signalled(2, 0);
    held(&mut s, 0, 150, "done on another fence's signal");
    sh.st.lock().unwrap().signalled(1, 0);
    until(&mut s, "done once its fence signalled", |s| !s.busy(1, 0));
    // Metal: frame 1, replaced by frame 0 again at tick t, goes back at tick t + 2 (what `video_render` gets from
    // `Gfx::hold` without a GL fence), not before
    frame(&mut s, 0, ok, &[ring.imgs[0].port.as_ref()]);
    until(&mut s, "a frame queued", queued);
    let t = sh.tick.load(Relaxed);
    let mut metal = Gfx {
        cache: vec![],
        ep: 0,
        cur: None,
        dev: GS_DEVICE_METAL,
        warned: false,
        fen: None,
        fences: VecDeque::new(),
        seq: 0,
        fwarn: [false; 2],
        #[cfg(debug_assertions)]
        probe: None,
        failed: false,
        tick: 0,
        t0: 0,
        shown: 0,
        lat: (0, 0),
        starved: 0,
    };
    let due = unsafe { metal.hold(t) };
    assert_eq!(due, t + 2, "Metal: the release point");
    assert!(!metal.pending(), "Metal: nothing for video_tick to read");
    drop(render(due));
    for _ in 0..2 {
        held(&mut s, 1, 300, "done before tick + 2");
        sh.tick.fetch_add(1, Relaxed);
    }
    until(&mut s, "done at tick + 2", |s| !s.busy(1, 1));
    assert!(s.busy(1, 0), "the shown frame went back");
    // the queue: of three frames not yet shown the oldest goes back at once, two stay
    for b in 1..4 {
        frame(&mut s, b, ok, &[ring.imgs[b as usize].port.as_ref()]);
        until(&mut s, "a frame queued", |_| {
            sh.st.lock().unwrap().q.back().is_some_and(|n| n.f.buf == b)
        });
    }
    until(&mut s, "the dropped frame's done", |s| !s.busy(1, 1));
    {
        let st = sh.st.lock().unwrap();
        let q: Vec<u32> = st.q.iter().map(|n| n.f.buf).collect();
        assert_eq!((q, st.superseded), (vec![2, 3], 1), "a queue of two");
    }
    drop(render(0));
    drop(render(0));
    until(&mut s, "the replaced frames' done", |s| {
        !s.busy(1, 0) && !s.busy(1, 2)
    });
    assert!(s.busy(1, 3), "the shown frame went back");
    // not BGRA, not the announced width or height, not AR24, two planes, no surface: each back at once, one warning
    let p2 = ring.imgs[2].port.as_ref();
    let ab24 = proto::fourcc(*b"AB24");
    for (what, buf, f, ports) in [
        ("RGBA", 7, ok, &[rgba_port.as_ref()][..]),
        ("narrow", 2, (W / 2, H, AR24), &[p2]),
        ("short", 2, (W, H / 2, AR24), &[p2]),
        ("AB24", 2, (W, H, ab24), &[p2]),
        ("two-plane", 2, ok, &[p2, p2]),
        ("surfaceless", 8, ok, &[odd_port.as_ref()]),
    ] {
        frame(&mut s, buf, f, ports);
        let done = format!("the {what} frame's done");
        until(&mut s, &done, |s| !s.busy(1, buf));
        assert!(!queued(&s), "the {what} frame was queued");
    }
    assert_eq!(logged(LOG_WARNING, "dropped a frame"), 1);
    // in one task a received send right takes the sender's name: one reference each again, the ring's own
    let ports = ring.imgs.iter().map(|i| &i.port);
    for p in ports.chain([&rgba_port, &odd_port]) {
        assert_eq!(send_refs(p.raw()), 1, "port {:#x}", p.raw());
    }
    assert_eq!(mac::LIVE.load(Relaxed), 0, "surface references left");
    // audio: split into parts of k frames with their own timestamps; 7 channels are skipped
    let k = (proto::MAX - size_of::<proto::Hdr>() - 16) / 4 / 2;
    let pcm = vec![0.25f32; 2 * 20000];
    assert_eq!(s.audio(1, 1_000_000_000, 48000, 2, &pcm), 1);
    assert_eq!(s.audio(1, 5, 48000, 7, &[0.; 70]), 1);
    assert_eq!(s.audio(1, 6, 44100, 1, &[0.; 10]), 1);
    until(&mut s, "the audio", |_| AUDIO.lock().unwrap().len() >= 4);
    let mut want: Vec<_> = (0..3)
        .map(|i| {
            let ts = 1_000_000_000 + (i * k) as u64 * 1_000_000_000 / 48000;
            (ts, k.min(20000 - i * k) as u32, 48000, 2)
        })
        .collect();
    want.push((6, 10, 44100, 1));
    assert_eq!(*AUDIO.lock().unwrap(), want);
    // OBS shuts down (`free_type_data`): audio no more; a rejected frame after it shows the cast was read
    unsafe { down(ptr::null_mut()) };
    assert_eq!(s.audio(1, 7, 48000, 2, &[0.; 20]), 1);
    frame(&mut s, 7, ok, &[rgba_port.as_ref()]);
    until(&mut s, "the frame after the audio", |s| !s.busy(1, 7));
    assert_eq!(
        *AUDIO.lock().unwrap(),
        want,
        "audio after OBS's shutdown began"
    );
    *DOWN.write().unwrap() = false;
    // the server quits: BYE(0), the connection ends
    drop(s);
    let t = Instant::now();
    while logged(LOG_INFO, "X5Desk closed the connection") == 0 || sh.st.lock().unwrap().up {
        assert!(t.elapsed() < Duration::from_secs(5), "BYE(0) not handled");
        thread::sleep(Duration::from_millis(1));
    }
    // a new connection warns again
    let mut s = serve();
    until(&mut s, "the plugin reconnects", |s| {
        s.watched(1) && sh.st.lock().unwrap().fmt.is_some()
    });
    frame(&mut s, 7, ok, &[rgba_port.as_ref()]);
    until(&mut s, "the RGBA frame's done", |s| !s.busy(1, 7));
    assert_eq!(logged(LOG_WARNING, "dropped a frame"), 2);
    sh.quit.store(true, Relaxed);
    th.join().unwrap();
    sh.st.lock().unwrap().reset();
    assert_eq!(mac::LIVE.load(Relaxed), 0, "surface references left");
    drop(odd_port);
    unsafe { mach_port_mod_refs(task, odd, MACH_PORT_RIGHT_RECEIVE, -1) };
}

//! The plugin in a real, isolated OBS. Runs only with `X5_OBS=<fresh scratch dir>` (OBS's config home; it opens an
//! OBS window on the desktop for about half a minute).
//!
//! A sender (crate live's server) publishes the sources in [`SRCS`] with a moving pattern and a 440 Hz tone. The plugin
//! is installed into the scratch config the way a user installs it, OBS starts with obs-websocket on port 4466, and
//! over the websocket the test adds the source to a scene, compares `GetSourceScreenshot`s with the pattern for each
//! source, checks the source list in the properties, restarts the app, and reads the audio meters.
//!
//! Linux: the sender exports DMA-BUFs on `video::Gpu`: RGBA, BGRA and NV12 in the modifiers the plugin negotiates, RGBA
//! and NV12 forced LINEAR. Then it publishes crate live's PipeWire camera node and reads the camera portal's
//! `IsCameraPresent`; with `X5_OBS_PW` set it also asks OBS's own PipeWire camera source for its devices.
//!
//! macOS: OBS.app runs on a throwaway home in the tree (`HOME`, `CFFIXED_USER_HOME` and `TMPDIR` of OBS), once per
//! renderer (`X5_OBS_RENDERER=OpenGL|Metal|both`, default both), and only while no other OBS runs. The sender is crate
//! live's Mach server on `io.github.anlumo.x5desk.test.e2e-<renderer>.<pid>` with an IOSurface ring per BGRA source,
//! each frame sent once its GPU work is done. Before each launch the test notes every file of the user's own OBS
//! settings (and copies them once beside `X5_OBS`); once OBS quit it panics if any changed. One OBS at a time
//! ([`mac::ONE`]); each renderer runs even after the other failed, with its own sender (a failed one's is stopped). A
//! SIGINT or SIGTERM to the test ends its OBS too. The plugin's own stats must show the sender's rate, and its startup
//! line the release it chose ([`released`]: OBS's GL fence on OpenGL, ticks on Metal; no fence failed), in the release
//! bundle too. On OpenGL `obs` ends with the release under load ([`load`]): the plugin's debug probe
//! (`X5_OBS_PROBE=1`) must find no frame whose `done` went out before OBS's GPU was past it. That is the e2e's check of
//! the release timing; on Metal, which has no fence to read, only `tests::mac_rx` checks it (by ticks). Then OBS quits
//! while the sender still streams, and must exit cleanly (it crashed once in libobs's audio). `X5_OBS_BUNDLE` installs
//! that bundle as it is (the script's, packaging/macos/obs-plugin.sh) instead of one made from this test build.
//!
//! The test deletes only trees it made: marked by [`MARK`] (or, Linux trees from before the marker, holding e2e entries
//! only).
#![cfg(any(target_os = "linux", target_os = "macos"))]
// wgpu's types nest deeper than 128 when checked for Send / Sync (rust-lang/rust#159228)
#![recursion_limit = "256"]

mod built;

#[cfg(target_os = "macos")]
use live::{
    dmabuf::Fmt,
    iosurf::{self, Ring},
    obs::{BT709, Format, Frame, HOLD, Server},
};
#[cfg(target_os = "linux")]
use live::{
    dmabuf::{Fmt, Ring},
    obs::{BT709, Format, Frame, Server},
    pw,
};
use serde_json::{Value, json};
#[cfg(target_os = "linux")]
use std::os::fd::AsFd;
use std::{
    io::{self, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};
use video::Gpu;

const PORT: u16 = 4466;
/// The sender's sources: id, name, format, size, whether the ring follows the plugin's modifiers (else LINEAR).
#[cfg(target_os = "linux")]
const SRCS: [(u32, &str, Fmt, u32, u32, bool); 5] = [
    (1, "360", Fmt::Rgba, 1920, 960, true),
    (2, "flat", Fmt::Nv12, 1280, 720, true),
    (3, "lens", Fmt::Rgba, 960, 960, false),
    (4, "lens-nv12", Fmt::Nv12, 960, 960, false),
    (5, "bgra", Fmt::Bgra, 1280, 640, true),
];
/// macOS: BGRA IOSurfaces only (no NV12, no modifiers).
#[cfg(target_os = "macos")]
const SRCS: [(u32, &str, Fmt, u32, u32, bool); 3] = [
    (1, "360", Fmt::Bgra, 1920, 960, false),
    (3, "lens", Fmt::Bgra, 960, 960, false),
    (5, "bgra", Fmt::Bgra, 1280, 640, false),
];
#[cfg(target_os = "linux")]
const U: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC);

const WGSL: &str = r#"
struct P { f: u32, a: u32, b: u32, c: u32 }
@group(0) @binding(0) var<uniform> p: P;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn rgba(@builtin(position) q: vec4f) -> @location(0) vec4f {
    let x = u32(q.x); let y = u32(q.y);
    return vec4f(f32((x + 4u * p.f) & 255u), f32((y + 2u * p.f) & 255u), f32(p.f & 255u), 255.0) / 255.0;
}
@fragment fn luma(@builtin(position) q: vec4f) -> @location(0) vec4f {
    let x = u32(q.x); let y = u32(q.y);
    return vec4f(f32(16u + (x + y + 3u * p.f) % 220u) / 255.0, 0.0, 0.0, 1.0);
}
// chroma texel coordinates: 8-texel blocks are 16 picture pixels
@fragment fn chroma(@builtin(position) q: vec4f) -> @location(0) vec4f {
    let x = u32(q.x) / 8u; let y = u32(q.y) / 8u;
    return vec4f(f32(64u + (x * 8u + p.f) % 128u), f32(64u + (y * 8u + 2u * p.f) % 128u), 0.0, 255.0) / 255.0;
}
// straight alpha rising along x
@fragment fn alpha(@builtin(position) q: vec4f) -> @location(0) vec4f {
    return vec4f(200.0, 100.0, 50.0, f32(u32(q.x) & 255u)) / 255.0;
}
"#;

/// Pixel (x, y) of frame `f` as OBS should show it.
fn rgba(x: u32, y: u32, f: u32) -> [u8; 3] {
    [(x + 4 * f) as u8, (y + 2 * f) as u8, f as u8]
}

/// The NV12 pattern through BT.709 limited range, with chroma constant over 16 × 16 blocks.
fn nv12(x: u32, y: u32, f: u32) -> [u8; 3] {
    let l = (16 + (x + y + 3 * f) % 220) as f64;
    let cb = (64 + (x / 16 * 8 + f) % 128) as f64;
    let cr = (64 + (y / 16 * 8 + 2 * f) % 128) as f64;
    let (l, u, v) = (
        (l - 16.) * 255. / 219.,
        (cb - 128.) * 255. / 224.,
        (cr - 128.) * 255. / 224.,
    );
    [
        l + 1.5748 * v,
        l - 0.187324 * u - 0.468124 * v,
        l + 1.8556 * u,
    ]
    .map(|c| c.round().clamp(0., 255.) as u8)
}

struct Pat {
    pipe: Vec<wgpu::RenderPipeline>,
    bg: wgpu::BindGroup,
    u: wgpu::Buffer,
}

impl Pat {
    fn new(g: &Gpu) -> Pat {
        let d = &g.device;
        let m = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(WGSL.into()),
        });
        let u = d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bgl = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bg = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: u.as_entire_binding(),
            }],
        });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = |fs, f: wgpu::TextureFormat| {
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &m,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &m,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(f.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::TextureFormat as T;
        #[allow(unused_mut)]
        let mut all = vec![
            pipe("rgba", T::Rgba8Unorm),
            pipe("rgba", T::Bgra8Unorm),
            pipe("luma", T::R8Unorm),
            pipe("chroma", T::Rg8Unorm),
            pipe("alpha", T::Rgba8Unorm),
        ];
        // macOS: `alpha` into its BGRA ring
        #[cfg(target_os = "macos")]
        all.push(pipe("alpha", T::Bgra8Unorm));
        Pat { pipe: all, bg, u }
    }

    /// Renders frame `f` into `t` and submits.
    fn draw(&self, g: &Gpu, t: &wgpu::Texture, f: u32) {
        use wgpu::TextureAspect as A;
        let passes: &[(usize, A)] = match t.format() {
            wgpu::TextureFormat::NV12 => &[(2, A::Plane0), (3, A::Plane1)],
            wgpu::TextureFormat::Bgra8Unorm => &[(1, A::All)],
            _ => &[(0, A::All)],
        };
        self.passes(g, t, f, passes)
    }

    /// Renders frame `f` into `t` by `passes` (pipeline, plane) and submits.
    fn passes(&self, g: &Gpu, t: &wgpu::Texture, f: u32, passes: &[(usize, wgpu::TextureAspect)]) {
        g.queue
            .write_buffer(&self.u, 0, &[f, 0, 0, 0].map(u32::to_ne_bytes).concat());
        let mut e = g.device.create_command_encoder(&Default::default());
        for &(k, aspect) in passes {
            let v = t.create_view(&wgpu::TextureViewDescriptor {
                aspect,
                usage: Some(wgpu::TextureUsages::RENDER_ATTACHMENT),
                ..Default::default()
            });
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &v,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            p.set_pipeline(&self.pipe[k]);
            p.set_bind_group(0, &self.bg, &[]);
            p.draw(0..3, 0..1);
        }
        g.queue.submit([e.finish()]);
    }
}

/// The clock of OBS's `os_gettime_ns`, which the frames' and audio's timestamps are on.
fn now() -> u64 {
    #[cfg(target_os = "linux")]
    let c = libc::CLOCK_MONOTONIC;
    #[cfg(target_os = "macos")]
    let c = libc::CLOCK_UPTIME_RAW;
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(c, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// Per source: frames sent, frames skipped (every image held), the ring's modifier.
#[derive(Clone, Debug, Default)]
struct Stats {
    sent: u32,
    skipped: u32,
    modifier: Option<u64>,
}

/// macOS: a sender thread and its stop flag; stopped and joined when dropped, so a renderer's failed test does not
/// leave its sender serving (and loading the GPU) beside the next one's.
#[cfg(target_os = "macos")]
struct Tx(Option<thread::JoinHandle<()>>, Arc<AtomicBool>);

#[cfg(target_os = "macos")]
impl Tx {
    /// Stops it; panics if the sender did.
    fn stop(mut self) {
        self.1.store(true, Relaxed);
        self.0.take().unwrap().join().unwrap();
    }
}

#[cfg(target_os = "macos")]
impl From<(thread::JoinHandle<()>, Arc<AtomicBool>)> for Tx {
    fn from((t, stop): (thread::JoinHandle<()>, Arc<AtomicBool>)) -> Tx {
        Tx(Some(t), stop)
    }
}

/// Joined for up to 10 s: a sender stuck in a GPU call would hang the failing test instead of failing it.
#[cfg(target_os = "macos")]
impl Drop for Tx {
    fn drop(&mut self) {
        self.1.store(true, Relaxed);
        let Some(t) = self.0.take() else {
            return;
        };
        let t0 = Instant::now();
        while !t.is_finished() {
            if t0.elapsed() >= Duration::from_secs(10) {
                eprintln!(
                    "the sender did not stop within 10 s (stuck in a GPU call?): left running"
                );
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = t.join();
    }
}

/// The app side: the sources in [`SRCS`] at 30 fps (rendered while watched) plus a tone, until `stop`.
#[cfg(target_os = "linux")]
fn sender(
    g: Arc<Gpu>,
    p: PathBuf,
    frame: Arc<AtomicU32>,
    stats: Arc<Mutex<[Stats; 5]>>,
    stop: Arc<AtomicBool>,
) {
    let pat = Pat::new(&g);
    let mut s = Server::bind(&p).unwrap();
    for (id, name, ..) in SRCS {
        s.add(id, name);
    }
    let mut rings: [Option<(Ring, Vec<u64>)>; 5] = Default::default();
    let (t0, mut f, mut samples) = (now(), 0u32, 0u64);
    let mut pcm = vec![0f32; 960];
    while !stop.load(Relaxed) {
        let changed = s.poll();
        // video at 30 fps
        if now() - t0 >= f as u64 * 1_000_000_000 / 30 {
            for (k, &(id, _, fmt, w, h, neg)) in SRCS.iter().enumerate() {
                if !s.watched(id) {
                    continue;
                }
                let m = if neg {
                    s.modifiers(id, fmt.drm())
                } else {
                    vec![]
                };
                if rings[k].as_ref().is_none_or(|r| changed && r.1 != m) {
                    let r = Ring::new(&g, fmt, w, h, U, &m, 4).unwrap();
                    let md = r.imgs[0].modifier;
                    s.format(
                        id,
                        Format {
                            modifier: md,
                            w,
                            h,
                            fourcc: fmt.drm(),
                            fps: [30, 1],
                            color: BT709,
                            rate: 48000,
                            ch: 2,
                        },
                    );
                    stats.lock().unwrap()[k].modifier = Some(md);
                    rings[k] = Some((r, m));
                }
                let r = &mut rings[k].as_mut().unwrap().0;
                let Some(i) = r.next(|i| s.busy(id, i as u32)) else {
                    stats.lock().unwrap()[k].skipped += 1;
                    continue;
                };
                let img = &r.imgs[i];
                img.acquire().unwrap();
                pat.draw(&g, &img.tex, f);
                let sf = img.release().unwrap();
                let mut fr = Frame {
                    ts: now(),
                    modifier: img.modifier,
                    w,
                    h,
                    fourcc: fmt.drm(),
                    buf: i as u32,
                    ..Default::default()
                };
                for (k, pl) in img.planes.iter().enumerate() {
                    (fr.off[k], fr.stride[k]) = (pl.off, pl.stride);
                }
                let fds = [img.fd.as_fd(); 4];
                if s.frame(id, &fr, &fds[..img.planes.len()], Some(sf.as_fd())) > 0 {
                    stats.lock().unwrap()[k].sent += 1;
                }
            }
            frame.store(f, Relaxed);
            f += 1;
        }
        // 10 ms of a 440 Hz tone at half scale, timestamps continuous from t0
        while now() - t0 >= (samples + 480) * 1_000_000_000 / 48000 {
            for (i, c) in pcm.chunks_mut(2).enumerate() {
                let t = (samples + i as u64) as f64 / 48000.;
                c.fill((0.5 * (std::f64::consts::TAU * 440. * t).sin()) as f32);
            }
            for (id, ..) in SRCS {
                s.audio(id, t0 + samples * 1_000_000_000 / 48000, 48000, 2, &pcm);
            }
            samples += 480;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// macOS: the app side, the sources in [`SRCS`] at `fps` (rendered while watched; each sent once its GPU work is done)
/// plus a tone, until `stop`.
#[cfg(target_os = "macos")]
fn sender(
    g: Arc<Gpu>,
    p: PathBuf,
    frame: Arc<AtomicU32>,
    stats: Arc<Mutex<[Stats; 3]>>,
    stop: Arc<AtomicBool>,
    fps: Arc<AtomicU32>,
) {
    let pat = Pat::new(&g);
    let mut s = Server::bind(&p).unwrap();
    for (id, name, ..) in SRCS {
        s.add(id, name);
    }
    let me = thread::current();
    let mut rings: [Option<Ring>; 3] = Default::default();
    // drawn, not yet sent: (source, slot, completion), in commit order
    let mut pend: std::collections::VecDeque<(usize, usize, iosurf::Done)> = Default::default();
    let (t0, mut f, mut samples) = (now(), 0u32, 0u64);
    let mut next = t0;
    let mut pcm = vec![0f32; 960];
    while !stop.load(Relaxed) {
        s.poll();
        while let Some((k, i, _)) = pend.pop_front_if(|p| p.2.ready().unwrap()) {
            let ((id, _, fmt, w, h, _), img) = (SRCS[k], &rings[k].as_ref().unwrap().imgs[i]);
            let fr = Frame {
                ts: now(),
                w,
                h,
                fourcc: fmt.drm(),
                buf: i as u32,
                stride: [img.stride, 0, 0, 0],
                ..Default::default()
            };
            if s.frame(id, &fr, &[img.port.as_ref()], None) > 0 {
                stats.lock().unwrap()[k].sent += 1;
            }
        }
        let t = now();
        if t >= next {
            let rate = fps.load(Relaxed).max(1);
            for (k, &(id, _, fmt, w, h, _)) in SRCS.iter().enumerate() {
                if !s.watched(id) {
                    continue;
                }
                if rings[k].is_none() {
                    rings[k] = Some(Ring::new(&g, w, h, HOLD + 1).unwrap());
                    s.format(
                        id,
                        Format {
                            modifier: 0,
                            w,
                            h,
                            fourcc: fmt.drm(),
                            fps: [rate, 1],
                            color: BT709,
                            rate: 48000,
                            ch: 2,
                        },
                    );
                    stats.lock().unwrap()[k].modifier = Some(0);
                }
                let r = rings[k].as_mut().unwrap();
                let held =
                    |i: usize| s.busy(id, i as u32) || pend.iter().any(|p| p.0 == k && p.1 == i);
                let Some(i) = r.next(held) else {
                    stats.lock().unwrap()[k].skipped += 1;
                    continue;
                };
                pat.draw(&g, &r.imgs[i].tex, f);
                pend.push_back((k, i, r.imgs[i].release(&g, &me).unwrap()));
            }
            frame.store(f, Relaxed);
            f += 1;
            // on the grid from t0; after a stall from now on
            let d = 1_000_000_000 / rate as u64;
            next = if next + d > t { next + d } else { t + d };
        }
        // 10 ms of a 440 Hz tone at half scale, timestamps continuous from t0
        while now() - t0 >= (samples + 480) * 1_000_000_000 / 48000 {
            for (i, c) in pcm.chunks_mut(2).enumerate() {
                let t = (samples + i as u64) as f64 / 48000.;
                c.fill((0.5 * (std::f64::consts::TAU * 440. * t).sin()) as f32);
            }
            for (id, ..) in SRCS {
                s.audio(id, t0 + samples * 1_000_000_000 / 48000, 48000, 2, &pcm);
            }
            samples += 480;
        }
        // a completion unparks it
        thread::park_timeout(Duration::from_millis(2));
    }
}

/// A minimal obs-websocket v5 client (RFC 6455 text frames, JSON).
struct Ws {
    s: TcpStream,
    id: u64,
    /// events received while waiting for responses
    ev: Vec<Value>,
}

impl Ws {
    fn connect(port: u16) -> io::Result<Ws> {
        let mut s = TcpStream::connect(("127.0.0.1", port))?;
        // macOS: an OBS stuck behind a dialog fails the test instead of hanging it
        #[cfg(target_os = "macos")]
        s.set_read_timeout(Some(Duration::from_secs(60)))?;
        s.write_all(
            b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
              Sec-WebSocket-Key: eDVkZXNrLW9icy10ZXN0IQ==\r\nSec-WebSocket-Version: 13\r\n\
              Sec-WebSocket-Protocol: obswebsocket.json\r\n\r\n",
        )?;
        let mut h = vec![];
        while !h.ends_with(b"\r\n\r\n") {
            let mut b = [0];
            s.read_exact(&mut b)?;
            h.push(b[0]);
        }
        if !h.starts_with(b"HTTP/1.1 101") {
            return Err(io::Error::other(String::from_utf8_lossy(&h).into_owned()));
        }
        let mut w = Ws {
            s,
            id: 0,
            ev: vec![],
        };
        assert_eq!(w.read()?["op"], 0, "Hello");
        // InputVolumeMeters only
        w.send(&json!({"op": 1, "d": {"rpcVersion": 1, "eventSubscriptions": 1 << 16}}))?;
        assert_eq!(w.read()?["op"], 2, "Identified");
        Ok(w)
    }

    fn read(&mut self) -> io::Result<Value> {
        let mut msg = vec![];
        loop {
            let mut h = [0u8; 2];
            self.s.read_exact(&mut h)?;
            let mut n = (h[1] & 0x7f) as u64;
            if n == 126 {
                let mut b = [0; 2];
                self.s.read_exact(&mut b)?;
                n = u16::from_be_bytes(b) as u64;
            } else if n == 127 {
                let mut b = [0; 8];
                self.s.read_exact(&mut b)?;
                n = u64::from_be_bytes(b);
            }
            let mut key = [0; 4];
            if h[1] & 0x80 != 0 {
                self.s.read_exact(&mut key)?;
            }
            let mut p = vec![0; n as usize];
            self.s.read_exact(&mut p)?;
            p.iter_mut().enumerate().for_each(|(i, b)| *b ^= key[i % 4]);
            match h[0] & 0x0f {
                8 => return Err(io::ErrorKind::ConnectionAborted.into()),
                9 => {
                    self.frame(10, &p)?;
                    continue;
                }
                10 => continue,
                _ => msg.extend_from_slice(&p),
            }
            if h[0] & 0x80 != 0 {
                return serde_json::from_slice(&msg).map_err(io::Error::other);
            }
        }
    }

    /// A masked frame; the key is 0, which leaves the payload as it is.
    fn frame(&mut self, op: u8, p: &[u8]) -> io::Result<()> {
        let mut f = vec![0x80 | op];
        match p.len() {
            n @ 0..126 => f.push(0x80 | n as u8),
            n @ 126..65536 => {
                f.push(0x80 | 126);
                f.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                f.push(0x80 | 127);
                f.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(p);
        self.s.write_all(&f)
    }

    fn send(&mut self, v: &Value) -> io::Result<()> {
        self.frame(1, v.to_string().as_bytes())
    }

    /// A request; its responseData, or Err with the status comment.
    fn try_req(&mut self, ty: &str, data: Value) -> Result<Value, String> {
        self.id += 1;
        let id = self.id.to_string();
        self.send(
            &json!({"op": 6, "d": {"requestType": ty, "requestId": id, "requestData": data}}),
        )
        .unwrap();
        #[cfg(target_os = "macos")]
        let t = Instant::now();
        loop {
            // macOS: the meter events go on while a request hangs in OBS
            #[cfg(target_os = "macos")]
            assert!(
                t.elapsed() < Duration::from_secs(60),
                "{ty}: no answer in 60 s"
            );
            let mut m = self.read().unwrap();
            match m["op"].as_u64() {
                Some(7) if m["d"]["requestId"] == id.as_str() => {
                    let d = m["d"].take();
                    return match d["requestStatus"]["result"].as_bool() {
                        Some(true) => Ok(d["responseData"].clone()),
                        _ => Err(format!("{ty}: {}", d["requestStatus"])),
                    };
                }
                Some(5) => self.ev.push(m["d"].take()),
                _ => {}
            }
        }
    }

    fn req(&mut self, ty: &str, data: Value) -> Value {
        self.try_req(ty, data).unwrap()
    }

    /// The screenshot of `src` at its own size, as RGB rows; Err while the source has no size.
    fn shot(&mut self, src: &str) -> Result<(usize, usize, Vec<[u8; 3]>), String> {
        let r = self.try_req(
            "GetSourceScreenshot",
            json!({"sourceName": src, "imageFormat": "bmp"}),
        )?;
        let d = r["imageData"].as_str().unwrap();
        Ok(bmp(&b64(&d[d.find(',').unwrap() + 1..])))
    }
}

fn b64(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let s: Vec<u8> = s
        .bytes()
        .filter(|&c| c != b'=' && !c.is_ascii_whitespace())
        .map(val)
        .collect();
    let mut o = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.chunks(4) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |a, (i, &v)| a | (v as u32) << (18 - 6 * i));
        o.extend_from_slice(&n.to_be_bytes()[1..c.len()]);
    }
    o
}

/// 24- or 32-bit BMP (BI_RGB or BI_BITFIELDS) → width, height, RGB top-down.
fn bmp(b: &[u8]) -> (usize, usize, Vec<[u8; 3]>) {
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    assert_eq!(&b[..2], b"BM");
    let (off, w, h, bpp) = (
        u(10) as usize,
        u(18) as usize,
        u(22) as i32,
        u16::from_le_bytes([b[28], b[29]]),
    );
    let masks = match u(30) {
        3 => [u(54), u(58), u(62)],
        _ => [0xff0000, 0xff00, 0xff],
    };
    let (hh, bp) = (h.unsigned_abs() as usize, bpp as usize / 8);
    let stride = (w * bp).next_multiple_of(4);
    let mut px = Vec::with_capacity(w * hh);
    for y in 0..hh {
        let r = off + if h > 0 { hh - 1 - y } else { y } * stride;
        for x in 0..w {
            let p = &b[r + x * bp..];
            let v = u32::from_le_bytes([p[0], p[1], p[2], if bp == 4 { p[3] } else { 0 }]);
            px.push(masks.map(|m| ((v & m) >> m.trailing_zeros()) as u8));
        }
    }
    (w, hh, px)
}

/// Finds the frame among the last ones sent that the screenshot shows, then compares every pixel (NV12: those away
/// from the 16-pixel block edges, where chroma is interpolated): (frame, max error, pixels off by more than 2,
/// pixels checked).
fn compare(
    (w, h, px): &(usize, usize, Vec<[u8; 3]>),
    last: u32,
    fmt: Fmt,
) -> (u32, u8, usize, usize) {
    let nv = fmt == Fmt::Nv12;
    let err = |f: u32, step: usize| {
        let (mut m, mut bad, mut n) = (0u8, 0, 0);
        for i in (0..w * h).step_by(step) {
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            if nv && !((2..14).contains(&(x % 16)) && (2..14).contains(&(y % 16))) {
                continue;
            }
            let e = if nv { nv12(x, y, f) } else { rgba(x, y, f) }
                .iter()
                .zip(&px[i])
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            (m, bad, n) = (m.max(e), bad + (e > 2) as usize, n + 1);
        }
        (m, bad, n)
    };
    let f = (last.saturating_sub(150)..=last)
        .min_by_key(|&f| err(f, 997).1)
        .unwrap();
    let (m, bad, n) = err(f, 1);
    (f, m, bad, n)
}

fn obs_log(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// OBS, terminated on drop; on macOS then the user's OBS files checked ([`mac::Guard`], which acts on its own drop) and
/// the next OBS let in ([`mac::ONE`]).
struct Obs(
    Child,
    #[cfg(target_os = "macos")]
    #[allow(dead_code)]
    mac::Guard,
    #[cfg(target_os = "macos")]
    #[allow(dead_code)]
    std::sync::MutexGuard<'static, ()>,
);

impl Drop for Obs {
    fn drop(&mut self) {
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        #[cfg(target_os = "linux")]
        {
            let t = Instant::now();
            let s = loop {
                if let Ok(Some(s)) = self.0.try_wait() {
                    println!("OBS exited: {s}");
                    break Some(s);
                }
                if t.elapsed() >= Duration::from_secs(10) {
                    break None;
                }
                thread::sleep(Duration::from_millis(100));
            };
            if s.is_none() {
                println!("OBS ignored SIGTERM for 10 s, killing it");
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        #[cfg(target_os = "macos")]
        mac::reap(&mut self.0);
    }
}

/// In each tree the test makes: only such a tree is deleted ([`ours`]).
const MARK: &str = ".x5desk-obs-e2e";
/// What the e2e writes into a tree (Linux), for trees from before [`MARK`]; and `app-*.log`.
const E2E: [&str; 6] = [
    "obs-studio",
    "obs-stdout.log",
    "alpha",
    "scene.png",
    "out",
    "app-config",
];

/// Whether `d` is a tree this test made, so it may be deleted: missing, an empty dir or holding [`MARK`]; or (Linux
/// trees from before the marker) holding OBS's log and e2e entries only. Never one holding `.git`.
fn ours(d: &Path) -> Result<(), String> {
    let Ok(m) = d.symlink_metadata() else {
        return Ok(());
    };
    if !m.is_dir() {
        return Err("not a directory".into());
    }
    let names: Vec<String> = std::fs::read_dir(d)
        .and_then(|r| {
            r.map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
                .collect()
        })
        .map_err(|e| e.to_string())?;
    let has = |n: &str| names.iter().any(|x| x == n);
    let e2e =
        |n: &&String| E2E.contains(&n.as_str()) || n.starts_with("app-") && n.ends_with(".log");
    if has(".git") {
        Err("it holds .git".into())
    } else if names.is_empty()
        || has(MARK)
        || has("obs-stdout.log") && names.iter().all(|n| e2e(&n))
    {
        Ok(())
    } else {
        let other: Vec<&str> = names
            .iter()
            .filter(|n| !e2e(n))
            .map(|n| n.as_str())
            .take(5)
            .collect();
        Err(format!("no {MARK}; it holds {}", other.join(", ")))
    }
}

/// Panics unless [`ours`].
fn refuse(d: &Path) {
    if let Err(e) = ours(d) {
        panic!(
            "{}: not a tree this test made ({e}); delete it yourself or pick an empty dir",
            d.display()
        );
    }
}

/// `d` deleted if [`ours`] and made again, with [`MARK`].
fn fresh(d: &Path) {
    refuse(d);
    if d.symlink_metadata().is_ok() {
        std::fs::remove_dir_all(d).unwrap();
    }
    mark(d);
}

/// `d` made if missing (it must be [`ours`]) and marked, keeping what it holds: `X5_OBS` holds `alpha`'s tree too.
fn mark(d: &Path) {
    refuse(d);
    std::fs::create_dir_all(d).unwrap();
    if !d.join(MARK).exists() {
        std::fs::write(
            d.join(MARK),
            "made by crates/obs/tests/e2e.rs, which deletes it with what it holds\n",
        )
        .unwrap();
    }
}

/// `X5_OBS`, made and marked ([`mark`]; macOS: [`mac::allowed`] too); None when unset. Every test calls it first.
fn root() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("X5_OBS")?);
    #[cfg(target_os = "macos")]
    mac::allowed(&d);
    mark(&d);
    Some(d)
}

/// The delete guard on trees made to look like the test's and like others' (in the temp dir; no OBS): only the test's
/// are deleted. macOS: no tree in the real home's Library or Movies, nor the home or above it.
#[test]
fn guard() {
    let t = std::env::temp_dir().join(format!("x5desk-obs-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    let make = |name: &str, files: &[&str]| {
        let d = t.join(name);
        std::fs::create_dir_all(&d).unwrap();
        for f in files {
            match f.strip_suffix('/') {
                Some(f) => std::fs::create_dir_all(d.join(f)).unwrap(),
                None => std::fs::write(d.join(f), "x").unwrap(),
            }
        }
        d
    };
    let old = [
        "obs-stdout.log",
        "obs-studio/",
        "app-paused.log",
        "out/",
        "app-config/",
    ];
    for (d, ok) in [
        (t.join("missing"), true),
        (make("empty", &[]), true),
        (make("marked", &[MARK, "home/", "notes.txt"]), true),
        (make("old", &old), true),
        (make("foreign", &["notes.txt", "src/"]), false),
        (make("old-git", &[&old[..], &[".git/"]].concat()), false),
        (make("marked-git", &[MARK, ".git"]), false),
        (make("old-other", &["obs-stdout.log", "Cargo.toml"]), false),
    ] {
        assert_eq!(ours(&d).is_ok(), ok, "{}: {:?}", d.display(), ours(&d));
        if !ok {
            let r = std::panic::catch_unwind(|| fresh(&d));
            assert!(
                r.is_err() && d.read_dir().unwrap().count() > 0,
                "{} deleted",
                d.display()
            );
        }
    }
    std::fs::write(t.join("file"), "x").unwrap();
    assert!(ours(&t.join("file")).is_err());
    // made again, marked, the rest gone
    let d = t.join("marked");
    fresh(&d);
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
    // on a home made here (the real one's Movies is never touched); the real home itself
    #[cfg(target_os = "macos")]
    {
        let h = make("home", &["Library/", "Movies/"]);
        // the same folders through the firmlink /System/Volumes/Data (where it exists: it does on the system volume)
        let alias = |p: &Path| Path::new("/System/Volumes/Data").join(p.strip_prefix("/").unwrap());
        let mut bad = vec![
            h.clone(),
            t.clone(),
            h.join("Library/obs"),
            h.join("library/obs"),
            h.join("Movies"),
            h.join("MOVIES/x/obs"),
            "rel/obs".into(),
            h.join("../obs"),
        ];
        if alias(&h).exists() {
            bad.extend([
                alias(&h),
                alias(&h.join("Library/obs")),
                alias(&h.join("Movies/x")),
            ]);
        } else {
            println!("no {}: the firmlink cases not checked", alias(&h).display());
        }
        for p in bad {
            assert!(mac::refused(&p, &h).is_some(), "{} allowed", p.display());
        }
        assert_eq!(mac::refused(&h.join("obs"), &h), None);
        assert_eq!(mac::refused(&t.join("obs"), &h), None);
        let r = std::panic::catch_unwind(|| mac::allowed(&mac::home()));
        assert!(r.is_err(), "the real home allowed");
        // nothing made there: refused only compares
        let real = mac::home();
        if alias(&real).exists() {
            let p = alias(&real.join("Library/x5desk-obs-e2e"));
            assert!(mac::refused(&p, &real).is_some(), "{} allowed", p.display());
        }
        mac::allowed(&t.join("obs"));
        // through a symlink elsewhere to a folder in the home's Library or Movies (as Dropbox's ~/Dropbox →
        // ~/Library/CloudStorage/Dropbox), also below it
        for (n, to) in [
            ("lx", "Library/x"),
            ("cs", "Library/CloudStorage/y"),
            ("mz", "Movies/z"),
        ] {
            std::fs::create_dir_all(h.join(to)).unwrap();
            let l = t.join(n);
            std::os::unix::fs::symlink(h.join(to), &l).unwrap();
            for p in [l.clone(), l.join("obs"), l.join("a/b")] {
                assert!(mac::refused(&p, &h).is_some(), "{} allowed", p.display());
            }
        }
        // the backup of the user's OBS settings lands beside X5_OBS, also when it ends with a slash
        for r in ["/s/obs", "/s/obs/", "/s/obs/."] {
            let b = mac::backup_dir(Path::new(r), 7);
            assert_eq!(b, Path::new("/s/obs.user-obs-backup-7"), "{r}");
        }
        // the user's obs-studio a symlink to a folder elsewhere: a write in that folder shows
        let synced = make("synced", &["basic/scenes/"]);
        let link = h.join("Library/obs-studio");
        std::os::unix::fs::symlink(&synced, &link).unwrap();
        let a = mac::snapshot_of(std::slice::from_ref(&link));
        std::fs::write(synced.join("basic/scenes/x5.json"), "{}").unwrap();
        let d = mac::diff(&a, &mac::snapshot_of(&[link]));
        assert!(
            d.iter().any(|l| l.contains("scenes/x5.json")),
            "a write through a symlinked root unseen: {d:?}"
        );
    }
    std::fs::remove_dir_all(&t).unwrap();
}

/// OBS on a fresh config in `cfg` (no first-run wizard, the plugin where users install it), obs-websocket on `port`
/// without auth; up and with our source kind registered. Returns OBS, the websocket and OBS's log file.
#[cfg(target_os = "linux")]
fn launch(cfg: &Path, port: u16) -> (Obs, Ws, PathBuf) {
    fresh(cfg);
    let o = cfg.join("obs-studio");
    let bin = o.join("plugins/x5desk-obs/bin/64bit");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(o.join("plugin_config/obs-websocket")).unwrap();
    std::fs::write(o.join("global.ini"), "[General]\nLastVersion=536936450\n").unwrap();
    std::fs::write(
        o.join("user.ini"),
        "[General]\nFirstRun=true\n[BasicWindow]\nSysTrayEnabled=true\nSysTrayWhenStarted=true\n",
    )
    .unwrap();
    std::fs::write(
        o.join("plugin_config/obs-websocket/config.json"),
        json!({"alerts_enabled": false, "auth_required": false, "first_load": false,
               "server_enabled": true, "server_password": "", "server_port": port})
        .to_string(),
    )
    .unwrap();
    std::fs::copy(built::dylib(), bin.join("x5desk-obs.so")).expect("the built plugin");

    let log = cfg.join("obs-stdout.log");
    let lf = std::fs::File::create(&log).unwrap();
    // OBS's PipeWire camera source asks the camera portal for access. xdg-desktop-portal takes a host app's id from
    // its systemd scope name, so with X5_OBS_PW OBS runs in a scope named with OBS's own app id: the portal then
    // applies the camera permission the user gave OBS (it asks on the desktop if there is none)
    let pw = std::env::var_os("X5_OBS_PW").is_some();
    let mut cmd = Command::new(if pw { "systemd-run" } else { "obs" });
    if pw {
        let unit = format!(
            "--unit=app-com.obsproject.Studio-x5e2e{}.scope",
            std::process::id()
        );
        cmd.args(["--user", "--scope", "--quiet", &unit, "--", "obs"]);
    }
    let obs = Obs(cmd
        .args(["--multi", "--minimize-to-tray", "--disable-shutdown-check"])
        .env("XDG_CONFIG_HOME", cfg)
        .env("QT_QPA_PLATFORM", "xcb")
        .stdin(Stdio::null())
        .stdout(lf.try_clone().unwrap())
        .stderr(lf)
        .spawn()
        .expect("obs"));
    let t = Instant::now();
    let mut ws = loop {
        match Ws::connect(port) {
            Ok(w) => break w,
            Err(e) if t.elapsed() < Duration::from_secs(30) => {
                let _ = e;
                thread::sleep(Duration::from_millis(250));
            }
            Err(e) => panic!("obs-websocket: {e}\n{}", obs_log(&log)),
        }
    };
    // code 207 until OBS finished loading
    let v = loop {
        match ws.try_req("GetVersion", json!({})) {
            Ok(v) => break v,
            Err(e) if t.elapsed() < Duration::from_secs(30) => {
                let _ = e;
                thread::sleep(Duration::from_millis(250));
            }
            Err(e) => panic!("{e}"),
        }
    };
    println!(
        "OBS up after {:.1} s: {}",
        t.elapsed().as_secs_f64(),
        v["obsVersion"]
    );
    let kinds = ws.req("GetInputKindList", json!({}));
    assert!(
        kinds["inputKinds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "x5desk_source"),
        "plugin not loaded: {kinds}\n{}",
        obs_log(&log)
    );
    (obs, ws, log)
}

/// macOS: OBS.app on a fresh throwaway home in `cfg` on renderer `renderer` (no first-run wizard, no permissions
/// dialog, the plugin where users install it), obs-websocket on `port` without auth; up, with our source kind
/// registered, no capture device opened and the renderer asked for loaded. Returns OBS, the websocket and OBS's log.
#[cfg(target_os = "macos")]
fn launch(cfg: &Path, port: u16, renderer: &str) -> (Obs, Ws, PathBuf) {
    // tests run on threads of their own: one OBS at a time, or the next one's guard sees it
    let one = mac::ONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // 1. guards: a panic, never a skip
    mac::allowed(cfg);
    let others = mac::running();
    assert!(
        others.is_empty(),
        "OBS runs (pid {others:?}): quit OBS first; its writes into your OBS settings would look like the test's"
    );
    let m = Command::new("launchctl")
        .arg("managername")
        .output()
        .expect("launchctl");
    assert_eq!(
        String::from_utf8_lossy(&m.stdout).trim(),
        "Aqua",
        "run from a GUI login session (not SSH): OBS and the test must share the bootstrap namespace"
    );
    let bin = std::env::var_os("X5_OBS_BIN").map_or(
        "/Applications/OBS.app/Contents/MacOS/OBS".into(),
        PathBuf::from,
    );
    assert!(
        bin.is_file(),
        "{}: no OBS (X5_OBS_BIN names another)",
        bin.display()
    );
    // 2. the user's OBS files as they are, before this OBS could write any (and a copy, once)
    let before = mac::snapshot();
    let backup = mac::backup();
    // 3. the tree
    fresh(cfg);
    let home = cfg.join("home");
    let o = home.join("Library/Application Support/obs-studio");
    std::fs::create_dir_all(o.join("plugin_config/obs-websocket")).unwrap();
    std::fs::create_dir_all(o.join("plugins")).unwrap();
    std::fs::create_dir_all(cfg.join("tmp")).unwrap();
    // OBS 33.0.3; its permissions dialog shows while MacOSPermissionsDialogLastShown is below its own version
    std::fs::write(
        o.join("global.ini"),
        format!(
            "[General]\nLastVersion=553648131\nMacOSPermissionsDialogLastShown=1000\nEnableAutoUpdates=false\n\
             [Video]\nRenderer={renderer}\n"
        ),
    )
    .unwrap();
    std::fs::write(
        o.join("user.ini"),
        "[General]\nFirstRun=true\n[BasicWindow]\nSysTrayEnabled=true\nSysTrayWhenStarted=true\n",
    )
    .unwrap();
    std::fs::write(
        o.join("plugin_config/obs-websocket/config.json"),
        json!({"alerts_enabled": false, "auth_required": false, "first_load": false,
               "server_enabled": true, "server_password": "", "server_port": port})
        .to_string(),
    )
    .unwrap();
    let how = mac::install(&o.join("plugins"));
    // 4. directly, not through `open`, so the environment reaches it; its own process group, ended with it
    use std::os::unix::process::CommandExt;
    let log = cfg.join("obs-stdout.log");
    let lf = std::fs::File::create(&log).unwrap();
    let mut cmd = Command::new(&bin);
    for (k, _) in std::env::vars_os() {
        if ["XDG_", "X5DESK_", "DYLD_"]
            .iter()
            .any(|p| k.to_string_lossy().starts_with(p))
        {
            cmd.env_remove(k);
        }
    }
    // a Ctrl-C from here until OBS's group is known waits for it
    mac::spawning();
    let child = cmd
        .args([
            "--multi",
            "--minimize-to-tray",
            "--disable-updater",
            "--disable-missing-files-check",
        ])
        .args(["-ApplePersistenceIgnoreState", "YES"])
        .env("HOME", &home)
        .env("CFFIXED_USER_HOME", &home)
        .env("TMPDIR", cfg.join("tmp"))
        .env("X5_OBS_PROBE", "1")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(lf.try_clone().unwrap())
        .stderr(lf)
        .spawn()
        .unwrap_or_else(|e| {
            mac::group(0);
            panic!("OBS: {e}")
        });
    mac::group(child.id() as i32);
    let obs = Obs(child, mac::Guard { before, backup }, one);
    println!("OBS on {renderer} in {}; the plugin {how}", cfg.display());
    // 5. obs-websocket, and OBS done loading (code 207 until then)
    let t = Instant::now();
    let mut ws = loop {
        match Ws::connect(port) {
            Ok(w) => break w,
            Err(_) if t.elapsed() < Duration::from_secs(30) => {
                thread::sleep(Duration::from_millis(250))
            }
            Err(e) => panic!("obs-websocket: {e}\n{}", mac::why(cfg, &log)),
        }
    };
    let v = loop {
        match ws.try_req("GetVersion", json!({})) {
            Ok(v) => break v,
            Err(_) if t.elapsed() < Duration::from_secs(30) => {
                thread::sleep(Duration::from_millis(250))
            }
            Err(e) => panic!("{e}\n{}", mac::why(cfg, &log)),
        }
    };
    println!(
        "OBS up after {:.1} s: {}",
        t.elapsed().as_secs_f64(),
        v["obsVersion"]
    );
    let log = mac::log_file(cfg).unwrap_or(log);
    let kinds = ws.req("GetInputKindList", json!({}));
    let kinds: Vec<&str> = kinds["inputKinds"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        kinds.contains(&"x5desk_source"),
        "plugin not loaded: {kinds:?}\n{}",
        mac::why(cfg, &log)
    );
    // no capture device opened (FirstRun=true): none of these inputs, ids as this OBS lists them
    for k in mac::CAPTURE {
        assert!(kinds.contains(&k), "{k} is no input kind here: {kinds:?}");
    }
    let inputs = ws.req("GetInputList", json!({}));
    let open: Vec<&Value> = inputs["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| mac::CAPTURE.contains(&i["inputKind"].as_str().unwrap_or("")))
        .collect();
    assert!(open.is_empty(), "OBS opened capture devices: {open:?}");
    // the renderer asked for, without a fallback to the other one (OBS 33.0.3's lines, libobs-opengl's and -metal's)
    let l = obs_log(&log);
    let init: Vec<&str> = l
        .lines()
        .filter(|x| x.ends_with("Initializing OpenGL...") || x.ends_with("Initializing Metal..."))
        .collect();
    assert!(
        init.iter()
            .any(|x| x.ends_with(&format!("Initializing {renderer}...")))
            && init.len() == 1,
        "not {renderer} alone: {init:?}\n{l}"
    );
    (obs, ws, log)
}

/// The renderers to run on: `X5_OBS_RENDERER=OpenGL|Metal|both` (default both).
#[cfg(target_os = "macos")]
fn renderers() -> Vec<&'static str> {
    match std::env::var("X5_OBS_RENDERER").as_deref() {
        Err(_) | Ok("both") => vec!["OpenGL", "Metal"],
        Ok("OpenGL") => vec!["OpenGL"],
        Ok("Metal") => vec!["Metal"],
        Ok(r) => panic!("X5_OBS_RENDERER={r}: OpenGL, Metal or both"),
    }
}

/// macOS: `f(renderer, k)` for each of [`renderers`] (k counts them), each run even after another failed; then `test`
/// fails naming those that did.
#[cfg(target_os = "macos")]
fn each(test: &str, f: impl Fn(&str, u16)) {
    let bad: Vec<&str> = renderers()
        .into_iter()
        .zip(0..)
        .filter(|&(r, k)| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(r, k))).is_err()
        })
        .map(|(r, _)| r)
        .collect();
    assert!(bad.is_empty(), "{test} failed on {}", bad.join(" and "));
}

/// The rate in a plugin stats line ("… 29.9 fps shown, …").
#[cfg(target_os = "macos")]
fn fps_of(l: &str) -> f64 {
    l.split(" fps shown")
        .next()
        .and_then(|x| x.rsplit(' ').next())
        .and_then(|x| x.parse().ok())
        .unwrap_or_else(|| panic!("no rate in {l}"))
}

/// macOS: the plugin's stats lines (every 5 s) logged after line `from` of `log`, once there are `n` + 1: the first
/// spans the phase's start and is skipped, each other must show at least `min` fps. A plugin that drops frames fails
/// here.
#[cfg(target_os = "macos")]
fn paced(log: &Path, from: usize, n: usize, min: f64, what: &str) {
    let t = Instant::now();
    let lines = loop {
        let l: Vec<String> = obs_log(log)
            .lines()
            .skip(from)
            .filter(|l| l.contains(" fps shown"))
            .map(Into::into)
            .collect();
        if l.len() > n {
            break l;
        }
        assert!(
            t.elapsed() < Duration::from_secs(5 * n as u64 + 10),
            "{what}: {} of {} stats lines: {l:?}",
            l.len(),
            n + 1
        );
        thread::sleep(Duration::from_millis(250));
    };
    println!("{what}, the plugin's stats:\n{}", lines.join("\n"));
    for l in &lines[1..] {
        assert!(fps_of(l) >= min, "{what}: below {min} fps: {l}");
    }
}

/// macOS: how the plugin hands back replaced frames on renderer `r`, from its startup lines in `log`: once OBS's GL
/// fence behind its draws signalled (OpenGL), or by ticks (Metal); and that no fence failed. The release build
/// (`X5_OBS_BUNDLE`) too, which has no probe: one that fell back to ticks on OpenGL fails here.
#[cfg(target_os = "macos")]
fn released(log: &Path, r: &str) {
    let l = obs_log(log);
    let how = match r {
        "OpenGL" => "once OBS's GL fence behind its draws signalled",
        _ => "2 OBS ticks later (no fence reaches OBS's work)",
    };
    let start = format!("[X5Desk] imports AR24 IOSurfaces on {r} (device type ");
    let lines: Vec<&str> = l.lines().filter(|x| x.contains(&start)).collect();
    assert!(
        !lines.is_empty() && lines.iter().all(|x| x.ends_with(how)),
        "the plugin on {r} does not hand frames back {how}: {lines:?}"
    );
    let bad: Vec<&str> = l
        .lines()
        .filter(|x| x.contains("no OBS's GL fence made") || x.contains("OBS's GL fence failed"))
        .collect();
    assert!(bad.is_empty(), "OBS's GL fences failed: {bad:?}");
}

/// macOS: the isolation of OBS from the user's own: where it may run, the user's OBS files watched and copied, the
/// plugin bundle.
#[cfg(target_os = "macos")]
mod mac {
    use super::{built, obs_log};
    use std::{
        collections::BTreeMap,
        ffi::{CStr, OsStr},
        os::unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, MetadataExt},
        },
        path::{Component, Path, PathBuf},
        process::Command,
        sync::{
            Mutex, Once, OnceLock,
            atomic::{AtomicI32, Ordering::Relaxed},
        },
        time::{Duration, Instant, SystemTime},
    };

    /// The input kinds that open a capture device (OBS 33.0.3's ids, from its `GetInputKindList`).
    pub const CAPTURE: [&str; 3] = [
        "coreaudio_input_capture",
        "coreaudio_output_capture",
        "sck_audio_capture",
    ];

    /// The real home, from the user database: `HOME` is a scratch one when the test runs as it should.
    pub fn home() -> PathBuf {
        let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf = vec![0 as libc::c_char; 16384];
        let mut out = std::ptr::null_mut();
        let r = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                &mut pw,
                buf.as_mut_ptr(),
                buf.len(),
                &mut out,
            )
        };
        assert!(r == 0 && !out.is_null(), "getpwuid_r: {r}");
        let d = unsafe { CStr::from_ptr(pw.pw_dir) };
        PathBuf::from(OsStr::from_bytes(d.to_bytes()))
    }

    /// Held while an OBS of the test runs ([`super::Obs`]): tests run on threads of their own.
    pub static ONE: Mutex<()> = Mutex::new(());

    /// The process group of the test's OBS while it runs, -1 while one is spawned, else 0 ([`forward`]).
    static PGID: AtomicI32 = AtomicI32::new(0);
    /// A signal [`forward`] took while OBS was spawned, for [`group`] to pass on.
    static LATE: AtomicI32 = AtomicI32::new(0);

    /// SIGINT or SIGTERM to the test (Ctrl-C) ends its OBS too, which runs in a process group of its own (the
    /// terminal's Ctrl-C does not reach it), says the user's OBS files go unchecked, then takes its default course.
    /// While OBS is spawned it waits for [`group`]. Only async-signal-safe calls.
    extern "C" fn forward(sig: libc::c_int) {
        let g = PGID.load(Relaxed);
        if g < 0 {
            LATE.store(sig, Relaxed);
            return;
        }
        unsafe {
            if g > 0 {
                libc::kill(-g, libc::SIGTERM);
                let m = b"e2e interrupted: its OBS told to quit; the user's OBS files were not compared after it\n";
                libc::write(2, m.as_ptr().cast(), m.len());
            }
            libc::signal(sig, libc::SIG_DFL);
            libc::raise(sig);
        }
    }

    /// Before OBS is spawned: a SIGINT or SIGTERM waits for [`group`]. The first call installs [`forward`].
    pub fn spawning() {
        handler();
        PGID.store(-1, Relaxed);
    }

    /// The test's OBS runs in process group `pgid` (0: none runs); a signal taken while it was spawned goes on now.
    pub fn group(pgid: i32) {
        handler();
        PGID.store(pgid, Relaxed);
        match LATE.swap(0, Relaxed) {
            0 => {}
            sig => forward(sig),
        }
    }

    fn handler() {
        static ON: Once = Once::new();
        ON.call_once(|| {
            for s in [libc::SIGINT, libc::SIGTERM] {
                let f = forward as extern "C" fn(libc::c_int);
                unsafe { libc::signal(s, f as libc::sighandler_t) };
            }
        });
    }

    /// OBS after its SIGTERM: waited for up to 10 s (then killed), without reaping it, so its process group keeps its
    /// id (the zombie pins it) while the rest of the group is ended and Ctrl-C stops going there ([`group`]); then
    /// reaped. A crash on the way out (a signal), an error status or the kill fails the test.
    pub fn reap(c: &mut std::process::Child) {
        let pid = c.id() as i32;
        let gone = |secs: u64| {
            let t = Instant::now();
            loop {
                let mut i: libc::siginfo_t = unsafe { std::mem::zeroed() };
                let o = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
                let r = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut i, o) };
                let e = std::io::Error::last_os_error().raw_os_error();
                if r == 0 && i.si_pid == pid || r != 0 && e != Some(libc::EINTR) {
                    return true;
                }
                if t.elapsed() >= Duration::from_secs(secs) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        let quit = gone(10);
        if !quit {
            println!("OBS ignored SIGTERM for 10 s, killing it");
            unsafe { libc::kill(pid, libc::SIGKILL) };
            gone(10);
        }
        let mut pids = [0 as libc::pid_t; 64];
        let n = unsafe {
            libc::proc_listpgrppids(pid, pids.as_mut_ptr().cast(), size_of_val(&pids) as i32)
        };
        if pids[..n.clamp(0, 64) as usize]
            .iter()
            .any(|&p| p != 0 && p != pid)
        {
            println!("processes of OBS's group outlived it: killed");
        }
        unsafe { libc::kill(-pid, libc::SIGKILL) };
        group(0);
        let s = c.wait().ok();
        if let Some(s) = s {
            println!("OBS exited: {s}");
        }
        if !(quit && s.is_some_and(|s| s.success())) && !std::thread::panicking() {
            let s = match (quit, s) {
                (true, Some(s)) => s.to_string(),
                _ => "still running after 10 s, killed".into(),
            };
            panic!("OBS did not quit cleanly on SIGTERM: {s}");
        }
    }

    /// (device, inode) of `p`, None while missing: the same folder by another name (another case, a symlink, the
    /// firmlink /System/Volumes/Data) has the same.
    fn node(p: &Path) -> Option<(u64, u64)> {
        std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()))
    }

    /// Panics unless `d` may hold a throwaway OBS ([`refused`] with the real home).
    pub fn allowed(d: &Path) {
        if let Some(why) = refused(d, &home()) {
            panic!("{}: {why}; pick a scratch dir", d.display());
        }
    }

    /// Why `d` may not hold a throwaway OBS for home `h`: not absolute, `h` or above it, in its Library or Movies.
    /// `d` is taken through its symlinks (its longest existing part resolved), then compared by folder ([`node`]), not
    /// by name: with the home and its parents, its existing parents with Library and Movies.
    pub fn refused(d: &Path, h: &Path) -> Option<&'static str> {
        let above: Vec<_> = h.ancestors().filter_map(node).collect();
        let inside: Vec<_> = ["Library", "Movies"]
            .iter()
            .filter_map(|x| node(&h.join(x)))
            .collect();
        if !d.is_absolute() || d.components().any(|c| c == Component::ParentDir) {
            return Some("not an absolute path without ..");
        }
        let real = d
            .ancestors()
            .find_map(|a| {
                let (r, rest) = (std::fs::canonicalize(a).ok()?, d.strip_prefix(a).ok()?);
                Some(if rest.as_os_str().is_empty() {
                    r
                } else {
                    r.join(rest)
                })
            })
            .unwrap_or_else(|| d.into());
        if node(&real).is_some_and(|n| above.contains(&n)) {
            Some("the home folder or above it")
        } else if real
            .ancestors()
            .filter_map(node)
            .any(|n| inside.contains(&n))
        {
            Some("in the home's Library or Movies")
        } else {
            None
        }
    }

    /// The pids of the processes named OBS.
    pub fn running() -> Vec<String> {
        let o = Command::new("pgrep")
            .args(["-x", "OBS"])
            .output()
            .expect("pgrep");
        // 0: some, 1: none; anything else is pgrep failing, which must not read as none
        assert!(
            matches!(o.status.code(), Some(0 | 1)),
            "pgrep -x OBS: {}: {}",
            o.status,
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout)
            .split_whitespace()
            .map(Into::into)
            .collect()
    }

    /// The user's own OBS files: its settings (scenes, profiles, plugin settings, logs), preferences, saved window
    /// state, caches and HTTP storage.
    fn watched() -> Vec<PathBuf> {
        let l = home().join("Library");
        [
            "Application Support/obs-studio",
            "Preferences/com.obsproject.obs-studio.plist",
            "Saved Application State/com.obsproject.obs-studio.savedState",
            "Caches/com.obsproject.obs-studio",
            "HTTPStorages/com.obsproject.obs-studio",
        ]
        .map(|p| l.join(p))
        .into()
    }

    /// Each file and folder under [`watched`]: (folder, size, mtime), None while missing.
    pub type Snap = BTreeMap<PathBuf, Option<(bool, u64, Option<SystemTime>)>>;

    pub fn snapshot() -> Snap {
        snapshot_of(&watched())
    }

    /// Each file and folder under `roots`, walked recursively. A root that is a symlink (say obs-studio moved to a
    /// synced folder) is followed; links below it are not.
    pub fn snapshot_of(roots: &[PathBuf]) -> Snap {
        fn walk(p: &Path, s: &mut Snap, root: bool) {
            let m = if root {
                p.metadata()
            } else {
                p.symlink_metadata()
            }
            .ok();
            s.insert(
                p.into(),
                m.as_ref().map(|m| (m.is_dir(), m.len(), m.modified().ok())),
            );
            if let Some(Ok(d)) = m.filter(|m| m.is_dir()).map(|_| std::fs::read_dir(p)) {
                d.flatten().for_each(|e| walk(&e.path(), s, false));
            }
        }
        let mut s = Snap::new();
        roots.iter().for_each(|p| walk(p, &mut s, true));
        s
    }

    /// What changed from `a` to `b`, a line per path.
    pub fn diff(a: &Snap, b: &Snap) -> Vec<String> {
        let mut v: Vec<String> = a
            .iter()
            .filter(|(p, x)| b.get(*p) != Some(x))
            .map(|(p, x)| format!("{}: {x:?} → {:?}", p.display(), b.get(p).cloned().flatten()))
            .collect();
        v.extend(
            b.iter()
                .filter(|(p, _)| !a.contains_key(*p))
                .map(|(p, y)| format!("{}: new, {y:?}", p.display())),
        );
        v
    }

    fn copy(src: &Path, dst: &Path) -> std::io::Result<()> {
        let m = src.symlink_metadata()?;
        if m.is_dir() {
            std::fs::create_dir(dst)?;
            for e in std::fs::read_dir(src)? {
                let e = e?;
                copy(&e.path(), &dst.join(e.file_name()))?;
            }
            Ok(())
        } else if m.file_type().is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(src)?, dst)
        } else {
            std::fs::copy(src, dst).map(drop)
        }
    }

    static BACKUP: OnceLock<Option<PathBuf>> = OnceLock::new();

    /// Once per test process, before its first OBS: the user's OBS settings (global.ini, user.ini, scenes and profiles
    /// with their stream keys, plugin settings, the preferences) copied to `<X5_OBS>.user-obs-backup-<pid>` (0700,
    /// never deleted by the test), to undo a write the guard finds; None when there are none.
    pub fn backup() -> Option<PathBuf> {
        BACKUP
            .get_or_init(|| {
                let (h, o) = (
                    home(),
                    home().join("Library/Application Support/obs-studio"),
                );
                let have: Vec<PathBuf> = [
                    "global.ini",
                    "user.ini",
                    "basic",
                    "plugin_config",
                    "plugin_manager",
                ]
                .map(|p| o.join(p))
                .into_iter()
                .chain([h.join("Library/Preferences/com.obsproject.obs-studio.plist")])
                .filter(|p| p.symlink_metadata().is_ok())
                .collect();
                if have.is_empty() {
                    println!("the user has no OBS settings to copy");
                    return None;
                }
                let root = std::env::var_os("X5_OBS").expect("X5_OBS");
                let d = backup_dir(Path::new(&root), std::process::id());
                std::fs::DirBuilder::new().mode(0o700).create(&d).unwrap();
                for p in &have {
                    copy(p, &d.join(p.file_name().unwrap())).unwrap();
                }
                println!("the user's OBS settings copied to {}", d.display());
                Some(d)
            })
            .clone()
    }

    /// `<root>.user-obs-backup-<pid>` beside `root` (a trailing slash or `.` in it dropped).
    pub fn backup_dir(root: &Path, pid: u32) -> PathBuf {
        let r = root.components().as_path();
        let n = r
            .file_name()
            .expect("X5_OBS names a folder")
            .to_string_lossy();
        r.with_file_name(format!("{n}.user-obs-backup-{pid}"))
    }

    /// Over one OBS launch: the user's OBS files before it; at drop (OBS and its process group gone, [`reap`]) the
    /// files compared.
    pub struct Guard {
        pub before: Snap,
        pub backup: Option<PathBuf>,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            let d = diff(&self.before, &snapshot());
            if d.is_empty() {
                println!(
                    "the user's OBS files unchanged ({} paths watched)",
                    self.before.len()
                );
                return;
            }
            let m = format!(
                "OBS wrote into the user's settings; the copy from before is in {}:\n{}",
                self.backup
                    .as_ref()
                    .map_or("(none: there was nothing to copy)".into(), |b| b
                        .display()
                        .to_string()),
                d.join("\n")
            );
            if std::thread::panicking() {
                eprintln!("{m}");
            } else {
                panic!("{m}");
            }
        }
    }

    /// `com.apple.quarantine` off `p` and all it holds: ditto keeps it on APFS (clones keep extended attributes).
    fn unquarantine(p: &Path) -> std::io::Result<()> {
        let c = std::ffi::CString::new(p.as_os_str().as_bytes())?;
        let r = unsafe {
            libc::removexattr(
                c.as_ptr(),
                c"com.apple.quarantine".as_ptr(),
                libc::XATTR_NOFOLLOW,
            )
        };
        let e = std::io::Error::last_os_error();
        if r != 0 && e.raw_os_error() != Some(libc::ENOATTR) {
            return Err(e);
        }
        if p.symlink_metadata()?.is_dir() {
            for f in std::fs::read_dir(p)? {
                unquarantine(&f?.path())?;
            }
        }
        Ok(())
    }

    /// x5desk-obs.plugin into `plugins`: `X5_OBS_BUNDLE` as it is (ditto, no re-sign), or a bundle of this test build's
    /// dylib with packaging/macos/obs-plugin.plist, signed ad hoc. Says which.
    pub fn install(plugins: &Path) -> String {
        let b = plugins.join("x5desk-obs.plugin");
        if let Some(src) = std::env::var_os("X5_OBS_BUNDLE").map(PathBuf::from) {
            let st = Command::new("ditto")
                .arg(&src)
                .arg(&b)
                .status()
                .expect("ditto");
            assert!(st.success(), "ditto {}: {st}", src.display());
            unquarantine(&b).unwrap();
            return format!("is {}, as it is", src.display());
        }
        let lib = built::dylib();
        let c = b.join("Contents");
        std::fs::create_dir_all(c.join("MacOS")).unwrap();
        std::fs::create_dir_all(c.join("Resources")).unwrap();
        std::fs::copy(&lib, c.join("MacOS/x5desk-obs")).expect("the built plugin");
        // CFBundleVersion: the UTC build time, as the script's
        let date = Command::new("date")
            .args(["-u", "+%Y%m%d.%H%M%S"])
            .output()
            .expect("date");
        let plist = include_str!("../../../packaging/macos/obs-plugin.plist")
            .replace("@VERSION@", env!("CARGO_PKG_VERSION"))
            .replace("@BUILD@", String::from_utf8_lossy(&date.stdout).trim());
        std::fs::write(c.join("Info.plist"), plist).unwrap();
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/LICENSE"),
            c.join("Resources/LICENSE"),
        )
        .unwrap();
        let o = Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&b)
            .output()
            .expect("codesign");
        assert!(
            o.status.success(),
            "codesign: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        format!("is made from {}", lib.display())
    }

    /// OBS's own log file in the tree `cfg`: the newest in its logs folder.
    pub fn log_file(cfg: &Path) -> Option<PathBuf> {
        let d = cfg.join("home/Library/Application Support/obs-studio/logs");
        let t = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).ok();
        std::fs::read_dir(d)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "txt"))
            .max_by_key(t)
    }

    /// Why OBS did not come up: its log (else its stdout `out`), the lines naming our plugin, the likely causes.
    pub fn why(cfg: &Path, out: &Path) -> String {
        let f = log_file(cfg).unwrap_or(out.into());
        let l = obs_log(&f);
        let ours: Vec<&str> = l.lines().filter(|x| x.contains("x5desk")).collect();
        format!(
            "OBS's log ({}):\n{l}\nits lines naming x5desk: {ours:#?}\nlikely, OBS waits behind a dialog the test \
             can't click: its plugin-failure dialog (x5desk-obs did not load: see those lines), or a permissions or \
             first-run dialog",
            f.display()
        )
    }
}

#[test]
fn obs() {
    let Some(cfg) = root() else {
        println!("X5_OBS (a scratch config dir for an isolated OBS) is unset; skipped");
        return;
    };
    #[cfg(target_os = "linux")]
    obs_in(&cfg, PORT, "");
    #[cfg(target_os = "macos")]
    each("obs", |r, k| obs_in(&cfg.join(r), PORT + 10 * k, r));
}

/// `obs` with OBS's tree in `cfg` and obs-websocket on `port`; macOS: on renderer `r`.
fn obs_in(cfg: &Path, port: u16, r: &str) {
    #[cfg(target_os = "linux")]
    let (obs, mut ws, log) = {
        let _ = r;
        launch(cfg, port)
    };
    #[cfg(target_os = "macos")]
    let (obs, mut ws, log) = launch(cfg, port, r);
    #[cfg(target_os = "linux")]
    let pw = std::env::var_os("X5_OBS_PW").is_some();
    let g = Arc::new(Gpu::new().expect("GPU"));
    #[cfg(target_os = "linux")]
    let sock = {
        let run = std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
        Path::new(&run).join(format!("x5desk-obs-e2e-{}/obs.sock", std::process::id()))
    };
    // macOS: per renderer, so another's sender left serving could not answer
    #[cfg(target_os = "macos")]
    let sock = PathBuf::from(format!(
        "io.github.anlumo.x5desk.test.e2e-{}.{}",
        r.to_lowercase(),
        std::process::id()
    ));
    // macOS: the sender's frame rate, 60 in the load phase
    #[cfg(target_os = "macos")]
    let fps = Arc::new(AtomicU32::new(30));
    let (frame, stats) = (
        Arc::new(AtomicU32::new(0)),
        Arc::new(Mutex::new(Default::default())),
    );
    let start = || {
        let stop = Arc::new(AtomicBool::new(false));
        let (g, p, f, s, x) = (
            g.clone(),
            sock.clone(),
            frame.clone(),
            stats.clone(),
            stop.clone(),
        );
        #[cfg(target_os = "linux")]
        let t = thread::spawn(move || sender(g, p, f, s, x));
        #[cfg(target_os = "macos")]
        let t = {
            let r = fps.clone();
            thread::spawn(move || sender(g, p, f, s, x, r))
        };
        (t, stop)
    };
    #[cfg(target_os = "linux")]
    let mut tx = start();
    #[cfg(target_os = "macos")]
    let mut tx = Tx::from(start());

    ws.req("CreateScene", json!({"sceneName": "x5"}));
    ws.req("SetCurrentProgramScene", json!({"sceneName": "x5"}));
    let s = sock.to_str().unwrap();
    ws.req(
        "CreateInput",
        json!({"sceneName": "x5", "inputName": "x5cam", "inputKind": "x5desk_source",
               "inputSettings": {"socket": s, "source": "360"}}),
    );

    for (k, &(_, name, fmt, w, h, _)) in SRCS.iter().enumerate() {
        let size = (w as usize, h as usize);
        ws.req(
            "SetInputSettings",
            json!({"inputName": "x5cam", "inputSettings": {"source": name}}),
        );
        // until the source shows the new size
        let t = Instant::now();
        let mut sh = ws.shot("x5cam");
        while sh.as_ref().map_or(true, |s| (s.0, s.1) != size)
            && t.elapsed() < Duration::from_secs(5)
        {
            thread::sleep(Duration::from_millis(100));
            sh = ws.shot("x5cam");
        }
        let sh = sh.map(|s| (s.0, s.1));
        assert_eq!(sh, Ok(size), "{name}: never showed\n{}", obs_log(&log));
        println!(
            "{name}: shown after {:.0} ms",
            t.elapsed().as_secs_f64() * 1e3
        );
        thread::sleep(Duration::from_millis(300));
        let mut fs = vec![];
        for _ in 0..3 {
            let t = Instant::now();
            let sh = ws.shot("x5cam").unwrap();
            let (f, m, bad, n) = compare(&sh, frame.load(Relaxed), fmt);
            println!(
                "{name}: frame {f}: max error {m}, {bad} of {n} pixels off by > 2 (screenshot {:.0} ms)",
                t.elapsed().as_secs_f64() * 1e3
            );
            assert!(m <= 2 && bad == 0, "{name} frame {f}: max error {m}");
            fs.push(f);
            thread::sleep(Duration::from_millis(300));
        }
        assert!(
            fs.windows(2).all(|w| w[1] > w[0]),
            "{name}: not moving: {fs:?}"
        );
        let st = stats.lock().unwrap()[k].clone();
        println!(
            "{name}: sender sent {}, skipped {}, modifier {:#x}",
            st.sent,
            st.skipped,
            st.modifier.unwrap()
        );
    }

    // the source list in the properties, from the server's hello
    let items = ws.req(
        "GetInputPropertiesListPropertyItems",
        json!({"inputName": "x5cam", "propertyName": "source"}),
    );
    let names: Vec<&str> = items["propertyItems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["itemName"].as_str().unwrap())
        .collect();
    println!("properties list: {names:?}");
    assert_eq!(names[0], "First available");
    assert!(names[1..].iter().eq(SRCS.iter().map(|s| &s.1)));

    // the app quits and comes back: the source goes blank, then reconnects
    #[cfg(target_os = "linux")]
    {
        tx.1.store(true, Relaxed);
        tx.0.join().unwrap();
    }
    #[cfg(target_os = "macos")]
    tx.stop();
    thread::sleep(Duration::from_millis(500));
    let (_, _, px) = ws.shot("x5cam").unwrap();
    assert!(px.iter().all(|p| *p == [0; 3]), "not blank without the app");
    #[cfg(target_os = "linux")]
    {
        tx = start();
    }
    #[cfg(target_os = "macos")]
    {
        tx = Tx::from(start());
    }
    let t = Instant::now();
    loop {
        let sh = ws.shot("x5cam").unwrap();
        if sh.2.iter().any(|p| *p != [0; 3]) {
            let (f, m, bad, _) = compare(&sh, frame.load(Relaxed), Fmt::Rgba);
            println!(
                "app restarted: frames again after {:.0} ms (frame {f}, max error {m})",
                t.elapsed().as_secs_f64() * 1e3
            );
            assert!(m <= 2 && bad == 0);
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "no reconnect");
        thread::sleep(Duration::from_millis(100));
    }

    // audio meters for our input: a half-scale sine peaks at 0.5 in both channels
    ws.req(
        "SetInputSettings",
        json!({"inputName": "x5cam", "inputSettings": {"source": "360"}}),
    );
    // macOS: from here on the plugin shows the 360 source at the sender's 30 fps
    #[cfg(target_os = "macos")]
    let steady = obs_log(&log).lines().count();
    ws.ev.clear();
    thread::sleep(Duration::from_secs(2));
    ws.req("GetVersion", json!({}));
    let peaks: Vec<Vec<f64>> = ws
        .ev
        .iter()
        .filter(|e| e["eventType"] == "InputVolumeMeters")
        .flat_map(|e| {
            e["eventData"]["inputs"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|i| i["inputName"] == "x5cam")
        .map(|i| {
            i["inputLevelsMul"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c[1].as_f64().unwrap())
                .collect()
        })
        .collect();
    println!(
        "audio: {} meter events, last peaks {:?}",
        peaks.len(),
        peaks.last()
    );
    let tail = &peaks[peaks.len().saturating_sub(10)..];
    assert!(
        !tail.is_empty()
            && tail
                .iter()
                .all(|p| p.len() == 2 && p.iter().all(|v| (v - 0.5).abs() < 0.03)),
        "audio peaks {tail:?}"
    );

    // OBS's own stats, and the plugin's (logged every 5 s)
    thread::sleep(Duration::from_secs(5));
    let st = ws.req("GetStats", json!({}));
    println!(
        "OBS: {:.1} fps, render {:.2} ms avg, {} of {} render frames skipped",
        st["activeFps"].as_f64().unwrap_or(0.),
        st["averageFrameRenderTime"].as_f64().unwrap_or(0.),
        st["renderSkippedFrames"],
        st["renderTotalFrames"]
    );

    // the plugin drew on the renderer asked for, every frame the sender sent; then the release margin under load
    // (OpenGL)
    #[cfg(target_os = "macos")]
    {
        released(&log, r);
        paced(&log, steady, 2, 27.0, "30 fps");
        if r == "OpenGL" {
            load(&mut ws, &log, &fps);
        }
    }

    // crate live's camera node: does the camera portal count it, and does OBS's PipeWire camera source list it
    #[cfg(target_os = "linux")]
    {
        let present = || {
            let o = Command::new("busctl")
                .args([
                    "--user",
                    "get-property",
                    "org.freedesktop.portal.Desktop",
                    "/org/freedesktop/portal/desktop",
                ])
                .args(["org.freedesktop.portal.Camera", "IsCameraPresent"])
                .output();
            o.map_or_else(
                |e| e.to_string(),
                |o| String::from_utf8_lossy(&o.stdout).trim().to_string(),
            )
        };
        let before = present();
        let cam = pw::Cam::new(g.clone(), "X5 Camera e2e", &pw::SIZES, 30).expect("PipeWire node");
        let t = Instant::now();
        while cam.node().is_none() && t.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_millis(500));
        println!(
            "PipeWire node id {:?}; portal IsCameraPresent {before} before, {} with it",
            cam.node(),
            present()
        );
        if !pw {
            println!("X5_OBS_PW unset: OBS's PipeWire camera source not tried");
        } else {
            // feed the node while OBS streams it
            let (feed, cf) = (AtomicBool::new(true), AtomicU32::new(0));
            thread::scope(|sc| {
                sc.spawn(|| {
                    let pat = Pat::new(&g);
                    while feed.load(Relaxed) {
                        if let Ok(Some(fr)) = cam.dequeue() {
                            let f = cf.load(Relaxed) + 1;
                            pat.draw(&g, &fr.img.tex, f);
                            fr.queue(now()).unwrap();
                            cf.store(f, Relaxed);
                        }
                        thread::sleep(Duration::from_millis(33));
                    }
                });
                let r = ws.try_req(
                "CreateInput",
                json!({"sceneName": "x5", "inputName": "pwcam", "inputKind": "pipewire-camera-source",
                       "inputSettings": {}, "sceneItemEnabled": false}),
            );
                let t = Instant::now();
                let mut items = Value::Null;
                while r.is_ok() && t.elapsed() < Duration::from_secs(8) {
                    items = ws
                        .try_req(
                            "GetInputPropertiesListPropertyItems",
                            json!({"inputName": "pwcam", "propertyName": "device_id"}),
                        )
                        .unwrap_or_else(Value::String);
                    if items.to_string().contains("X5 Camera e2e") {
                        break;
                    }
                    thread::sleep(Duration::from_millis(500));
                }
                println!(
                    "OBS's PipeWire camera source ({r:?}) lists after {:.1} s: {items}",
                    t.elapsed().as_secs_f64()
                );
                let dev = items["propertyItems"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|i| i["itemName"] == "X5 Camera e2e");
                if let Some(d) = dev {
                    ws.req(
                    "SetInputSettings",
                    json!({"inputName": "pwcam", "inputSettings": {"device_id": d["itemValue"]}}),
                );
                    let t = Instant::now();
                    let mut sh = ws.shot("pwcam");
                    while sh
                        .as_ref()
                        .map_or(true, |s| s.2.iter().all(|p| *p == [0; 3]))
                        && t.elapsed() < Duration::from_secs(5)
                    {
                        thread::sleep(Duration::from_millis(200));
                        sh = ws.shot("pwcam");
                    }
                    let mode = cam.mode();
                    match (sh, mode) {
                        (Ok(sh), Some(m)) => {
                            let (f, e, bad, n) = compare(&sh, cf.load(Relaxed), m.fmt);
                            println!(
                                "PipeWire camera in OBS: {}x{} shown, stream {m:?}; frame {f}: max error {e}, {bad} of {n} off by > 2",
                                sh.0, sh.1
                            );
                        }
                        (sh, m) => println!(
                            "PipeWire camera in OBS: no picture ({:?}), stream {m:?}",
                            sh.err()
                        ),
                    }
                }
                feed.store(false, Relaxed);
            });
        }
        drop(cam);
    }

    let lines: Vec<String> = obs_log(&log)
        .lines()
        .filter(|l| l.contains("[X5Desk]") || l.contains("x5cam") || l.contains("timestamp"))
        .map(Into::into)
        .collect();
    println!("plugin log:\n{}", lines.join("\n"));
    #[cfg(target_os = "linux")]
    {
        tx.1.store(true, Relaxed);
        tx.0.join().unwrap();
        drop(ws);
        drop(obs);
        let _ = std::fs::remove_dir(sock.parent().unwrap());
    }
    // macOS: OBS quits while the sender still streams frames and audio, as when a user quits OBS while X5Desk is live
    // (it once crashed there, in libobs's audio after its shutdown began): Obs's drop fails unless it exits cleanly
    #[cfg(target_os = "macos")]
    {
        released(&log, r);
        drop(ws);
        drop(obs);
        tx.stop();
    }
}

/// The sharpen filter (OBS 33.0.3's id, from its `GetSourceFilterKindList`).
#[cfg(target_os = "macos")]
const SHARPEN: &str = "sharpness_filter_v2";

/// macOS, OpenGL: the release under load (after spec §7.5): a 3840 × 2160 canvas at 60 fps, the sender at 60 fps, and
/// phases of 20 s with the 360 source in more and more scene items at twice its size, each drawn through a sharpen
/// filter: `X5_OBS_LOAD=<items>,…` (default 12,30). At 12, the spec's load, OBS must render 60 fps and the plugin show
/// the sender's 60. At 30 an M4's OBS still renders about 59 fps, but its GPU runs more than a tick behind (stage 6:
/// 95 % of replaced frames not done by the next tick) and starves the sender's GPU work (its source then shows about
/// 9 fps), so only the probe is checked there. In each phase the plugin's probe must find no `done` sent before OBS's
/// GPU was past its frame; it also says how many frames the fence held past the next tick, and in the heaviest phase
/// that must be half or more (else the load did not put OBS's GPU behind, and a release that came too early would pass
/// unseen). The phases must rise. `X5_OBS_BUNDLE`'s release build has no probe: the load runs, unmeasured.
#[cfg(target_os = "macos")]
fn load(ws: &mut Ws, log: &Path, fps: &AtomicU32) {
    let phases: Vec<usize> = std::env::var("X5_OBS_LOAD").map_or(vec![12, 30], |v| {
        let p = v
            .split(',')
            .map(|x| x.trim().parse().ok().filter(|&n| n > 0));
        p.collect::<Option<_>>().expect("X5_OBS_LOAD=<items>,…")
    });
    // a phase only adds scene items
    assert!(
        !phases.is_empty() && phases.is_sorted_by(|a, b| a < b),
        "X5_OBS_LOAD={phases:?}: the items must rise from phase to phase"
    );
    let heaviest = phases[phases.len() - 1];
    fps.store(60, Relaxed);
    ws.req(
        "SetVideoSettings",
        json!({"baseWidth": 3840, "baseHeight": 2160, "outputWidth": 3840, "outputHeight": 2160,
               "fpsNumerator": 60, "fpsDenominator": 1}),
    );
    let v = ws.req("GetVideoSettings", json!({}));
    assert!(
        [
            &v["baseWidth"],
            &v["baseHeight"],
            &v["fpsNumerator"],
            &v["fpsDenominator"]
        ] == [&json!(3840), &json!(2160), &json!(60), &json!(1)],
        "the canvas did not take the load's settings: {v}"
    );
    let kinds = ws.req("GetSourceFilterKindList", json!({}));
    assert!(
        kinds["sourceFilterKinds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == SHARPEN),
        "no {SHARPEN}: {kinds}"
    );
    ws.req(
        "SetInputSettings",
        json!({"inputName": "x5cam", "inputSettings": {"source": "360"}}),
    );
    ws.req(
        "CreateSourceFilter",
        json!({"sourceName": "x5cam", "filterName": "sharpen", "filterKind": SHARPEN, "filterSettings": {}}),
    );
    let bundle = std::env::var_os("X5_OBS_BUNDLE").is_some();
    if !bundle {
        assert!(
            obs_log(log).contains("release probe: on"),
            "the test build's probe is off"
        );
    }
    // "release probe: N of M frames still in use at done time (F fences failed), L not done by the next tick"
    let n = |l: &str, i: usize| -> u32 {
        let w = l
            .split("release probe: ")
            .nth(1)
            .and_then(|x| x.split(' ').nth(i));
        w.and_then(|x| x.trim_start_matches('(').parse().ok())
            .unwrap_or_else(|| panic!("{l}"))
    };
    let mut have = 1;
    for copies in phases {
        for _ in have..copies {
            ws.req(
                "CreateSceneItem",
                json!({"sceneName": "x5", "sourceName": "x5cam"}),
            );
        }
        have = have.max(copies);
        let items = ws.req("GetSceneItemList", json!({"sceneName": "x5"}))["sceneItems"]
            .as_array()
            .unwrap()
            .clone();
        for i in &items {
            ws.req(
                "SetSceneItemTransform",
                json!({"sceneName": "x5", "sceneItemId": i["sceneItemId"],
                       "sceneItemTransform": {"scaleX": 2.0, "scaleY": 2.0}}),
            );
        }
        let t0 = obs_log(log).lines().count();
        thread::sleep(Duration::from_secs(20));
        let st = ws.req("GetStats", json!({}));
        let lines: Vec<String> = obs_log(log)
            .lines()
            .skip(t0)
            .filter(|l| l.contains("release probe: ") || l.contains(" fps shown"))
            .map(Into::into)
            .collect();
        println!(
            "under load ({} scene items, 3840 × 2160 at 60 fps):\n{}\nOBS: {:.1} fps, render {:.2} ms avg, {} of {} \
             render frames skipped, {} of {} output frames skipped",
            items.len(),
            lines.join("\n"),
            st["activeFps"].as_f64().unwrap_or(0.),
            st["averageFrameRenderTime"].as_f64().unwrap_or(0.),
            st["renderSkippedFrames"],
            st["renderTotalFrames"],
            st["outputSkippedFrames"],
            st["outputTotalFrames"]
        );
        // the spec's load as asked: OBS renders at 60, the plugin shows the sender's 60 fps
        if copies == 12 {
            assert!(
                st["activeFps"].as_f64().unwrap_or(0.) >= 55.0,
                "OBS did not render the load at 60 fps: {st}"
            );
            paced(log, t0, 3, 54.0, "under load, 60 fps");
        }
        if bundle {
            println!("X5_OBS_BUNDLE: a release build, no probe; the release not measured");
            continue;
        }
        let lines: Vec<&String> = lines
            .iter()
            .filter(|l| l.contains("release probe: "))
            .collect();
        let (busy, read, failed, late) = lines.iter().fold((0, 0, 0, 0), |(b, r, f, x), l| {
            (b + n(l, 0), r + n(l, 2), f + n(l, 10), x + n(l, 13))
        });
        assert!(
            lines.len() >= 3 && read > 0,
            "{copies} items: the probe saw no frames: {lines:?}"
        );
        // each whole 5 s window (not the first) read most of the sender's 300 frames
        for l in lines[1..].iter().filter(|_| copies == 12) {
            assert!(n(l, 2) >= 250, "the probe read too few frames: {l}");
        }
        println!(
            "{copies} items: the fence held {late} of {read} replaced frames past the next tick"
        );
        assert!(
            busy == 0 && failed == 0,
            "{copies} items: {busy} of {read} replaced frames still in use when their done went out ({failed} fences \
             failed)"
        );
        // the heaviest load must put OBS's GPU behind, or a release that comes too early would pass unseen
        assert!(
            copies < heaviest || late * 2 >= read,
            "{copies} items: the fence held only {late} of {read} replaced frames past the next tick: the load did \
             not put OBS's GPU behind; raise X5_OBS_LOAD"
        );
    }
}

/// Straight alpha in OBS (`X5_OBS`, its `alpha` folder): a 256 × 64 RGBA source whose alpha rises along x (colour 200,
/// 100, 50) over a blue colour source in a scene. OBS's screenshot of the scene shows c·a + blue·(1 − a) in each pixel
/// (the blend OBS draws a source with: straight alpha, as the app's view source sends a transparent background; a
/// premultiplied source would show c + blue·(1 − a)), blue beside it.
#[test]
fn alpha() {
    let Some(cfg) = root().map(|d| d.join("alpha")) else {
        println!("X5_OBS (a scratch config dir for an isolated OBS) is unset; skipped");
        return;
    };
    #[cfg(target_os = "linux")]
    alpha_in(&cfg, PORT + 2, "");
    #[cfg(target_os = "macos")]
    each("alpha", |r, k| alpha_in(&cfg.join(r), PORT + 2 + 10 * k, r));
}

/// `alpha` with OBS's tree in `cfg` and obs-websocket on `port`; macOS: on renderer `r`.
fn alpha_in(cfg: &Path, port: u16, r: &str) {
    #[cfg(target_os = "linux")]
    let (obs, mut ws, log) = {
        let _ = r;
        launch(cfg, port)
    };
    #[cfg(target_os = "macos")]
    let (obs, mut ws, log) = launch(cfg, port, r);
    let g = Arc::new(Gpu::new().expect("GPU"));
    #[cfg(target_os = "linux")]
    let sock = {
        let run = std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
        Path::new(&run).join(format!("x5desk-obs-alpha-{}/obs.sock", std::process::id()))
    };
    #[cfg(target_os = "macos")]
    let sock = PathBuf::from(format!(
        "io.github.anlumo.x5desk.test.e2e-alpha-{}.{}",
        r.to_lowercase(),
        std::process::id()
    ));
    let (w, h) = (256, 64);
    let stop = Arc::new(AtomicBool::new(false));
    let (g2, p2, s2) = (g.clone(), sock.clone(), stop.clone());
    #[cfg(target_os = "linux")]
    let tx = thread::spawn(move || {
        let pat = Pat::new(&g2);
        let mut s = Server::bind(&p2).unwrap();
        s.add(1, "alpha");
        let mut ring: Option<(Ring, Vec<u64>)> = None;
        while !s2.load(Relaxed) {
            let changed = s.poll();
            if s.watched(1) {
                let m = s.modifiers(1, Fmt::Rgba.drm());
                if ring.as_ref().is_none_or(|r| changed && r.1 != m) {
                    let r = Ring::new(&g2, Fmt::Rgba, w, h, U, &m, 4).unwrap();
                    let f = Format {
                        modifier: r.imgs[0].modifier,
                        w,
                        h,
                        fourcc: Fmt::Rgba.drm(),
                        fps: [30, 1],
                        color: BT709,
                        rate: 0,
                        ch: 0,
                    };
                    s.format(1, f);
                    ring = Some((r, m));
                }
                let r = &mut ring.as_mut().unwrap().0;
                if let Some(i) = r.next(|i| s.busy(1, i as u32)) {
                    let img = &r.imgs[i];
                    img.acquire().unwrap();
                    pat.passes(&g2, &img.tex, 0, &[(4, wgpu::TextureAspect::All)]);
                    let sf = img.release().unwrap();
                    let mut fr = Frame {
                        ts: now(),
                        modifier: img.modifier,
                        w,
                        h,
                        fourcc: Fmt::Rgba.drm(),
                        buf: i as u32,
                        ..Default::default()
                    };
                    for (k, pl) in img.planes.iter().enumerate() {
                        (fr.off[k], fr.stride[k]) = (pl.off, pl.stride);
                    }
                    let fds = [img.fd.as_fd(); 4];
                    s.frame(1, &fr, &fds[..img.planes.len()], Some(sf.as_fd()));
                }
            }
            thread::sleep(Duration::from_millis(33));
        }
    });
    // macOS: a BGRA IOSurface ring, each frame sent once its GPU work is done
    #[cfg(target_os = "macos")]
    let tx = Tx(
        Some(thread::spawn(move || {
            let pat = Pat::new(&g2);
            let mut s = Server::bind(&p2).unwrap();
            s.add(1, "alpha");
            let (mut ring, mut pend) = (None::<Ring>, None::<(usize, iosurf::Done)>);
            let me = thread::current();
            while !s2.load(Relaxed) {
                s.poll();
                if let Some((i, _)) = pend.take_if(|p| p.1.ready().unwrap()) {
                    let img = &ring.as_ref().unwrap().imgs[i];
                    let fr = Frame {
                        ts: now(),
                        w,
                        h,
                        fourcc: Fmt::Bgra.drm(),
                        buf: i as u32,
                        stride: [img.stride, 0, 0, 0],
                        ..Default::default()
                    };
                    s.frame(1, &fr, &[img.port.as_ref()], None);
                }
                if s.watched(1) && pend.is_none() {
                    if ring.is_none() {
                        ring = Some(Ring::new(&g2, w, h, HOLD + 1).unwrap());
                        let f = Format {
                            modifier: 0,
                            w,
                            h,
                            fourcc: Fmt::Bgra.drm(),
                            fps: [30, 1],
                            color: BT709,
                            rate: 0,
                            ch: 0,
                        };
                        s.format(1, f);
                    }
                    let r = ring.as_mut().unwrap();
                    if let Some(i) = r.next(|i| s.busy(1, i as u32)) {
                        pat.passes(&g2, &r.imgs[i].tex, 0, &[(5, wgpu::TextureAspect::All)]);
                        pend = Some((i, r.imgs[i].release(&g2, &me).unwrap()));
                    }
                }
                thread::sleep(Duration::from_millis(33));
            }
        })),
        stop.clone(),
    );
    ws.req("CreateScene", json!({"sceneName": "alpha"}));
    ws.req("SetCurrentProgramScene", json!({"sceneName": "alpha"}));
    ws.req(
        "CreateInput",
        json!({"sceneName": "alpha", "inputName": "blue", "inputKind": "color_source_v3",
               "inputSettings": {"color": 0xffff0000u32, "width": 1920, "height": 1080}}),
    );
    ws.req(
        "CreateInput",
        json!({"sceneName": "alpha", "inputName": "x5alpha", "inputKind": "x5desk_source",
               "inputSettings": {"socket": sock.to_str().unwrap(), "source": "alpha"}}),
    );
    let t = Instant::now();
    while ws
        .shot("x5alpha")
        .map_or(true, |s| (s.0, s.1) != (w as usize, h as usize))
    {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "never showed\n{}",
            obs_log(&log)
        );
        thread::sleep(Duration::from_millis(100));
    }
    thread::sleep(Duration::from_millis(500));
    let sc = ws.shot("alpha").unwrap();
    save(&cfg.join("scene.png"), &sc);
    let (c, b) = ([200.0, 100.0, 50.0], [0.0, 0.0, 255.0]);
    let (mut m, mut bad, mut worst) = (0u8, 0, ([0u8; 3], [0u8; 3], 0, 0));
    for y in 0..h as usize + 16 {
        for x in 0..w as usize + 16 {
            let a = if x < w as usize && y < h as usize {
                x as f64 / 255.0
            } else {
                0.0
            };
            let want: [u8; 3] =
                std::array::from_fn(|i| (c[i] * a + b[i] * (1.0 - a)).round() as u8);
            let got = sc.2[y * sc.0 + x];
            let e = want
                .iter()
                .zip(got)
                .map(|(p, q)| p.abs_diff(q))
                .max()
                .unwrap();
            if e > m {
                (m, worst) = (e, (want, got, x, y));
            }
            bad += (e > 2) as usize;
        }
    }
    println!(
        "alpha over blue in OBS: max error {m} (at ({}, {}): {:?} wanted, {:?} shown), {bad} pixels off by > 2; \
         alpha 0: {:?}, ½: {:?}, 1: {:?}",
        worst.2, worst.3, worst.0, worst.1, sc.2[0], sc.2[128], sc.2[255]
    );
    #[cfg(target_os = "linux")]
    {
        stop.store(true, Relaxed);
        tx.join().unwrap();
    }
    #[cfg(target_os = "macos")]
    {
        tx.stop();
        released(&log, r);
    }
    drop(ws);
    drop(obs);
    #[cfg(target_os = "linux")]
    let _ = std::fs::remove_dir(sock.parent().unwrap());
    assert!(m <= 2, "not straight alpha");
}

/// PNG → width, height, RGB rows, through ffmpeg (test tool).
fn png(p: &Path) -> (usize, usize, Vec<[u8; 3]>) {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(p)
        .output()
        .expect("ffprobe");
    let s = String::from_utf8_lossy(&probe.stdout);
    let wh: Vec<usize> = s.trim().split(',').map(|x| x.parse().unwrap()).collect();
    let o = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(p)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("ffmpeg");
    let px = o.stdout.as_chunks().0.to_vec();
    assert_eq!(px.len(), wh[0] * wh[1]);
    (wh[0], wh[1], px)
}

/// RGB rows → PNG, through ffmpeg (test tool).
fn save(p: &Path, (w, h, px): &(usize, usize, Vec<[u8; 3]>)) {
    let mut c = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            &format!("{w}x{h}"),
        ])
        .args(["-i", "-"])
        .arg(p)
        .stdin(Stdio::piped())
        .spawn()
        .expect("ffmpeg");
    c.stdin
        .take()
        .unwrap()
        .write_all(px.as_flattened())
        .unwrap();
    assert!(c.wait().unwrap().success());
}

/// Max channel error, pixels off by more than 2, between two pictures of the same size.
fn diff(a: &(usize, usize, Vec<[u8; 3]>), b: &(usize, usize, Vec<[u8; 3]>)) -> (u8, usize) {
    assert_eq!((a.0, a.1), (b.0, b.1));
    a.2.iter().zip(&b.2).fold((0, 0), |(m, n), (x, y)| {
        let e = x.iter().zip(y).map(|(p, q)| p.abs_diff(*q)).max().unwrap();
        (m.max(e), n + (e > 2) as usize)
    })
}

/// The app itself with an isolated OBS: `X5_OBS_APP` (a scratch dir), `X5_APP` (the X5Desk binary), `X5_SAMPLES`.
/// First the app opens v635.insv paused on frame 60 (a still picture, RAFT-stitched) on its Live screen and serves
/// OBS on its default socket: OBS shows the `view` and then the `360` source, each screenshot must equal the app's
/// own picture of that source (`grab=`), and once the source is hidden the app renders it no more (its reports count
/// no more frames sent; its screenshot: "not watched"). Then the app plays the file in a loop: the picture moves, and
/// the plugin's statistics give the pacing over 10 s, at least 27 fps shown, in both runs. The app runs on Wayland:
/// it needs the display on.
///
/// macOS: the app serves `io.github.anlumo.x5desk.test.e2e-app.<pid>` (`obsaddr=`), the plugin's `socket` names it.
/// With `X5_OBS` set the test fails while any of the three is missing: only `X5_OBS_NO_APP=1` skips it.
#[test]
fn app() {
    #[cfg(target_os = "macos")]
    {
        if root().is_none() {
            println!("X5_OBS (a scratch config dir for an isolated OBS) is unset; skipped");
            return;
        }
        if std::env::var_os("X5_OBS_NO_APP").is_some_and(|v| v == "1") {
            println!("X5_OBS_NO_APP=1: skipped; the app-to-OBS path was NOT checked");
            return;
        }
    }
    let (Some(cfg), Some(bin), Some(dl)) = (
        std::env::var_os("X5_OBS_APP").map(PathBuf::from),
        std::env::var_os("X5_APP").map(PathBuf::from),
        std::env::var_os("X5_SAMPLES").map(PathBuf::from),
    ) else {
        #[cfg(target_os = "linux")]
        {
            println!("X5_OBS_APP, X5_APP or X5_SAMPLES unset; skipped");
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let no =
                ["X5_OBS_APP", "X5_APP", "X5_SAMPLES"].map(|v| (v, std::env::var_os(v).is_none()));
            let no: Vec<&str> = no.iter().filter(|v| v.1).map(|v| v.0).collect();
            panic!(
                "X5_OBS is set but {} not: the app-to-OBS path would go unchecked (X5_OBS_NO_APP=1 skips it)",
                no.join(", ")
            );
        }
    };
    #[cfg(target_os = "linux")]
    app_in(&cfg, &bin, &dl, PORT + 1, "");
    #[cfg(target_os = "macos")]
    {
        // before any OBS starts: cargo runs this test in crates/obs, so a relative X5_APP is not found
        assert!(
            bin.is_absolute() && bin.is_file(),
            "X5_APP={}: not an absolute path to the X5Desk binary",
            bin.display()
        );
        let v = dl.join("v635.insv");
        assert!(v.is_file(), "{}: missing (X5_SAMPLES)", v.display());
        mac::allowed(&cfg);
        mark(&cfg);
        each("app", |r, k| {
            app_in(&cfg.join(r), &bin, &dl, PORT + 1 + 10 * k, r)
        });
    }
}

/// macOS: the app, killed once dropped if it still runs: after a failed check it would run on, loading the GPU during
/// the next test.
#[cfg(target_os = "macos")]
struct Reap(Child);

#[cfg(target_os = "macos")]
impl Drop for Reap {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

#[cfg(target_os = "macos")]
impl std::ops::Deref for Reap {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

#[cfg(target_os = "macos")]
impl std::ops::DerefMut for Reap {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

/// `app` with OBS's tree and the app's files in `cfg`, obs-websocket on `port`; macOS: on renderer `r`.
fn app_in(cfg: &Path, bin: &Path, dl: &Path, port: u16, r: &str) {
    #[cfg(target_os = "linux")]
    let (obs, mut ws, log) = {
        let _ = r;
        launch(cfg, port)
    };
    #[cfg(target_os = "macos")]
    let (obs, mut ws, log) = launch(cfg, port, r);
    // macOS: a test's own service, never the user's X5Desk's
    #[cfg(target_os = "linux")]
    let (addr, input) = ("", json!({"source": "view"}));
    #[cfg(target_os = "macos")]
    let (addr, input) = {
        let name = format!(
            "io.github.anlumo.x5desk.test.e2e-app-{}.{}",
            r.to_lowercase(),
            std::process::id()
        );
        (
            format!(",obsaddr={name}"),
            json!({"source": "view", "socket": name}),
        )
    };
    let out = cfg.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let start = |name: &str, test: &str, after: u32| {
        let lf = std::fs::File::create(cfg.join(format!("app-{name}.log"))).unwrap();
        Command::new(bin)
            .arg(dl.join("v635.insv"))
            .env("XDG_CONFIG_HOME", cfg.join("app-config"))
            .env("X5DESK_TEST", test)
            .env("X5DESK_SHOT", out.join(format!("app-{name}.png")))
            .env("X5DESK_SHOT_AFTER", after.to_string())
            .stdin(Stdio::null())
            .stdout(lf.try_clone().unwrap())
            .stderr(lf)
            .spawn()
            .expect("x5desk")
    };
    #[cfg(target_os = "macos")]
    let start = |name: &str, test: &str, after: u32| Reap(start(name, test, after));
    let end = |app: &mut Child, name: &str| {
        let t = Instant::now();
        let status = loop {
            if let Some(s) = app.try_wait().unwrap() {
                break s;
            }
            assert!(
                t.elapsed() < Duration::from_secs(90),
                "the app kept running"
            );
            thread::sleep(Duration::from_millis(200));
        };
        let l = std::fs::read_to_string(cfg.join(format!("app-{name}.log"))).unwrap_or_default();
        println!("app ({name}) exited: {status}\n{l}");
    };
    let shown = |ws: &mut Ws, size: (usize, usize)| {
        let t = Instant::now();
        while ws.shot("x5cam").map_or(true, |s| {
            (s.0, s.1) != size || s.2.iter().all(|p| *p == [0; 3])
        }) {
            assert!(
                t.elapsed() < Duration::from_secs(30),
                "{size:?} never showed"
            );
            thread::sleep(Duration::from_millis(200));
        }
        println!("{size:?} shown after {:.1} s", t.elapsed().as_secs_f64());
    };
    // the plugin's statistics (logged every 5 s) over the next 10 s: each period shows at least 27 of the app's 30
    // fps (the GPU is shared with other work)
    let pacing = |ws: &mut Ws, what: &str| {
        let t0 = obs_log(&log).lines().count();
        thread::sleep(Duration::from_secs(11));
        let st = ws.req("GetStats", json!({}));
        let lines: Vec<String> = obs_log(&log)
            .lines()
            .skip(t0)
            .filter(|l| l.contains("fps shown"))
            .map(Into::into)
            .collect();
        println!(
            "pacing over 10 s, {what}:\n{}\nOBS: {:.1} fps, render {:.2} ms avg, {} of {} render frames skipped",
            lines.join("\n"),
            st["activeFps"].as_f64().unwrap_or(0.),
            st["averageFrameRenderTime"].as_f64().unwrap_or(0.),
            st["renderSkippedFrames"],
            st["renderTotalFrames"]
        );
        assert!(lines.len() >= 2);
        for l in &lines {
            let fps: f64 = l
                .split(" fps shown")
                .next()
                .and_then(|x| x.rsplit(' ').next())
                .and_then(|x| x.parse().ok())
                .unwrap();
            assert!(fps >= 27.0, "{l}");
        }
    };
    // a still picture once two screenshots 2 s apart agree (the RAFT stitch replaced the template seam); saved
    let still = |ws: &mut Ws, size: (usize, usize), name: &str| {
        let t = Instant::now();
        let mut last: Option<(usize, usize, Vec<[u8; 3]>)> = None;
        loop {
            assert!(
                t.elapsed() < Duration::from_secs(40),
                "no still {size:?} picture\n{}",
                obs_log(&log)
            );
            let Ok(s) = ws.shot("x5cam") else { continue };
            if (s.0, s.1) != size || s.2.iter().all(|p| *p == [0; 3]) {
                thread::sleep(Duration::from_millis(200));
                continue;
            }
            if last.as_ref().is_some_and(|l| diff(l, &s).0 == 0) {
                println!("{size:?} still after {:.1} s", t.elapsed().as_secs_f64());
                save(&out.join(format!("obs-{name}.png")), &s);
                return s;
            }
            last = Some(s);
            thread::sleep(Duration::from_millis(2000));
        }
    };

    let mut app = start(
        "paused",
        &format!(
            "live,obs{addr},seek=60,grab={}",
            out.join("grab.png").display()
        ),
        // after the source is hidden, about 45 s in
        60,
    );
    ws.req("CreateScene", json!({"sceneName": "x5"}));
    ws.req("SetCurrentProgramScene", json!({"sceneName": "x5"}));
    ws.req(
        "CreateInput",
        json!({"sceneName": "x5", "inputName": "x5cam", "inputKind": "x5desk_source",
               "inputSettings": input}),
    );
    shown(&mut ws, (1920, 1080));
    // the app saved its pictures once the paused frame's RAFT stitch was done: the picture OBS shows from then on
    let t = Instant::now();
    while !std::fs::read_to_string(cfg.join("app-paused.log"))
        .unwrap_or_default()
        .contains("view picture")
    {
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "the app never grabbed its pictures"
        );
        thread::sleep(Duration::from_millis(200));
    }
    println!(
        "the app's pictures after {:.1} s",
        t.elapsed().as_secs_f64()
    );
    let view = still(&mut ws, (1920, 1080), "view");
    pacing(&mut ws, "paused (the same picture each frame)");
    ws.req(
        "SetInputSettings",
        json!({"inputName": "x5cam", "inputSettings": {"source": "360"}}),
    );
    let pano = still(&mut ws, (3840, 1920), "360");
    // hidden: the plugin selects no source, so the app stops rendering it
    let id = ws.req(
        "GetSceneItemId",
        json!({"sceneName": "x5", "sourceName": "x5cam"}),
    )["sceneItemId"]
        .clone();
    let enable = |ws: &mut Ws, on: bool| {
        ws.req(
            "SetSceneItemEnabled",
            json!({"sceneName": "x5", "sceneItemId": id, "sceneItemEnabled": on}),
        );
    };
    enable(&mut ws, false);
    end(&mut app, "paused");
    // hidden, the plugin selected no source: the app's last two reports (5 s apart) count the same frames sent
    let rep: Vec<String> = std::fs::read_to_string(cfg.join("app-paused.log"))
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("x5desk live:"))
        .map(|l| l.split("; OBS ").skip(1).collect::<Vec<_>>().join("; "))
        .collect();
    assert!(
        rep.len() >= 2 && rep[rep.len() - 1] == rep[rep.len() - 2],
        "{rep:?}"
    );
    println!(
        "hidden: the app sent no more frames ({})",
        rep[rep.len() - 1]
    );
    for (name, shot) in [("view", &view), ("360", &pano)] {
        let ours = png(&out.join(format!("grab-{name}.png")));
        let (m, bad) = diff(shot, &ours);
        println!(
            "{name}: OBS screenshot vs the app's picture ({} × {}): max error {m}, {bad} pixels off by > 2",
            ours.0, ours.1
        );
        assert!(m <= 2 && bad == 0, "{name}");
    }

    // playing: shown again, moving
    ws.req(
        "SetInputSettings",
        json!({"inputName": "x5cam", "inputSettings": {"source": "view"}}),
    );
    enable(&mut ws, true);
    let mut app = start("playing", &format!("play,loop,live,obs{addr}"), 30);
    shown(&mut ws, (1920, 1080));
    thread::sleep(Duration::from_secs(3));
    ws.ev.clear();
    pacing(&mut ws, "playing");
    // the file's sound, decoded by the app, in OBS's meters
    let peaks: Vec<f64> = ws
        .ev
        .iter()
        .filter(|e| e["eventType"] == "InputVolumeMeters")
        .flat_map(|e| {
            e["eventData"]["inputs"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|i| i["inputName"] == "x5cam")
        .flat_map(|i| {
            let v = i["inputLevelsMul"].as_array().cloned().unwrap_or_default();
            v.into_iter().map(|c| c[1].as_f64().unwrap_or(0.))
        })
        .collect();
    let max = peaks.iter().copied().fold(0., f64::max);
    let on = peaks.iter().filter(|&&p| p > 0.001).count();
    println!(
        "playing: audio meters {} channel readings, {on} above -60 dBFS, peak {max:.3}",
        peaks.len()
    );
    assert!(on > peaks.len() / 2);
    let a = ws.shot("x5cam").unwrap();
    thread::sleep(Duration::from_millis(500));
    let b = ws.shot("x5cam").unwrap();
    save(&out.join("obs-playing.png"), &b);
    let (m, n) = diff(&a, &b);
    println!("playing: two screenshots 0.5 s apart differ by up to {m} in {n} pixels");
    assert!(n > 10000, "not moving");
    end(&mut app, "playing");
    let lines: Vec<String> = obs_log(&log)
        .lines()
        .filter(|l| l.contains("[X5Desk]"))
        .map(Into::into)
        .collect();
    println!("plugin log:\n{}", lines.join("\n"));
    #[cfg(target_os = "macos")]
    released(&log, r);
    drop(ws);
    drop(obs);
}

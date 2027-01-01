//! macOS: the OBS path across processes. This process serves a source from an `iosurf::Ring` (a pattern whose blue is
//! the frame number, each frame sent once its `Done` is ready); a separately spawned copy of this test binary (filter
//! `child`, the service named in `X5_OBS_MAC`) receives 60 frames, looks each surface up by its port, checks every
//! pixel and hands the frame back. Both sides check the surface ports' send urefs: no right leaks per frame.
#![cfg(target_os = "macos")]

mod mach;

use child::Only;
use live::{
    iosurf::{self, Ring},
    obs::{Client, Format, Frame, HOLD, Msg, Port, Server},
};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use video::Gpu;

const W: u32 = 1280;
const H: u32 = 640;
const FRAMES: u32 = 60;
/// The service the child connects to.
const ENV: &str = "X5_OBS_MAC";
/// The first surface's ID, which the child must not find by ID (the surfaces are not global).
const ENV_ID: &str = "X5_OBS_MAC_ID";
const AR24: u32 = u32::from_le_bytes(*b"AR24");

/// r = x, g = y, b = the frame, a = 255 (each & 255); `iters` makes the pass slow without changing what it writes, so
/// a frame sent before its GPU work is done shows.
const WGSL: &str = r#"
@group(0) @binding(0) var<uniform> u: vec4u;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let x = u32(p.x); let y = u32(p.y);
    var acc = 0.0;
    for (var k = 0u; k < u.y; k++) { acc = fract(acc * 1.618 + f32(k ^ x) * 0.001); }
    var c = vec4f(f32(x & 255u), f32(y & 255u), f32(u.x & 255u), 255.0) / 255.0;
    if (acc < -1.0) { c = vec4f(0.0); }
    return c;
}
"#;

/// Frame `n`'s pixel (x, y) as the surface holds it: B, G, R, A.
fn px(n: u32, x: u32, y: u32) -> [u8; 4] {
    [n as u8, y as u8, x as u8, 255]
}

/// The pattern pass into the ring's `Bgra8Unorm` textures; a uniform buffer per slot.
struct Pat {
    pipe: wgpu::RenderPipeline,
    u: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
}

impl Pat {
    fn new(g: &Gpu, n: usize) -> Pat {
        let d = &g.device;
        let m = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(WGSL.into()),
        });
        let pipe = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("obs_mac"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &m,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &m,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::TextureFormat::Bgra8Unorm.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let u = (0..n)
            .map(|_| {
                let b = d.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: 16,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bg = d.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &pipe.get_bind_group_layout(0),
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: b.as_entire_binding(),
                    }],
                });
                (b, bg)
            })
            .collect();
        Pat { pipe, u }
    }

    /// Frame `n` into slot `i`'s view, submitted.
    fn draw(&self, g: &Gpu, v: &wgpu::TextureView, i: usize, n: u32) {
        let (b, bg) = &self.u[i];
        g.queue
            .write_buffer(b, 0, &[n, 48, 0, 0].map(u32::to_le_bytes).concat());
        let mut e = g.device.create_command_encoder(&Default::default());
        {
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            p.set_pipeline(&self.pipe);
            p.set_bind_group(0, bg, &[]);
            p.draw(0..3, 0..1);
        }
        g.queue.submit([e.finish()]);
    }
}

#[test]
fn obs_mac() {
    let g = Gpu::new().expect("GPU");
    let name = mach::svc("obs-mac");
    let mut s = Server::bind(&name).unwrap();
    s.add(1, "view");
    let mut r = Ring::new(&g, W, H, HOLD + 1).unwrap();
    let pat = Pat::new(&g, r.imgs.len());
    s.format(
        1,
        Format {
            w: W,
            h: H,
            fourcc: AR24,
            fps: [30, 1],
            ..Default::default()
        },
    );
    let mut child = Command::new(std::env::current_exe().unwrap())
        .stdio_only()
        .args(["child", "--exact", "--nocapture", "--test-threads=1"])
        .env(ENV, &name)
        .env(ENV_ID, r.imgs[0].surf.id().to_string())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // frames drawn and not yet sent: (slot, frame number, completion)
    let (mut pend, mut n, mut sent, mut most) = (VecDeque::new(), 0u32, 0u32, 0usize);
    let t = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "the child took over 60 s"
        );
        s.poll();
        // oldest first: Done flips in commit order
        while let Some((i, k, d)) = pend.front() {
            if !iosurf::Done::ready(d).unwrap() {
                break;
            }
            let (i, k): (usize, u32) = (*i, *k);
            let img = &r.imgs[i];
            let f = Frame {
                ts: k as u64,
                w: W,
                h: H,
                fourcc: AR24,
                buf: i as u32,
                stride: [img.stride, 0, 0, 0],
                ..Default::default()
            };
            sent += s.frame(1, &f, &[img.port.as_ref()], None) as u32;
            pend.pop_front();
        }
        most = most.max((0..r.imgs.len() as u32).filter(|&i| s.busy(1, i)).count());
        if s.watched(1) && pend.len() < 2 {
            let busy = |i: usize| s.busy(1, i as u32) || pend.iter().any(|p| p.0 == i);
            if let Some(i) = r.next(busy) {
                pat.draw(&g, &r.imgs[i].view, i, n);
                pend.push_back((i, n, r.imgs[i].release(&g, &thread::current()).unwrap()));
                n += 1;
            }
        }
        thread::park_timeout(Duration::from_millis(2));
    };
    let out = std::io::read_to_string(child.stdout.take().unwrap()).unwrap();
    print!("{out}");
    assert!(status.success(), "the child failed: {status}");
    // libtest's "test child ... " comes first on the line
    let line = out
        .lines()
        .find_map(|l| l.split_once("child: ").map(|x| x.1))
        .expect("the child's summary");
    let v: Vec<u64> = line
        .split_whitespace()
        .take(4)
        .filter_map(|w| w.parse().ok())
        .collect();
    let [frames, bad] = v[..] else {
        panic!("{line}")
    };
    assert!(frames >= FRAMES as u64 && bad == 0, "{line}");
    assert!(most <= HOLD, "the client held {most} frames");
    // the child's death drops its connection; every slot's port still holds its one send uref
    s.poll();
    assert_eq!(s.clients(1), 0);
    for (i, img) in r.imgs.iter().enumerate() {
        assert_eq!(mach::refs(img.port.raw()), 1, "slot {i}");
    }
    println!("parent: {n} frames drawn, {sent} sent, the client held at most {most}");
}

/// The client process: does nothing unless `X5_OBS_MAC` names a service.
#[test]
fn child() {
    let Some(name) = std::env::var_os(ENV) else {
        return;
    };
    // not global: another process can't find the surfaces by ID, only through their ports. (On macOS 27.2 a surface
    // made with kIOSurfaceIsGlobal = kCFBooleanTrue is found here by ID; a CFNumber 1 is ignored and stays local.)
    let id: u32 = std::env::var(ENV_ID).unwrap().parse().unwrap();
    assert!(
        objc2_io_surface::IOSurfaceRef::lookup(id).is_none(),
        "surface {id} is global"
    );
    let mut c = Client::connect(Path::new(&name), 1, &[]).unwrap();
    // frames held until their done: (buf, the surface's port)
    let mut held: VecDeque<(u32, Port)> = VecDeque::new();
    let mut names: HashMap<u32, ()> = HashMap::new();
    let (mut frames, mut bad, mut last) = (0u64, 0u64, None);
    let w = Some(Duration::from_secs(10));
    // after each done: a name's send urefs are the frames still held through it
    let check = |held: &VecDeque<(u32, Port)>, names: &HashMap<u32, ()>| {
        for &n in names.keys() {
            let k = held.iter().filter(|h| h.1.raw() == n).count() as u32;
            match mach::kind(n) {
                Ok(_) => assert!(
                    k > 0 && mach::refs(n) <= k,
                    "name {n:#x}: {} urefs, {k} held",
                    mach::refs(n)
                ),
                Err(e) => assert_eq!((e, k), (mach::KERN_INVALID_NAME, 0), "name {n:#x}"),
            }
        }
    };
    while frames < FRAMES as u64 {
        let Msg::Frame {
            src: 1,
            f,
            mut planes,
            sync: None,
        } = c.recv(w).unwrap()
        else {
            continue;
        };
        let p = planes[0].take().expect("no port");
        assert!(planes.iter().all(Option::is_none) && (f.planes, f.fourcc) == (1, AR24));
        let s = iosurf::lookup(p.raw()).expect("IOSurfaceLookupFromMachPort");
        assert_eq!(
            (s.width(), s.height(), s.pixel_format()),
            (W as usize, H as usize, iosurf::BGRA)
        );
        assert_eq!(s.bytes_per_row(), f.stride[0] as usize);
        let k = f.ts as u32;
        assert!(last.is_none_or(|l| k > l), "frame {k} after {last:?}");
        last = Some(k);
        // without the lock, which would wait for the parent's GPU work: a frame sent too early shows
        bad += iosurf::peek(&s, |b, stride| {
            let mut n = 0;
            for y in 0..H {
                let row = &b[y as usize * stride..][..W as usize * 4];
                for (x, &got) in row.as_chunks::<4>().0.iter().enumerate() {
                    n += (got != px(k, x as u32, y)) as u64;
                }
            }
            n
        });
        names.insert(p.raw(), ());
        held.push_back((f.buf, p));
        frames += 1;
        // hold up to 3, as the plugin does (queue and the frame shown), handing back the oldest
        while held.len() > 3 {
            let (buf, p) = held.pop_front().unwrap();
            drop(p);
            c.done(1, buf).unwrap();
            check(&held, &names);
        }
    }
    while let Some((buf, p)) = held.pop_front() {
        drop(p);
        c.done(1, buf).unwrap();
        check(&held, &names);
    }
    for &n in names.keys() {
        assert_eq!(
            mach::kind(n),
            Err(mach::KERN_INVALID_NAME),
            "name {n:#x} left"
        );
    }
    println!(
        "child: frames {frames} bad {bad} (surfaces {})",
        names.len()
    );
}

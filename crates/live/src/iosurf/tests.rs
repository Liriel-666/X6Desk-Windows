//! The ring on this Mac's GPU: a pattern with alpha rendered into the surfaces and read back under the IOSurface lock;
//! the completion signal's wake, and its order against the frame's writes with several frames in flight and another
//! thread submitting to the same queue.
use super::*;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    thread,
    time::{Duration, Instant},
};

const W: u32 = 3840;
const H: u32 = 1920;

/// r = x, g = y, b = the frame, a = x + y (each & 255), exact in 8 bits and drawn without blending (straight alpha);
/// `iters` makes the pass slow without changing what it writes.
const WGSL: &str = r#"
struct U { frame: u32, iters: u32, w: u32, h: u32 };
@group(0) @binding(0) var<uniform> u: U;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let x = u32(p.x); let y = u32(p.y);
    var acc = 0.0;
    for (var k = 0u; k < u.iters; k++) { acc = fract(acc * 1.618 + f32(k ^ x) * 0.001); }
    var c = vec4f(f32(x & 255u), f32(y & 255u), f32(u.frame & 255u), f32((x + y) & 255u)) / 255.0;
    if (acc < -1.0) { c = vec4f(0.0); }
    return c;
}
"#;

/// Frame `f`'s pixel (x, y) as the surface holds it: B, G, R, A.
fn px(f: u32, x: u32, y: u32) -> [u8; 4] {
    [f as u8, y as u8, x as u8, (x + y) as u8]
}

/// The pattern pass into a `Bgra8Unorm` target; one uniform buffer per frame in flight.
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
            label: Some("iosurf test"),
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

    /// Frame `f` into `v` with uniform buffer `k`, submitted.
    fn draw(&self, g: &Gpu, v: &wgpu::TextureView, k: usize, f: u32, iters: u32) {
        let (b, bg) = &self.u[k];
        let u = [f, iters, W, H].map(u32::to_le_bytes).concat();
        g.queue.write_buffer(b, 0, &u);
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

/// Polls `d` until it is ready, for at most `secs`.
fn wait(d: &Done, secs: f64) -> bool {
    let t = Instant::now();
    while !d.ready().unwrap() {
        if t.elapsed().as_secs_f64() > secs {
            return false;
        }
        std::hint::spin_loop();
    }
    true
}

/// The 4 bytes the completion blit wrote.
fn probe(i: &Image) -> [u8; 4] {
    unsafe { i.probe.contents().cast::<[u8; 4]>().read_volatile() }
}

#[test]
fn ring() {
    let g = Gpu::new().expect("GPU");
    let mut r = Ring::new(&g, W, H, 5).unwrap();
    let p = Pat::new(&g, 1);
    assert_eq!(r.imgs.len(), 5);
    for (i, img) in r.imgs.iter().enumerate() {
        let s = &img.surf;
        assert_eq!(
            (s.pixel_format(), s.width(), s.height()),
            (BGRA, W as usize, H as usize)
        );
        assert!(
            img.stride >= 4 * W && img.stride as usize == s.bytes_per_row(),
            "{i}"
        );
        assert_eq!(img.tex.format(), wgpu::TextureFormat::Bgra8Unorm);
        assert_eq!(lookup(img.port.raw()).map(|l| l.id()), Some(s.id()));
    }
    // round robin past what is busy
    assert_eq!(r.next(|_| false), Some(0));
    assert_eq!(r.next(|i| i == 1), Some(2));
    assert_eq!(r.next(|_| true), None);
    for (i, img) in r.imgs.iter().enumerate() {
        let f = 7 + i as u32 * 50;
        p.draw(&g, &img.view, 0, f, 0);
        let d = img.release(&g, &thread::current()).unwrap();
        assert!(wait(&d, 1.0), "slot {i}: not done in 1 s");
        let (mut bad, mut first, mut alpha) = (0u64, None, [0u64; 4]);
        read(&img.surf, |b, stride| {
            for y in 0..H {
                let row = &b[y as usize * stride..][..W as usize * 4];
                for (x, &got) in row.as_chunks::<4>().0.iter().enumerate() {
                    let want = px(f, x as u32, y);
                    if got != want {
                        bad += 1;
                        first.get_or_insert((x, y, got, want));
                    }
                    alpha[match got[3] {
                        0 => 0,
                        1..=127 => 1,
                        128..=254 => 2,
                        255 => 3,
                    }] += 1;
                }
            }
        });
        assert_eq!(bad, 0, "slot {i}: {bad} wrong pixels, first {first:?}");
        // straight alpha: every class as written, the colour kept where alpha is 0
        assert!(alpha.iter().all(|&n| n > 0), "{alpha:?}");
        assert_eq!(probe(img), px(f, 0, 0));
    }
}

#[test]
fn done_wakes() {
    let g = Gpu::new().expect("GPU");
    let r = Ring::new(&g, 1280, 640, 1).unwrap();
    let p = Pat::new(&g, 1);
    // warm up (pipeline), and use up any wake token this thread holds
    p.draw(&g, &r.imgs[0].view, 0, 1, 0);
    assert!(wait(
        &r.imgs[0].release(&g, &thread::current()).unwrap(),
        5.0
    ));
    // the status flips before Metal runs the handler: let the warm-up's unpark land first, or it could pass for the
    // wake below
    thread::sleep(Duration::from_millis(20));
    thread::park_timeout(Duration::ZERO);
    p.draw(&g, &r.imgs[0].view, 0, 2, 24);
    let d = r.imgs[0].release(&g, &thread::current()).unwrap();
    let t = Instant::now();
    thread::park_timeout(Duration::from_secs(1));
    let woke = t.elapsed();
    assert!(
        woke < Duration::from_millis(900),
        "no wake: parked {woke:?}"
    );
    assert!(wait(&d, 0.05), "woken but not done within 50 ms");
    println!("woken {woke:?} after the release");
}

/// Of 256 samples on a 16 × 16 grid, how many are not frame `f`'s. Read without the lock, as [`peek`] (for 256 pixels
/// only), so the check doesn't rest on what the lock waits for.
fn stale_samples(s: &IOSurfaceRef, f: u32) -> u32 {
    let (stride, b) = (s.bytes_per_row(), s.base_address().as_ptr().cast::<u8>());
    let mut n = 0;
    for j in 0..16 {
        for k in 0..16 {
            let (x, y) = (k * (W - 1) / 15, j * (H - 1) / 15);
            let o = y as usize * stride + x as usize * 4;
            let got = unsafe { b.add(o).cast::<[u8; 4]>().read_volatile() };
            n += (got != px(f, x, y)) as u32;
        }
    }
    n
}

/// Sets the flag when dropped.
struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

#[test]
fn done_order() {
    let g = Gpu::new().expect("GPU");
    let r = Ring::new(&g, W, H, 5).unwrap();
    let p = Pat::new(&g, 5);
    let end = AtomicBool::new(false);
    thread::scope(|sc| {
        // another thread keeps the queue busy with heavy passes of its own
        sc.spawn(|| {
            let q = Pat::new(&g, 1);
            let t = g.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: W,
                    height: H,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let v = t.create_view(&Default::default());
            let mut n = 0u32;
            while !end.load(Relaxed) {
                q.draw(&g, &v, 0, n, 96);
                n += 1;
                // at most a few in flight: wait for this one now and then
                if n.is_multiple_of(3) {
                    let _ = g.device.poll(wgpu::PollType::wait_indefinitely());
                }
            }
        });
        // the loader stops also when an assert below fails, or the scope would wait for it for ever
        let _stop = Stop(&end);
        // 120 frames over the 5 slots, 3 in flight: a slot is drawn again only after its own Done
        let (mut fly, mut f, mut stale, mut checked) = (VecDeque::new(), 0u32, 0u32, 0u32);
        let mut probes = vec![];
        let t = Instant::now();
        while checked < 120 {
            while fly.len() < 3 && f < 120 {
                let i = f as usize % 5;
                p.draw(&g, &r.imgs[i].view, i, f, 96);
                fly.push_back((f, i, r.imgs[i].release(&g, &thread::current()).unwrap()));
                f += 1;
            }
            let (ff, i, d) = fly.front().unwrap();
            if !d.ready().unwrap() {
                assert!(
                    t.elapsed() < Duration::from_secs(30),
                    "frame {ff} never done"
                );
                thread::park_timeout(Duration::from_millis(5));
                continue;
            }
            let (ff, i) = (*ff, *i);
            stale += stale_samples(&r.imgs[i].surf, ff);
            // what the blit read is this frame's (0, 0): it ran after the frame's pass
            if probe(&r.imgs[i]) != px(ff, 0, 0) {
                probes.push((ff, probe(&r.imgs[i])));
            }
            fly.pop_front();
            checked += 1;
        }
        assert_eq!(
            (stale, probes.len()),
            (0, 0),
            "stale samples, frames whose probe was not theirs (the first: {:?})",
            &probes[..probes.len().min(4)]
        );
        println!(
            "120 frames, 3 in flight beside a busy queue: 0 stale, probes right, {:?}",
            t.elapsed()
        );
    });
}

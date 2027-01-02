//! The servers in-process, with clients of the framework in this process (Syphon's messaging needs no run loop): a
//! pattern that changes every frame, read back where a client reads it.
use super::*;
use std::time::{Duration, Instant};

const W: u32 = 1920;
const H: u32 = 1080;
/// 'BGRA'
const BGRA: u32 = 0x42475241;

const WGSL: &str = r#"
@group(0) @binding(0) var<uniform> f: vec4u;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
fn px(r: u32, g: u32, b: u32, a: u32) -> vec4f {
    return vec4f(f32(r), f32(g), f32(b), f32(a)) / 255.0;
}
@fragment fn fs(@builtin(position) q: vec4f) -> @location(0) vec4f {
    let x = u32(q.x); let y = u32(q.y); let n = f.x;
    if (y < 8u) { return px(255u, 0u, 0u, 255u); }
    if (y >= 1072u) { return px(0u, 0u, 255u, 255u); }
    if (x < 480u) { return px(255u, 0u, 255u, 0u); }
    if (x < 960u) { return px((x - 480u) * 255u / 479u, 200u, 40u, 128u); }
    if (x < 1440u) { return px(255u, 200u, 40u, (x - 960u) * 255u / 479u); }
    if (x >= 1888u && y < 40u) { return px(n & 255u, (n >> 8u) & 255u, 77u, 255u); }
    let bx = 1440u + n * 8u % 440u;
    if (x >= bx && x < bx + 40u) { return px(255u, 255u, 255u, 255u); }
    return px(20u, 30u, 90u, 255u);
}
"#;

/// RGBA (straight alpha) of pixel (x, y) in frame `n`, as `WGSL` draws it: red rows at the top and blue ones at the
/// bottom (the right way up as [`read`] turns the surface, which holds the bottom row first), then by column:
/// transparent with its colour kept, a colour ramp at half alpha, an alpha ramp, opaque with a bar that moves 8 px a
/// frame and a block holding the frame number.
fn px(n: u32, x: u32, y: u32) -> [u8; 4] {
    let ramp = |x: u32| (x * 255 / 479) as u8;
    let bx = 1440 + n * 8 % 440;
    match () {
        _ if y < 8 => [255, 0, 0, 255],
        _ if y >= H - 8 => [0, 0, 255, 255],
        _ if x < 480 => [255, 0, 255, 0],
        _ if x < 960 => [ramp(x - 480), 200, 40, 128],
        _ if x < 1440 => [255, 200, 40, ramp(x - 960)],
        _ if x >= W - 32 && y < 40 => [n as u8, (n >> 8) as u8, 77, 255],
        _ if (bx..bx + 40).contains(&x) => [255; 4],
        _ => [20, 30, 90, 255],
    }
}

/// Frame `n` as a Syphon surface holds it: B, G, R, A. The rows of a band (red, with the block, without, blue) are
/// alike, so each band's first row is drawn and copied (a pattern that varied within a band would fail, not pass).
fn want(n: u32) -> Vec<u8> {
    let row = |y| {
        let bgra = (0..W).map(|x| px(n, x, y)).map(|[r, g, b, a]| [b, g, r, a]);
        bgra.collect::<Vec<_>>().concat()
    };
    let bands = [0, 8, 40, H - 8].map(|y| (y, row(y)));
    let mut v = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        let (_, r) = bands.iter().rfind(|(y0, _)| y >= *y0).unwrap();
        v.extend_from_slice(r);
    }
    v
}

/// The pixels where `got` differs from frame `n`: how many, and the first.
fn diff(got: &[u8], n: u32) -> Option<String> {
    let w = want(n);
    if got == w {
        return None;
    }
    if got.len() != w.len() {
        return Some(format!("frame {n}: {} bytes, not {}", got.len(), w.len()));
    }
    let at = |v: &[u8], i: usize| v[i * 4..i * 4 + 4].to_vec();
    let bad: Vec<usize> = (0..w.len() / 4)
        .filter(|&i| at(got, i) != at(&w, i))
        .collect();
    let i = bad[0];
    Some(format!(
        "frame {n}: {} pixels differ, first ({}, {}) BGRA {:?} != {:?}",
        bad.len(),
        i as u32 % W,
        i as u32 / W,
        at(got, i),
        at(&w, i)
    ))
}

/// Draws the pattern into a texture as the app's targets are made (`Rgba8Unorm`; the app's `tex`).
struct Pat {
    t: wgpu::Texture,
    pipe: wgpu::RenderPipeline,
    bg: wgpu::BindGroup,
    u: wgpu::Buffer,
}

impl Pat {
    fn new(g: &Gpu) -> Pat {
        let d = &g.device;
        let f = wgpu::TextureFormat::Rgba8Unorm;
        let t = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("Syphon test"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: f,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let m = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(WGSL.into()),
        });
        let pipe = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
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
                targets: &[Some(f.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let u = d.create_buffer(&wgpu::BufferDescriptor {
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
                resource: u.as_entire_binding(),
            }],
        });
        Pat { t, pipe, bg, u }
    }

    /// Frame `n`, submitted.
    fn draw(&self, g: &Gpu, n: u32) {
        g.queue
            .write_buffer(&self.u, 0, &[n, 0, 0, 0].map(u32::to_le_bytes).concat());
        let v = self.t.create_view(&Default::default());
        let mut e = g.device.create_command_encoder(&Default::default());
        {
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &v,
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
            p.set_bind_group(0, &self.bg, &[]);
            p.draw(0..3, 0..1);
        }
        g.queue.submit([e.finish()]);
    }
}

/// Whether `f` holds within `secs`.
fn until(secs: f64, f: impl Fn() -> bool) -> bool {
    let t = Instant::now();
    while !f() {
        if t.elapsed().as_secs_f64() > secs {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

/// Whether `f` holds throughout `secs`.
fn stays(secs: f64, f: impl Fn() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed().as_secs_f64() < secs {
        if !f() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

/// Draws and publishes frame `n`, waits until each of `cs` has heard of it (one new-frame call each) and returns the
/// first one's image of it, checked against the pattern.
fn frame(
    g: &Gpu,
    p: &Pat,
    s: &mut Server,
    cs: &[&Client],
    n: u32,
) -> Retained<ProtocolObject<dyn MTLTexture>> {
    let seen: Vec<usize> = cs.iter().map(|c| c.frames()).collect();
    p.draw(g, n);
    s.publish(g, &p.t).unwrap();
    for (c, k) in cs.iter().zip(seen) {
        assert!(
            until(2.0, || c.frames() > k),
            "frame {n}: no new-frame call"
        );
        assert_eq!(c.frames(), k + 1, "frame {n}: new-frame calls");
    }
    let img = cs[0].image().expect("no image");
    assert_eq!((img.width(), img.height()), (W as usize, H as usize));
    let (got, fmt) = read(g, &img).unwrap();
    assert_eq!(fmt, BGRA, "the surface's pixel format: {fmt:#010x}");
    if let Some(d) = diff(&got, n) {
        panic!("{d}");
    }
    img
}

/// One server through its life with clients: hasClients, every frame exact (straight alpha, the right way up, BGRA)
/// and the one just published (a pattern that changes every frame: the publish runs after the submits that drew it),
/// two clients, a clear that keeps server and client, a retire that clears what a client kept, a stop with a publish
/// in flight. Fails, naming the script that builds it, without the framework.
#[test]
fn syphon() {
    let lib = lib().unwrap_or_else(|e| panic!("{e}"));
    println!("Syphon.framework: {}", lib.path.display());
    if std::env::var_os("X5DESK_SYPHON").is_none() {
        assert_eq!(lib.path, dev(), "not the one the script builds here");
    }
    let ml = lib.path.join("Resources/default.metallib");
    assert!(
        ml.is_file(),
        "{}: missing ({SCRIPT} builds it)",
        ml.display()
    );
    let g = Gpu::new().expect("GPU");
    let p = Pat::new(&g);
    let name = format!("test {}", std::process::id());
    let mut s = Server::new(&g, &name).unwrap();
    let (n, app) = names(&s.description()).expect("names");
    assert_eq!(n, name);
    assert!(!app.is_empty());
    let id = s.uuid();
    assert!(id.starts_with("info.v002.Syphon."), "UUID {id:?}");
    assert!(!s.clients());

    // one client: false -> true, then 30 frames, each the one just published
    let a = Client::new(&g, &s.description()).unwrap();
    assert!(
        until(3.0, || s.clients()),
        "hasClients: not after a client connected"
    );
    for n in 0..30 {
        frame(&g, &p, &mut s, &[&a], n);
    }
    assert_eq!(a.frames(), 30);

    // two: both hear of a frame; one leaving keeps hasClients, the last leaving clears it
    let b = Client::new(&g, &s.description()).unwrap();
    frame(&g, &p, &mut s, &[&a, &b], 30);
    a.stop();
    assert!(
        stays(0.3, || s.clients()),
        "hasClients: false with a client left"
    );
    frame(&g, &p, &mut s, &[&b], 31);
    b.stop();
    assert!(
        until(3.0, || !s.clients()),
        "hasClients: still true after the last client left"
    );
    drop((a, b));

    // clear (Stop): the surface a client keeps (as OBS does) cleared, server and client kept, frames go on; retire:
    // cleared before the server stops
    let c = Client::new(&g, &s.description()).unwrap();
    assert!(until(3.0, || s.clients()));
    // a client connecting to a server with a surface hears of it once: that call first, not taken for frame 32's
    assert!(
        until(1.0, || c.frames() > 0),
        "no new-frame call at the connection"
    );
    let kept = frame(&g, &p, &mut s, &[&c], 32);
    let zero = |what: &str| {
        let (px, _) = read(&g, &kept).unwrap();
        let k = px.iter().filter(|&&b| b != 0).count();
        assert_eq!(
            k, 0,
            "after the {what} the kept surface holds {k} non-zero bytes"
        );
    };
    s.clear(&g);
    zero("clear");
    assert!(
        c.valid() && s.clients() && s.uuid() == id,
        "the clear stopped it"
    );
    frame(&g, &p, &mut s, &[&c], 33);
    s.retire(&g);
    zero("retire");
    assert!(
        until(3.0, || !c.valid()),
        "the client still valid after the retire"
    );
    drop(c);

    // stopped with a publish in flight
    let mut s = Server::new(&g, &format!("{name} in flight")).unwrap();
    assert_ne!(s.uuid(), id);
    p.draw(&g, 34);
    s.publish(&g, &p.t).unwrap();
    drop(s);
    g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    std::thread::sleep(Duration::from_millis(100));

    announce_request();
}

/// Servers stopped while their last frame's command buffer may still run, whose completion handler (Syphon's) messages
/// the connection manager that -stop frees: 300 rounds of a publish and a drop, the drop after a delay swept across
/// the buffer's run (0 to 1.2 ms), every core busy meanwhile. Without `stop`'s wait for it this crashes (SIGSEGV).
#[test]
fn stop_in_flight() {
    lib().unwrap_or_else(|e| panic!("{e}"));
    let g = Gpu::new().expect("GPU");
    let p = Pat::new(&g);
    p.draw(&g, 0);
    let end = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let n = std::thread::available_parallelism().map_or(4, |n| n.get());
    let load: Vec<_> = (0..n)
        .map(|_| {
            let end = end.clone();
            std::thread::spawn(move || {
                while !end.load(Relaxed) {
                    std::hint::spin_loop();
                }
            })
        })
        .collect();
    let name = format!("test {} stop", std::process::id());
    for i in 0..300u64 {
        let mut s = Server::new(&g, &name).unwrap();
        s.publish(&g, &p.t).unwrap();
        let (t, d) = (Instant::now(), Duration::from_micros(i * 37 % 1200));
        while t.elapsed() < d {
            std::hint::spin_loop();
        }
        drop(s);
    }
    end.store(true, Relaxed);
    load.into_iter().for_each(|t| t.join().unwrap());
}

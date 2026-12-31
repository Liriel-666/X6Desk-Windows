//! Timeline thumbnails: a worker thread decodes and stitches a source file's sync frames (effects's `Clip`, template
//! seam; one frame decoded each, so the preview's decoders keep the hardware) and draws each as a small perspective
//! view (the default framing), read back into egui textures. One file at a time, in the order asked. The Media list's
//! rows take the camera's own thumbnail instead ([`Rows`]).

use eframe::egui;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
};
use video::Gpu;

/// Thumbnail size (a row of 768 bytes: copies need multiples of 256); thumbnails per file at most.
pub const W: u32 = 192;
pub const H: u32 = 108;
// Windows: each thumbnail creates a fresh pair of video decoders and stitcher resources.
// Keep the per-clip GPU allocation bounded; larger batches have caused device loss on high-resolution footage.
const MAX: usize = if cfg!(windows) { 2 } else { 60 };

/// A file's thumbnails: (source time, picture), ascending.
type Shots = Vec<(f64, egui::ColorImage)>;

pub struct Thumbs {
    tx: mpsc::Sender<(String, PathBuf)>,
    rx: mpsc::Receiver<(String, Result<Shots, String>)>,
    /// per file path: (source time, texture), or the failure
    pub map: HashMap<String, Result<Vec<(f64, egui::TextureHandle)>, String>>,
    ctx: egui::Context,
}

impl Thumbs {
    pub fn new(g: &Arc<Gpu>, cx: &stitch::Ctx, ctx: &egui::Context) -> Thumbs {
        let (tx, rq) = mpsc::channel::<(String, PathBuf)>();
        let (rt, rx) = mpsc::channel();
        let (g, cx, c) = (g.clone(), cx.clone(), ctx.clone());
        crate::gpu::spawn("thumbs", move || {
            for (k, p) in rq {
                crate::memlog::log(&g, "before thumbnails");
                let r = crate::export::scoped(&g.device, || shots(&g, &cx, &p));
                crate::memlog::log(&g, "after thumbnails");
                if rt.send((k, r)).is_err() {
                    break;
                }
                c.request_repaint();
            }
        })
        .expect("thumbs thread");
        Thumbs {
            tx,
            rx,
            map: HashMap::new(),
            ctx: ctx.clone(),
        }
    }

    /// Asks for `path`'s thumbnails once.
    pub fn ask(&mut self, path: &str) {
        if !self.map.contains_key(path) {
            self.map.insert(path.into(), Ok(vec![]));
            let _ = self.tx.send((path.into(), PathBuf::from(path)));
        }
    }

    /// Takes finished files.
    pub fn tick(&mut self) {
        while let Ok((k, r)) = self.rx.try_recv() {
            let v = r.map(|v| {
                (v.into_iter().enumerate())
                    .map(|(i, (t, img))| {
                        let tex = self.ctx.load_texture(
                            format!("thumb {k} {i}"),
                            img,
                            egui::TextureOptions::LINEAR,
                        );
                        (t, tex)
                    })
                    .collect()
            });
            if let Err(e) = &v {
                eprintln!("thumbnails {k}: {e}");
            }
            self.map.insert(k, v);
        }
    }

    /// The thumbnail of `path` nearest source time `s`.
    pub fn at(&self, path: &str, s: f64) -> Option<&egui::TextureHandle> {
        let v = self.map.get(path)?.as_ref().ok()?;
        let i = v.partition_point(|x| x.0 < s);
        let j = match (i.checked_sub(1), v.get(i)) {
            (Some(a), Some(b)) if s - v[a].0 < b.0 - s => a,
            (Some(a), None) => a,
            _ => i,
        };
        v.get(j).map(|x| &x.1)
    }

    /// Files still being made.
    pub fn busy(&self) -> bool {
        self.map
            .values()
            .any(|v| v.as_ref().is_ok_and(|v| v.is_empty()))
    }
}

/// A Media row's picture (the camera's trailer thumbnail, as the Library shows it) and length (s).
type Row = (Option<egui::TextureHandle>, f64);
/// A row as read: recording, thumbnail (RGBA, w, h), length.
type Read = (PathBuf, Option<(u32, u32, Vec<u8>)>, f64);

/// The Media list's rows, each read once on a thread of its own: no GPU, unlike a timeline clip's thumbnails.
pub struct Rows {
    /// per recording: its row, none while being read
    map: HashMap<PathBuf, Option<Row>>,
    tx: mpsc::Sender<Read>,
    rx: mpsc::Receiver<Read>,
    ctx: egui::Context,
}

impl Rows {
    pub fn new(ctx: &egui::Context) -> Rows {
        let (tx, rx) = mpsc::channel();
        Rows {
            map: HashMap::new(),
            tx,
            rx,
            ctx: ctx.clone(),
        }
    }

    /// `p`'s row, asked for on first sight.
    pub fn get(&mut self, p: &std::path::Path) -> Option<&Row> {
        if !self.map.contains_key(p) {
            self.map.insert(p.into(), None);
            let (tx, ctx, p) = (self.tx.clone(), self.ctx.clone(), p.to_path_buf());
            thread::spawn(move || {
                let w = crate::library::pair(&p);
                let f = w.main.first().unwrap_or(&p);
                let d = crate::export::probe(f).map_or(0.0, |x| x.1);
                let _ = tx.send((p.clone(), crate::disk::thumb(f), d));
                ctx.request_repaint();
            });
        }
        self.map.get(p)?.as_ref()
    }

    /// Takes the rows read.
    pub fn tick(&mut self) {
        while let Ok((p, t, d)) = self.rx.try_recv() {
            let t = t.map(|(w, h, px)| {
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                (self.ctx).load_texture(format!("row {}", p.display()), img, Default::default())
            });
            self.map.insert(p, Some((t, d)));
        }
    }

    /// Rows still being read.
    pub fn busy(&self) -> bool {
        self.map.values().any(Option::is_none)
    }
}

/// Decodes `p` through to its last thumbnail frame and renders each one; the GPU work under the app's gate.
fn shots(g: &Gpu, cx: &stitch::Ctx, p: &std::path::Path) -> Result<Shots, String> {
    let c = effects::Clip::open(p)?;
    // the frames every video track has as sync samples (X5: every 2 s)
    let m = media::mp4::Mp4::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let v: Vec<&media::mp4::Track> = (m.tracks.iter())
        .filter(|t| {
            matches!(
                t.codec,
                media::mp4::Codec::Hevc { .. } | media::mp4::Codec::Avc { .. }
            )
        })
        .collect();
    let mut ks: Vec<usize> = (0..c.times.len())
        .filter(|&k| v.iter().all(|t| t.samples.get(k).is_some_and(|s| s.sync)))
        .collect();
    let step = ks.len().div_ceil(MAX).max(1);
    ks = ks.into_iter().step_by(step).collect();
    if ks.is_empty() {
        ks.push(0);
    }
    let pv = stitch::Preview::pano(cx, crate::player::FMT);
    let tgt = g.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("thumb"),
        size: wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::player::FMT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let tv = tgt.create_view(&Default::default());
    let v = crate::player::Look::Perspective.view();
    let mut bufs = vec![];
    for &k in &ks {
        crate::export::wait_idle();
        // per thumbnail: a surface configure the UI retries waits for one, not the file's batch
        let _g = crate::GATE.read();
        c.frames(
            g,
            cx,
            512,
            false,
            &[k],
            |k| c.pose(k, None),
            |tex, k| {
                let pano = cx.pano(&tex.create_view(&Default::default()));
                let b = g.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("thumb"),
                    size: (4 * W * H) as u64,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                });
                let mut e = g.device.create_command_encoder(&Default::default());
                pv.render(&mut e, &tv, [W, H], &v, &pano);
                e.copy_texture_to_buffer(
                    tgt.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &b,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(4 * W),
                            rows_per_image: None,
                        },
                    },
                    tgt.size(),
                );
                g.queue.submit([e.finish()]);
                bufs.push((c.times[k], b));
                Ok(())
            },
        )?;
        // lets wgpu free the last thumbnail's textures before the next ones are made
        let _ = g.device.poll(wgpu::PollType::Poll);
    }
    bufs.iter()
        .map(|(t, b)| {
            b.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
            g.device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| e.to_string())?;
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [W as usize, H as usize],
                &b.get_mapped_range(..).expect("mapped"),
            );
            b.unmap();
            Ok((*t, img))
        })
        .collect()
}

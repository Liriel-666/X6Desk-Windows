//! Windows encoder API compatible with export and live-output producers.
//!
//! The input planes and the wgpu buffer-to-NV12/P010 copy are shared with the
//! render/stitch pipeline. Media Foundation H.264/HEVC output is not marked as
//! available until the async MFT drain, parameter-set extraction and packet
//! timestamp path are connected.
use crate::{
    Error, Result, Gpu,
    pic::Codec,
    stream::{Cfg, Packet},
};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};

pub const SLOTS: usize = 4;
const WAIT: std::time::Duration = std::time::Duration::from_millis(50);

/// Four reusable NV12/P010 input frames, writable by wgpu.
pub struct Input {
    tex: Vec<[wgpu::Texture; 2]>,
    deep: bool,
    pub w: u32,
    pub h: u32,
    /// Highest frame index submitted by the producer (exclusive).
    filled: Mutex<u64>,
    /// Highest frame index no longer referenced by the encoder (exclusive).
    done: Mutex<u64>,
    freed: Condvar,
    key: AtomicBool,
    copy: Copy,
}

impl Input {
    /// Allocate the wgpu-side NV12/P010 planes independently of the MFT
    /// worker. Useful for validating the copy path before a codec is activated.
    pub fn new(gpu: &Gpu, cfg: &Cfg) -> Result<Arc<Input>> {
        validate_config(cfg)?;
        let (y_format, uv_format) = if cfg.deep {
            (wgpu::TextureFormat::R16Unorm, wgpu::TextureFormat::Rg16Unorm)
        } else {
            (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)
        };
        let tex = (0..SLOTS).map(|_| [
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Windows encoder luma"),
                size: wgpu::Extent3d { width: cfg.w, height: cfg.h, depth_or_array_layers: 1 },
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                format: y_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            }),
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Windows encoder chroma"),
                size: wgpu::Extent3d { width: cfg.w / 2, height: cfg.h / 2, depth_or_array_layers: 1 },
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                format: uv_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            }),
        ]).collect();
        Ok(Arc::new(Input {
            tex, deep: cfg.deep, w: cfg.w, h: cfg.h,
            filled: Mutex::new(0), done: Mutex::new(0), freed: Condvar::new(),
            key: AtomicBool::new(false), copy: Copy::new(&gpu.device),
        }))
    }

    pub fn planes(&self, frame: u64) -> &[wgpu::Texture; 2] {
        &self.tex[(frame % SLOTS as u64) as usize]
    }

    pub fn acquire(&self, _gpu: &Gpu, frame: u64) -> Result<()> {
        let Some(need) = (frame + 1).checked_sub(SLOTS as u64) else { return Ok(()); };
        let done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        let (done, _) = self.freed.wait_timeout_while(done, WAIT, |n| *n < need)
            .unwrap_or_else(|e| e.into_inner());
        if *done >= need { Ok(()) } else { Err(Error::Full) }
    }

    pub fn release(&self, _gpu: &Gpu, frame: u64) {
        let mut filled = self.filled.lock().unwrap_or_else(|e| e.into_inner());
        *filled = (*filled).max(frame + 1);
    }

    /// The frame was accepted by the encoder and its input surface can be reused.
    pub(crate) fn mark_done(&self, frame: u64) {
        let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        *done = (*done).max(frame + 1);
        self.freed.notify_all();
    }

    /// The highest submitted frame count (exclusive).
    pub(crate) fn filled(&self) -> u64 {
        *self.filled.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn key(&self) {
        self.key.store(true, Relaxed);
    }

    /// Copy the stitcher/export NV12 or P010 buffer into the encoder's wgpu
    /// textures. This path is GPU-side; MF sample submission is separate.
    pub fn copy_buffer(
        &self, gpu: &Gpu, buffer: &wgpu::Buffer, offset: u64, pitch: u32, frame: u64,
    ) -> Result<wgpu::CommandBuffer> {
        let bytes = 1u64 + self.deep as u64;
        let pitch64 = u64::from(pitch);
        let y_bytes = pitch64.checked_mul(u64::from(self.h));
        let total_bytes = pitch64.checked_mul(u64::from(self.h) + u64::from(self.h / 2));
        let uv_offset = y_bytes.and_then(|n| offset.checked_add(n));
        let end = total_bytes.and_then(|n| offset.checked_add(n));
        let Some((uv_offset, end)) = uv_offset.zip(end) else {
            return Err(Error::Bad("encoder buffer layout overflow"));
        };
        let row_bytes = u64::from(self.w).checked_mul(bytes);
        if row_bytes.is_none_or(|row| pitch64 < row)
            || pitch64 % (2 * bytes) != 0
            || offset % (2 * bytes) != 0
            || end > buffer.size()
            || offset > u64::from(u32::MAX)
            || uv_offset > u64::from(u32::MAX)
            || !buffer.usage().contains(wgpu::BufferUsages::STORAGE)
        {
            return Err(Error::Bad("buffer layout does not fit the encoder picture"));
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let [y, uv] = self.planes(frame);
        self.copy.run(gpu, &mut encoder, buffer, y, [offset as u32, pitch, self.deep as u32, 0]);
        self.copy.run(
            gpu, &mut encoder, buffer, uv,
            [uv_offset as u32, pitch, self.deep as u32, 1],
        );
        Ok(encoder.finish())
    }
}

const COPY: &str = r#"
struct P { at: u32, pitch: u32, deep: u32, chroma: u32 }
@group(0) @binding(0) var<storage, read> src: array<u32>;
@group(0) @binding(1) var<uniform> p: P;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}
fn sample(o: u32) -> f32 {
    let word = src[o >> 2u];
    if p.deep == 1u { return f32((word >> ((o & 2u) * 8u)) & 0xffffu) / 65535.0; }
    return f32((word >> ((o & 3u) * 8u)) & 0xffu) / 255.0;
}
@fragment fn fs(@builtin(position) q: vec4f) -> @location(0) vec4f {
    let b = 1u + p.deep;
    let n = 1u + p.chroma;
    let o = p.at + u32(q.y) * p.pitch + u32(q.x) * n * b;
    var v = vec4f(sample(o), 0.0, 0.0, 1.0);
    if p.chroma == 1u { v.y = sample(o + b); }
    return v;
}
"#;

struct Copy {
    pipelines: [wgpu::RenderPipeline; 4],
}
impl Copy {
    fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Windows encoder input copy"),
            source: wgpu::ShaderSource::Wgsl(COPY.into()),
        });
        let pipelines = [
            wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm,
            wgpu::TextureFormat::R16Unorm, wgpu::TextureFormat::Rg16Unorm,
        ].map(|format| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Windows encoder input copy"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader, entry_point: Some("vs"),
                compilation_options: Default::default(), buffers: &[],
            },
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader, entry_point: Some("fs"),
                compilation_options: Default::default(), targets: &[Some(format.into())],
            }),
            multiview_mask: None, cache: None,
        }));
        Self { pipelines }
    }

    fn run(
        &self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder,
        buffer: &wgpu::Buffer, texture: &wgpu::Texture, params: [u32; 4],
    ) {
        let pipeline = &self.pipelines[(params[2] * 2 + params[3]) as usize];
        let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("encoder copy constants"), size: 16,
            usage: wgpu::BufferUsages::UNIFORM, mapped_at_creation: true,
        });
        {
            let mut bytes = [0u8; 16];
            for (i, value) in params.iter().enumerate() {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&value.to_ne_bytes());
            }
            uniform.slice(..).get_mapped_range_mut().expect("uniform buffer mapped at creation")
                .copy_from_slice(&bytes);
        }
        uniform.unmap();
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("encoder copy bindings"), layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: uniform.as_entire_binding() },
            ],
        });
        let view = texture.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("encoder plane copy"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn validate_config(cfg: &Cfg) -> Result<()> {
    if cfg.w == 0 || cfg.h == 0 || cfg.w % 2 != 0 || cfg.h % 2 != 0 {
        return Err(Error::Bad("picture size not even"));
    }
    if cfg.deep && cfg.codec != Codec::H265 {
        return Err(Error::Bad("10-bit encode is H.265 only"));
    }
    Ok(())
}

/// A Windows encoder shell. It owns the same producer-facing surfaces as the
/// other backends; packet generation is withheld until the MF transform worker
/// is connected, rather than returning invalid H.264/HEVC output.
pub struct Encoder {
    pub input: Arc<Input>,
    pub params: Vec<Vec<u8>>,
    pub levels: u32,
    pub frame: u64,
    cfg: Cfg,
}

impl Encoder {
    pub fn new(_gpu: &Gpu, cfg: &Cfg) -> Result<Encoder> {
        validate_config(cfg)?;
        // Probe platform transform presence. The MFT worker must be created
        // and drained on a dedicated COM MTA thread; this shell intentionally
        // refuses to create a nonfunctional Encoder.
        let support = super::mf::hardware_codecs()
            .map_err(|e| Error::Gpu(format!("Media Foundation encoder discovery: {e}")))?;
        let present = match (cfg.codec, cfg.deep) {
            (Codec::H264, false) => support.h264_encode,
            (Codec::H264, true) => false,
            (Codec::H265, false) => support.h265_encode,
            (Codec::H265, true) => support.h265_p010_encode,
        };
        let codec = match (cfg.codec, cfg.deep) {
            (Codec::H264, _) => "H.264",
            (Codec::H265, false) => "H.265 Main",
            (Codec::H265, true) => "H.265/P010",
        };
        if !present {
            return Err(Error::Gpu(format!("no Windows hardware {codec} encoder transform is registered")));
        }
        Err(Error::Gpu(format!(
            "Windows Media Foundation {codec} encoder is detected, but its frame-submission and packet-drain worker is not connected yet"
        )))
    }

    pub fn encode(&mut self, _gpu: &Gpu, _pts: i64) -> Result<u64> {
        Err(Error::Gpu("Windows Media Foundation encoder worker is not connected".into()))
    }

    pub fn packet(&mut self, _packet: &mut Packet, _timeout_ns: u64) -> Result<bool> {
        Ok(false)
    }

    pub fn invalidate(&self) {}
}

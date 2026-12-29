//! Windows encoder API compatible with export and live-output producers.
//!
//! The input planes and the wgpu buffer-to-NV12/P010 copy are shared with the
//! render/stitch pipeline. Frames are read back from D3D12 and submitted to a
//! dedicated Media Foundation MTA worker; access units are converted to the
//! packet contract shared by the MP4 muxer.
use crate::{
    Error, Result, Gpu,
    pic::Codec,
    stream::{Cfg, Packet, Rate},
};
use super::ffmpeg_backend::AmfEncoder;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Condvar, Mutex,
    },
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
    /// Reused per-slot staging buffers; allocating multi-megabyte buffers per frame
    /// made long high-resolution exports needlessly expensive.
    staging: Vec<[wgpu::Buffer; 2]>,
    pitches: [u32; 2],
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
        let bytes_per_sample = if cfg.deep { 2usize } else { 1usize };
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
        let padded = |row: usize| row.checked_add(align - 1)
            .map(|n| n / align * align)
            .ok_or(Error::Bad("encoder readback row pitch overflow"));
        let y_pitch = padded(cfg.w as usize * bytes_per_sample)?;
        let uv_pitch = padded(cfg.w as usize * bytes_per_sample)?;
        let y_size = u64::try_from(y_pitch.checked_mul(cfg.h as usize)
            .ok_or(Error::Bad("encoder luma readback size overflow"))?)
            .map_err(|_| Error::Bad("encoder luma readback is too large"))?;
        let uv_size = u64::try_from(uv_pitch.checked_mul((cfg.h / 2) as usize)
            .ok_or(Error::Bad("encoder chroma readback size overflow"))?)
            .map_err(|_| Error::Bad("encoder chroma readback is too large"))?;
        let pitches = [
            u32::try_from(y_pitch).map_err(|_| Error::Bad("encoder luma row pitch exceeds u32"))?,
            u32::try_from(uv_pitch).map_err(|_| Error::Bad("encoder chroma row pitch exceeds u32"))?,
        ];
        let staging = (0..SLOTS).map(|_| [
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("reusable encoder luma readback"),
                size: y_size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("reusable encoder chroma readback"),
                size: uv_size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
        ]).collect();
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
            staging, pitches,
        }))
    }

    pub fn planes(&self, frame: u64) -> &[wgpu::Texture; 2] {
        &self.tex[(frame % SLOTS as u64) as usize]
    }

    pub fn acquire(&self, _gpu: &Gpu, frame: u64) -> Result<()> {
        let Some(need) = frame.checked_add(1).and_then(|next| next.checked_sub(SLOTS as u64)) else { return Ok(()); };
        let done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        let (done, _) = self.freed.wait_timeout_while(done, WAIT, |n| *n < need)
            .unwrap_or_else(|e| e.into_inner());
        if *done >= need { Ok(()) } else { Err(Error::Full) }
    }

    pub fn release(&self, _gpu: &Gpu, frame: u64) {
        let mut filled = self.filled.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(next) = frame.checked_add(1) {
            *filled = (*filled).max(next);
        }
    }

    /// The frame was accepted by the encoder and its input surface can be reused.
    pub(crate) fn mark_done(&self, frame: u64) {
        let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(next) = frame.checked_add(1) {
            *done = (*done).max(next);
            self.freed.notify_all();
        }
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
        let uv_offset = validate_copy_layout(
            self.w, self.h, self.deep, offset, pitch, buffer.size(),
        )?;
        if !buffer.usage().contains(wgpu::BufferUsages::STORAGE) {
            return Err(Error::Bad("encoder source buffer must have STORAGE usage"));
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

    /// Read one completed NV12/P010 input slot back into tightly packed Y+UV bytes.
    ///
    /// This is the conservative first bridge to Media Foundation: D3D12 textures
    /// are copied through row-pitched staging buffers, then padding is stripped.
    /// The call waits for the GPU and is intentionally synchronous; a later
    /// shared-resource path can remove this readback without changing the worker API.
    pub(crate) fn readback(&self, gpu: &Gpu, frame: u64) -> Result<Vec<u8>> {
        let [y, uv] = self.planes(frame);
        let bytes_per_sample = if self.deep { 2usize } else { 1usize };
        let y_bpp = bytes_per_sample;
        let uv_bpp = bytes_per_sample * 2;
        let y_row = (self.w as usize).checked_mul(y_bpp)
            .ok_or(Error::Bad("encoder luma row size overflow"))?;
        let uv_row = (self.w as usize / 2).checked_mul(uv_bpp)
            .ok_or(Error::Bad("encoder chroma row size overflow"))?;
        let y_pitch = self.pitches[0] as usize;
        let uv_pitch = self.pitches[1] as usize;
        let slot = (frame % SLOTS as u64) as usize;
        let y_buffer = &self.staging[slot][0];
        let uv_buffer = &self.staging[slot][1];
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("encoder NV12/P010 readback"),
        });
        encoder.copy_texture_to_buffer(
            y.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &y_buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.pitches[0]),
                    rows_per_image: Some(self.h),
                },
            },
            wgpu::Extent3d { width: self.w, height: self.h, depth_or_array_layers: 1 },
        );
        encoder.copy_texture_to_buffer(
            uv.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &uv_buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.pitches[1]),
                    rows_per_image: Some(self.h / 2),
                },
            },
            wgpu::Extent3d { width: self.w / 2, height: self.h / 2, depth_or_array_layers: 1 },
        );
        gpu.queue.submit([encoder.finish()]);

        let (tx, rx) = std::sync::mpsc::channel();
        let y_tx = tx.clone();
        y_buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| { let _ = y_tx.send((0u8, result)); });
        uv_buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| { let _ = tx.send((1u8, result)); });
        gpu.device.poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| Error::Gpu(format!("waiting for encoder texture readback failed: {e}")))?;
        let mut mapped = [false; 2];
        for _ in 0..2 {
            let (which, result) = rx.recv()
                .map_err(|e| Error::Gpu(format!("encoder readback callback was lost: {e}")))?;
            result.map_err(|e| Error::Gpu(format!("mapping encoder staging buffer failed: {e}")))?;
            mapped[which as usize] = true;
        }
        if !mapped.into_iter().all(|v| v) {
            return Err(Error::Gpu("encoder readback did not map both planes".into()));
        }
        let total = y_row.checked_mul(self.h as usize)
            .and_then(|n| n.checked_add(uv_row.checked_mul((self.h / 2) as usize)?))
            .ok_or(Error::Bad("encoder packed frame size overflow"))?;
        let mut packed = Vec::with_capacity(total);
        for (buffer, pitch, row_bytes, rows) in [
            (&y_buffer, y_pitch, y_row, self.h as usize),
            (&uv_buffer, uv_pitch, uv_row, (self.h / 2) as usize),
        ] {
            let view = buffer.slice(..).get_mapped_range()
                .map_err(|e| Error::Gpu(format!("reading mapped encoder staging buffer failed: {e}")))?;
            for row in 0..rows {
                let start = row * pitch;
                packed.extend_from_slice(&view[start..start + row_bytes]);
            }
        }
        y_buffer.unmap();
        uv_buffer.unmap();
        Ok(packed)
    }
}

/// Validate the byte layout consumed by the WGSL copy shader and return the UV-plane offset.
fn validate_copy_layout(
    width: u32, height: u32, deep: bool, offset: u64, pitch: u32, buffer_size: u64,
) -> Result<u32> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err(Error::Bad("encoder picture size must be positive and even"));
    }
    let bytes = 1u64 + u64::from(deep);
    let pitch = u64::from(pitch);
    let alignment = 2 * bytes;
    let row_bytes = u64::from(width).checked_mul(bytes);
    let y_bytes = pitch.checked_mul(u64::from(height));
    let total_bytes = pitch.checked_mul(u64::from(height) + u64::from(height / 2));
    let uv_offset = y_bytes.and_then(|n| offset.checked_add(n));
    let end = total_bytes.and_then(|n| offset.checked_add(n));
    let Some((row_bytes, uv_offset, end)) = row_bytes.zip(uv_offset).zip(end)
        .map(|((row, uv), end)| (row, uv, end)) else {
        return Err(Error::Bad("encoder buffer layout overflow"));
    };
    // The shader adds row/column byte offsets in u32 before indexing its
    // storage array. Requiring the exclusive end <= 2^32 prevents wraparound
    // even when the underlying GPU buffer itself is larger than 4 GiB.
    let shader_address_limit = u64::from(u32::MAX) + 1;
    if pitch < row_bytes
        || pitch % alignment != 0
        || offset % alignment != 0
        || end > buffer_size
        || end > shader_address_limit
        || offset > u64::from(u32::MAX)
        || uv_offset > u64::from(u32::MAX)
    {
        return Err(Error::Bad("buffer layout does not fit the encoder picture"));
    }
    Ok(uv_offset as u32)
}

#[cfg(test)]
mod copy_layout_tests {
    use super::validate_copy_layout;

    #[test]
    fn accepts_nv12_and_p010_layouts() {
        assert_eq!(validate_copy_layout(1920, 1080, false, 0, 1920, 1920 * 1080 * 3 / 2).unwrap(), 1920 * 1080);
        assert_eq!(validate_copy_layout(1920, 1080, true, 0, 3840, 3840 * 1080 * 3 / 2).unwrap(), 3840 * 1080);
    }

    #[test]
    fn rejects_shader_address_wrap_even_when_buffer_is_large_enough() {
        let offset = u64::from(u32::MAX) - 63;
        assert!(validate_copy_layout(64, 2, false, offset, 64, u64::MAX).is_err());
    }

    #[test]
    fn rejects_arithmetic_overflow_and_short_buffers() {
        assert!(validate_copy_layout(2, 2, false, u64::MAX - 1, 2, u64::MAX).is_err());
        assert!(validate_copy_layout(4, 2, false, 0, 4, 11).is_err());
    }

    #[test]
    fn rejects_invalid_pitch_and_dimensions() {
        assert!(validate_copy_layout(4, 2, false, 0, 3, 32).is_err());
        assert!(validate_copy_layout(3, 2, false, 0, 4, 32).is_err());
        assert!(validate_copy_layout(4, 2, true, 0, 8, 23).is_err());
        assert_eq!(validate_copy_layout(4, 2, true, 0, 8, 24).unwrap(), 16);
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

/// Split an Annex-B access unit into NAL ranges without start codes or trailing zero bytes.
fn split_annex_b(data: &[u8], out: &mut Vec<std::ops::Range<usize>>) {
    out.clear();
    let mut i = 0usize;
    let mut start = None;
    while i + 2 < data.len() {
        let prefix = if i + 3 < data.len() && data[i..i + 4] == [0, 0, 0, 1] {
            4
        } else if data[i..i + 3] == [0, 0, 1] {
            3
        } else {
            i += 1;
            continue;
        };
        if let Some(s) = start {
            let mut end = i;
            while end > s && data[end - 1] == 0 { end -= 1; }
            if end > s { out.push(s..end); }
        }
        start = Some(i + prefix);
        i += prefix;
    }
    if let Some(s) = start {
        let mut end = data.len();
        while end > s && data[end - 1] == 0 { end -= 1; }
        if end > s { out.push(s..end); }
    }
}

/// Split an access unit into NAL ranges. Media Foundation encoders can expose
/// either Annex-B start codes or four-byte big-endian length prefixes. The
/// latter is normalized here; MP4 packet assembly always emits Annex-B.
fn split_access_unit(data: &[u8], out: &mut Vec<std::ops::Range<usize>>) -> bool {
    split_annex_b(data, out);
    if !out.is_empty() { return true; }
    out.clear();
    let mut offset = 0usize;
    while offset < data.len() {
        let Some(header) = data.get(offset..offset.saturating_add(4)) else { out.clear(); return false; };
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        offset += 4;
        let Some(end) = offset.checked_add(length) else { out.clear(); return false; };
        if length == 0 || end > data.len() { out.clear(); return false; }
        out.push(offset..end);
        offset = end;
    }
    !out.is_empty()
}

/// Whether an Annex-B access unit contains an H.264 IDR or HEVC IRAP picture.
fn has_random_access_nal(codec: Codec, data: &[u8], nals: &[std::ops::Range<usize>]) -> bool {
    nals.iter().any(|r| {
        let Some(&first) = data.get(r.start) else { return false; };
        match codec {
            Codec::H264 => first & 0x1f == 5,
            Codec::H265 => (first >> 1) & 0x3f >= 16 && (first >> 1) & 0x3f <= 21,
        }
    })
}

fn validate_config(cfg: &Cfg) -> Result<()> {
    if cfg.w == 0 || cfg.h == 0 || cfg.w % 2 != 0 || cfg.h % 2 != 0 {
        return Err(Error::Bad("picture size not even"));
    }
    if cfg.fps.contains(&0) || cfg.gop == 0 || cfg.chroma > 5 {
        return Err(Error::Bad("frame rate, GOP, or chroma location is invalid"));
    }
    if cfg.vbv == 0 && !matches!(cfg.rate, Rate::Qp(_)) {
        return Err(Error::Bad("rate-control buffer must be positive for CBR/VBR"));
    }
    if cfg.deep && cfg.codec != Codec::H265 {
        return Err(Error::Bad("10-bit encode is H.265 only"));
    }
    Ok(())
}

/// Windows Media Foundation encoder connected to the export-facing API.
pub struct Encoder {
    pub input: Arc<Input>,
    /// Codec parameter sets collected from the first encoder access unit.
    pub params: Vec<Vec<u8>>,
    pub levels: u32,
    pub frame: u64,
    cfg: Cfg,
    worker: Box<dyn super::worker::EncoderBackend>,
    packets: VecDeque<Packet>,
    next_packet: u64,
    next_dts: u64,
}

impl Encoder {
    pub fn new(gpu: &Gpu, cfg: &Cfg) -> Result<Encoder> {
        validate_config(cfg)?;
        let bitrate = match cfg.rate {
            Rate::Cbr(rate) | Rate::Vbr(rate, _) => rate,
            Rate::Qp(_) => {
                let pixels = u64::from(cfg.w) * u64::from(cfg.h);
                (pixels.saturating_mul(u64::from(cfg.fps[0])).saturating_mul(3)
                    / u64::from(cfg.fps[1]).max(1)).clamp(2_000_000, 80_000_000)
            }
        };
        let bitrate = u32::try_from(bitrate)
            .map_err(|_| Error::Bad("Media Foundation bitrate exceeds 32-bit range"))?;
        let adapter = gpu.adapter.get_info();
        let worker: Box<dyn super::worker::EncoderBackend> = if adapter.vendor == 0x1002 {
            match AmfEncoder::new(cfg.codec, cfg.w, cfg.h, cfg.deep, cfg.fps, bitrate, cfg.gop) {
                Ok(encoder) => {
                    eprintln!("x5desk: FFmpeg AMD AMF {} encoder ready on {} ({}x{})",
                        if cfg.codec == Codec::H265 { "HEVC" } else { "H.264" },
                        adapter.name, cfg.w, cfg.h);
                    Box::new(encoder)
                }
                Err(amf_error) => {
                    eprintln!("x5desk: AMD AMF unavailable ({amf_error}); trying Media Foundation");
                    Box::new(super::worker::EncoderWorker::new(
                        adapter.clone(), cfg.codec, cfg.w, cfg.h, cfg.deep, cfg.fps, bitrate, cfg.gop,
                    ).map_err(|e| Error::Gpu(format!("Windows encoder startup (AMF: {amf_error}; Media Foundation: {e})")))?)
                }
            }
        } else {
            Box::new(super::worker::EncoderWorker::new(
                adapter.clone(), cfg.codec, cfg.w, cfg.h, cfg.deep, cfg.fps, bitrate, cfg.gop,
            ).map_err(|e| Error::Gpu(format!("Windows encoder startup: {e}")))?)
        };
        let input = Input::new(gpu, cfg)?;
        Ok(Encoder {
            input, params: Vec::new(), levels: 1, frame: 0, cfg: *cfg,
            worker, packets: VecDeque::new(), next_packet: 0, next_dts: 0,
        })
    }

    pub fn encode(&mut self, gpu: &Gpu, pts: i64) -> Result<u64> {
        let frame = self.frame;
        if frame >= self.input.filled() {
            return Err(Error::Bad("encode of a frame not released"));
        }
        let bytes = self.input.readback(gpu, frame)?;
        self.input.mark_done(frame);
        let scale = 10_000_000i128 * i128::from(self.cfg.fps[1]);
        let timestamp = i64::try_from(i128::from(pts) * scale / i128::from(self.cfg.fps[0]))
            .map_err(|_| Error::Bad("encoder timestamp overflow"))?;
        let duration = i64::try_from(scale / i128::from(self.cfg.fps[0]))
            .map_err(|_| Error::Bad("encoder frame duration overflow"))?;
        let requested_keyframe = self.input.key.swap(false, Relaxed);
        let force_keyframe = frame == 0 || frame % u64::from(self.cfg.gop) == 0 || requested_keyframe;
        let samples = self.worker.submit(bytes, timestamp, duration, force_keyframe)
            .map_err(|e| Error::Gpu(format!("Media Foundation frame submission: {e}")))?;
        self.accept_samples(samples)?;
        self.frame += 1;
        Ok(frame)
    }

    /// Drain delayed pictures after the producer closes its frame channel.
    pub fn finish(&mut self) -> Result<()> {
        let samples = self.worker.drain()
            .map_err(|e| Error::Gpu(format!("draining Media Foundation encoder: {e}")))?;
        self.accept_samples(samples)
    }

    fn accept_samples(&mut self, samples: Vec<super::worker::EncodedPacket>) -> Result<()> {
        for sample in samples {
            let mut ranges = Vec::new();
            if !split_access_unit(&sample.data, &mut ranges) {
                return Err(Error::Gpu("Media Foundation encoder returned an invalid NAL access unit (expected Annex-B or four-byte length prefixes)".into()));
            }
            let mut packet = Packet::default();
            let mut key = false;
            for range in ranges {
                let nal = &sample.data[range];
                let Some(&first) = nal.first() else { continue };
                let kind = match self.cfg.codec {
                    Codec::H264 => first & 0x1f,
                    Codec::H265 => (first >> 1) & 0x3f,
                };
                let parameter_set = match self.cfg.codec {
                    Codec::H264 => matches!(kind, 7 | 8),
                    Codec::H265 => matches!(kind, 32 | 33 | 34),
                };
                if parameter_set {
                    if !self.params.iter().any(|existing| existing == nal) {
                        self.params.push(nal.to_vec());
                    }
                    continue;
                }
                packet.data.extend_from_slice(&[0, 0, 0, 1]);
                let start = packet.data.len();
                packet.data.extend_from_slice(nal);
                packet.nals.push(start..packet.data.len());
                key |= match self.cfg.codec {
                    Codec::H264 => kind == 5,
                    Codec::H265 => (16..=21).contains(&kind),
                };
            }
            if packet.nals.is_empty() {
                continue;
            }
            if self.params.is_empty() {
                return Err(Error::Gpu("Media Foundation encoder did not provide the codec parameter sets required for MP4".into()));
            }
            // Input timestamps are quantized to 100-ns units. Round when
            // mapping them back to frame ticks so rates such as 30000/1001 do
            // not map every few frames to the preceding frame.
            let frame_scale = 10_000_000i128 * i128::from(self.cfg.fps[1]);
            let frame_pts = i64::try_from(
                (i128::from(sample.timestamp_100ns) * i128::from(self.cfg.fps[0])
                    + frame_scale / 2) / frame_scale,
            ).map_err(|_| Error::Bad("encoded timestamp overflow"))?;
            if frame_pts < 0 {
                return Err(Error::Gpu("Media Foundation encoder returned a negative presentation timestamp".into()));
            }
            packet.frame = frame_pts as u64;
            packet.pts = frame_pts;
            packet.dts = i64::try_from(self.next_dts)
                .map_err(|_| Error::Bad("encoded decode timestamp overflow"))?;
            self.next_dts = self.next_dts.checked_add(1)
                .ok_or(Error::Bad("encoded decode timestamp overflow"))?;
            packet.key = key;
            self.packets.push_back(packet);
        }
        Ok(())
    }

    pub fn packet(&mut self, packet: &mut Packet, _timeout_ns: u64) -> Result<bool> {
        let Some(next) = self.packets.pop_front() else { return Ok(false) };
        *packet = next;
        self.next_packet += 1;
        Ok(true)
    }

    pub fn invalidate(&self) {}
}

#[cfg(test)]
mod annex_b_tests {
    use super::{has_random_access_nal, split_access_unit, split_annex_b};
    use crate::pic::Codec;

    #[test]
    fn splits_three_and_four_byte_prefixes_and_trims_padding() {
        let data = [0,0,0,1,0x67,1,0,0,1,0x68,2,0,0,0,1,0x65,3,0,0];
        let mut nals = Vec::new();
        split_annex_b(&data, &mut nals);
        assert_eq!(nals.iter().map(|r| data[r.clone()].to_vec()).collect::<Vec<_>>(),
            vec![vec![0x67,1], vec![0x68,2], vec![0x65,3]]);
    }

    #[test]
    fn parses_four_byte_length_prefixed_access_units() {
        let data = [0, 0, 0, 2, 0x67, 1, 0, 0, 0, 3, 0x65, 2, 3];
        let mut nals = Vec::new();
        assert!(split_access_unit(&data, &mut nals));
        assert_eq!(nals.iter().map(|r| data[r.clone()].to_vec()).collect::<Vec<_>>(), vec![vec![0x67, 1], vec![0x65, 2, 3]]);
    }

    #[test]
    fn rejects_truncated_or_zero_length_prefixed_nals() {
        let mut nals = Vec::new();
        assert!(!split_access_unit(&[0, 0, 0, 4, 0x65], &mut nals));
        assert!(nals.is_empty());
        assert!(!split_access_unit(&[0, 0, 0, 0], &mut nals));
        assert!(nals.is_empty());
    }

    #[test]
    fn identifies_h264_idr_and_hevc_irap() {
        let h264 = [0,0,1,0x65,0x88];
        let hevc = [0,0,0,1, (19u8 << 1), 1];
        let mut nals = Vec::new();
        split_annex_b(&h264, &mut nals);
        assert!(has_random_access_nal(Codec::H264, &h264, &nals));
        split_annex_b(&hevc, &mut nals);
        assert!(has_random_access_nal(Codec::H265, &hevc, &nals));
    }
}

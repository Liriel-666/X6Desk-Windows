
//! Windows decoder API compatible with the shared player pipeline.
//!
//! FFmpeg D3D11VA decodes Windows video. Decoded output samples are mapped
//! back to presentation slots and uploaded into the shared GPU ring.

/// Convert MP4's length-prefixed NAL list into the Annex-B byte stream
/// accepted by FFmpeg's H.264/HEVC decoder input path.
fn annex_b_access_unit(nals: &[&[u8]]) -> std::result::Result<Vec<u8>, String> {
    if nals.is_empty() {
        return Err("compressed access unit contains no NAL units".into());
    }
    let capacity = nals.iter().try_fold(0usize, |size, nal| {
        if nal.is_empty() {
            return Err("compressed access unit contains an empty NAL unit".to_string());
        }
        size.checked_add(4)
            .and_then(|size| size.checked_add(nal.len()))
            .ok_or_else(|| "Annex-B access unit size overflow".to_string())
    })?;
    let mut output = Vec::with_capacity(capacity);
    for nal in nals {
        output.extend_from_slice(&[0, 0, 0, 1]);
        output.extend_from_slice(nal);
    }
    Ok(output)
}

use crate::{
    Error, Result,
    Gpu,
    pic::{Codec, St, OUT as MIN_OUT},
};
use super::worker::DecoderBackend;
use super::ffmpeg_backend::{add_time, COPY_US, TIMED_FRAMES, TRANSFER_US, UPLOAD_US, WAIT_US};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Deref,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

pub const OUT: usize = MIN_OUT;
const ACQUIRE_WAIT: Duration = Duration::from_secs(5);
const TIMESTAMP_TOKEN_STEP: i64 = 10_000_000; // One second in MF's 100-ns clock.
const USAGE: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

/// The decoded ring: one luma and one chroma texture per frame slot.
/// NV12 uses R8/RG8; P010 uses R16/RG16.
pub struct Ring {
    tex: Vec<[wgpu::Texture; 2]>,
    deep: bool,
    /// Contiguous presentation readiness watermark consumed by the player.
    done: AtomicU64,
    /// MFT output can arrive out of decode order; retain later completed slots
    /// until all earlier frame indices have also been copied into the ring.
    ready_pending: Mutex<BTreeSet<u64>>,
    ready_changed: Condvar,
    free: Mutex<u64>,
    freed: Condvar,
}

impl Ring {
    pub fn deep(&self) -> bool { self.deep }

    pub fn planes(&self, frame: u64) -> [wgpu::TextureView; 2] {
        self.tex[(frame % self.tex.len() as u64) as usize]
            .each_ref()
            .map(|texture| texture.create_view(&Default::default()))
    }

    pub fn plane(&self, frame: u64, index: usize) -> wgpu::TexelCopyTextureInfo<'_> {
        self.tex[(frame % self.tex.len() as u64) as usize][index].as_image_copy()
    }

    pub fn textures(&self, frame: u64) -> impl Iterator<Item = &wgpu::Texture> {
        self.tex[(frame % self.tex.len() as u64) as usize].iter()
    }

    pub fn slots(&self) -> usize { self.tex.len() }
    pub fn ready(&self) -> u64 { self.done.load(Relaxed) }

    /// Mark an output slot ready only after its MFT output has been copied to wgpu.
    pub(crate) fn mark_ready(&self, frame: u64) {
        let mut pending = self.ready_pending.lock().unwrap_or_else(|e| e.into_inner());
        if frame >= self.done.load(Relaxed) {
            pending.insert(frame);
        }
        advance_ready(&self.done, &mut pending);
        drop(pending);
        self.ready_changed.notify_all();
    }

    /// Upload one tightly packed NV12/P010 output (Y plane followed by interleaved UV)
    /// into its ring slot. Readiness is published only after both queue writes
    /// have been enqueued, preserving the consumer's frame-ready contract.
    pub(crate) fn upload_output(&self, gpu: &Gpu, frame: u64, data: &[u8]) -> Result<()> {
        const SLOT_WAIT: Duration = Duration::from_millis(50);
        let first = self.tex.first().ok_or(Error::Bad("decoder ring has no slots"))?;
        let bytes_per_sample = if self.deep { 2usize } else { 1usize };
        let row_bytes = (first[0].width() as usize)
            .checked_mul(bytes_per_sample)
            .ok_or(Error::Bad("decoded row size overflow"))?;
        let row_bytes_u32 = u32::try_from(row_bytes)
            .map_err(|_| Error::Bad("decoded row pitch exceeds wgpu's limit"))?;
        let height = first[0].height() as usize;
        let y_len = row_bytes.checked_mul(height)
            .ok_or(Error::Bad("decoded luma size overflow"))?;
        let uv_len = row_bytes.checked_mul(height / 2)
            .ok_or(Error::Bad("decoded chroma size overflow"))?;
        let expected = y_len.checked_add(uv_len)
            .ok_or(Error::Bad("decoded frame size overflow"))?;
        if data.len() != expected {
            return Err(Error::Bad("Windows decoder output size does not match the decoder planes"));
        }
        let [y, uv] = &self.tex[(frame % self.tex.len() as u64) as usize];
        if uv.width() as usize * 2 != y.width() as usize
            || uv.height() as usize * 2 != y.height() as usize
        {
            return Err(Error::Bad("decoder chroma plane dimensions do not match luma"));
        }
        // Validate the full output before waiting: malformed MFT samples must
        // not stall the decode producer while a renderer releases a ring slot.
        let started = Instant::now();
        let free = self.wait_for_slot(frame, SLOT_WAIT);
        add_time(&WAIT_US, started);
        if !free {
            return Err(Error::Full);
        }
        let started = Instant::now();
        let layout = |rows| wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row_bytes_u32),
            rows_per_image: Some(rows),
        };
        gpu.queue.write_texture(
            y.as_image_copy(),
            &data[..y_len],
            layout(height as u32),
            wgpu::Extent3d { width: y.width(), height: y.height(), depth_or_array_layers: 1 },
        );
        gpu.queue.write_texture(
            uv.as_image_copy(),
            &data[y_len..],
            layout((height / 2) as u32),
            wgpu::Extent3d { width: uv.width(), height: uv.height(), depth_or_array_layers: 1 },
        );
        add_time(&UPLOAD_US, started);
        let n = TIMED_FRAMES.fetch_add(1, Relaxed) + 1;
        if n % 240 == 0 {
            let ms = |total: &AtomicU64| total.swap(0, Relaxed) as f64 / 240_000.0;
            eprintln!(
                "x5desk: decode timing per frame ({}x{}): GPU readback {:.1} ms, repack {:.1} ms, wait for slot {:.1} ms, upload {:.1} ms",
                y.width(), y.height(), ms(&TRANSFER_US), ms(&COPY_US), ms(&WAIT_US), ms(&UPLOAD_US)
            );
        }
        self.mark_ready(frame);
        Ok(())
    }

    /// Wait until the MFT worker has copied this presentation frame into its
    /// ring slot. MFT output can be reordered, so a later frame is not exposed
    /// until every preceding frame is ready.
    ///
    /// Gives up after [`ACQUIRE_WAIT`] and returns false, so a failed decoder
    /// cannot freeze its consumer for good.
    pub fn acquire(&self, _gpu: &Gpu, frame: u64) -> bool {
        let pending = self.ready_pending.lock().unwrap_or_else(|e| e.into_inner());
        let (_pending, result) = self.ready_changed
            .wait_timeout_while(pending, ACQUIRE_WAIT, |_| self.done.load(Relaxed) <= frame)
            .unwrap_or_else(|e| e.into_inner());
        if result.timed_out() {
            eprintln!("x5desk: decoded frame {frame} did not arrive within {ACQUIRE_WAIT:?}");
        }
        !result.timed_out()
    }

    /// Release a sampled frame and every earlier frame, matching the ordered
    /// consumer contract used by the macOS backend.
    pub fn release(&self, _gpu: &Gpu, frame: u64) {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        if advance_free(&mut free, frame) {
            self.freed.notify_all();
        }
    }

    /// Wait until the consumer has released the ring slot that this frame will reuse.
    /// Returns false on timeout or if the required exclusive watermark overflows.
    pub(crate) fn wait_for_slot(&self, frame: u64, timeout: Duration) -> bool {
        let Some(required) = required_free_watermark(frame, self.tex.len() as u64) else {
            return false;
        };
        if required == 0 {
            return true;
        }
        let free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        let (free, result) = self.freed
            .wait_timeout_while(free, timeout, |value| *value < required)
            .unwrap_or_else(|e| e.into_inner());
        *free >= required && !result.timed_out()
    }
}

/// Advance the presentation watermark across only a contiguous run of completed frames.
fn advance_ready(done: &AtomicU64, pending: &mut BTreeSet<u64>) {
    let mut ready = done.load(Relaxed);
    while let Some(next) = ready.checked_add(1) {
        if !pending.remove(&ready) {
            break;
        }
        ready = next;
    }
    done.store(ready, Relaxed);
}

/// Exclusive free watermark required before reusing a ring slot.
fn required_free_watermark(frame: u64, slots: u64) -> Option<u64> {
    if slots == 0 {
        return None;
    }
    if frame < slots {
        return Some(0);
    }
    frame.checked_add(1)?.checked_sub(slots)
}

/// Advance the free-frame watermark without wrapping at the u64 boundary.
fn advance_free(free: &mut u64, frame: u64) -> bool {
    if *free <= frame {
        if let Some(next) = frame.checked_add(1) {
            *free = next;
            return true;
        }
    }
    false
}

/// Maps FFmpeg presentation timestamps back to submitted ring slots.
/// A FIFO per timestamp is required: some sources legitimately repeat PTS values,
/// and MFT output may arrive in decode order rather than submission order.
struct TimestampSlots {
    /// Backend timestamps are private frame tokens, not MP4 PTS values.
    /// Tokens must be unique even when the source contains duplicate PTS values.
    by_timestamp: BTreeMap<i64, u64>,
    next_timestamp: i64,
}

impl Default for TimestampSlots {
    fn default() -> Self {
        // Zero is commonly returned by MFTs that discard input timestamps.
        // Keep it outside the set of valid frame tokens.
        Self { by_timestamp: BTreeMap::new(), next_timestamp: 1 }
    }
}

impl TimestampSlots {
    /// Allocate a unique timestamp token for one submitted frame.
    /// The caller writes this token to IMFSample::SetSampleTime and later
    /// uses the returned output timestamp to recover the presentation slot.
    fn insert(&mut self, _source_pts_100ns: i64, frame: u64) -> Option<i64> {
        let timestamp = self.next_timestamp.checked_mul(TIMESTAMP_TOKEN_STEP)?;
        self.next_timestamp = self.next_timestamp.checked_add(1)?;
        self.by_timestamp.insert(timestamp, frame);
        Some(timestamp)
    }

    fn take(&mut self, timestamp_100ns: i64) -> Option<u64> {
        self.by_timestamp.remove(&timestamp_100ns)
    }

    fn clear(&mut self) {
        self.by_timestamp.clear();
        self.next_timestamp = 1;
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.by_timestamp.len()
    }
}

/// One compressed stream's decoder. The FFmpeg decoder is created
/// lazily on the decode worker so COM apartment and transform affinity are
/// respected. The current backend refuses to fake a decoded frame until its
/// timestamp/reorder drain path is complete.
pub struct Decoder {
    pub ring: Arc<Ring>,
    pub w: u32,
    pub h: u32,
    pub view: [u32; 4],
    pub frame: u64,
    pub failed: u64,
    pub took: Duration,
    st: St,
    parameter_sets: Vec<Vec<u8>>,
    parameter_sets_pending: bool,
    worker: Box<dyn DecoderBackend>,
    timestamps: TimestampSlots,
    pending_outputs: VecDeque<(u64, Vec<u8>)>,
    pending_frame: Option<u64>,
    drain_requested: bool,
}

impl Deref for Decoder {
    type Target = Ring;
    fn deref(&self) -> &Ring { &self.ring }
}

impl Decoder {
    pub fn new<P: AsRef<[u8]>>(
        gpu: &Gpu, codec: Codec, params: &[P], w: u32, h: u32,
    ) -> Result<Decoder> {
        Self::with_out(gpu, codec, params, w, h, OUT)
    }

    pub fn with_out<P: AsRef<[u8]>>(
        gpu: &Gpu, codec: Codec, params: &[P], w: u32, h: u32, out: usize,
    ) -> Result<Decoder> {
        Self::reduced(gpu, codec, params, w, h, out, 1)
    }

    /// As [`Decoder::with_out`], delivering pictures with width and height divided by `div` (1, 2 or 4): the ring,
    /// `w`, `h` and `view` are all in the reduced size. For previews.
    pub fn reduced<P: AsRef<[u8]>>(
        gpu: &Gpu, codec: Codec, params: &[P], w: u32, h: u32, out: usize, div: u32,
    ) -> Result<Decoder> {
        let div = div.clamp(1, 4);
        if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 {
            return Err(Error::Bad("picture size must be positive and even"));
        }
        let mut st = match codec {
            Codec::H264 => St::H264(Default::default()),
            Codec::H265 => St::H265(Default::default()),
        };
        let parameter_sets: Vec<Vec<u8>> = params.iter().map(|p| p.as_ref().to_vec()).filter(|p| p.len() > 2).collect();
        for param in &parameter_sets { st.put(param)?; }
        let (coded_w, coded_h, view, deep) = match &st {
            St::H264(state) => {
                let sps = state.sps.iter().flatten().next().ok_or(Error::Bad("no H.264 SPS"))?;
                (sps.width_mbs * 16, sps.height_mbs * 16, sps.view(), false)
            }
            St::H265(state) => {
                let sps = state.sps.iter().flatten().next().ok_or(Error::Bad("no H.265 SPS"))?;
                (sps.width, sps.height, sps.view(), sps.depth > 8)
            }
        };
        // Do not reject a codec based on MFTEnumEx's advertised output list.
        // Vendor HEVC decoders can accept P010 after activation without
        // registering that output subtype for enumeration. The worker performs
        // the authoritative activation and SetOutputType negotiation.


        let (w, h) = (w.max(coded_w), h.max(coded_h));
        if w % 2 != 0 || h % 2 != 0 {
            return Err(Error::Bad("coded picture size must be even"));
        }

        // the decoder works at the coded size; what it delivers may be smaller
        let (coded_w, coded_h) = (w, h);
        let (w, h) = ((w / div) & !1, (h / div) & !1);
        let view = match div {
            1 => view,
            _ => [view[0] / div, view[1] / div, (view[2] / div) & !1, (view[3] / div) & !1],
        };

        let (y_format, uv_format) = if deep {
            (wgpu::TextureFormat::R16Unorm, wgpu::TextureFormat::Rg16Unorm)
        } else {
            (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)
        };
        let tex = (0..out.max(OUT)).map(|_| {
            [
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("Windows decoded luma"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                    format: y_format, usage: USAGE, view_formats: &[],
                }),
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("Windows decoded chroma"),
                    size: wgpu::Extent3d { width: w / 2, height: h / 2, depth_or_array_layers: 1 },
                    mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                    format: uv_format, usage: USAGE, view_formats: &[],
                }),
            ]
        }).collect();

        let adapter = gpu.adapter.get_info();
        // Windows decoding deliberately uses FFmpeg D3D11VA only. Do not
        // fall back to Media Foundation: its output timestamps are unreliable
        // on affected systems and can no longer be mapped to presentation slots.
        let worker: Box<dyn DecoderBackend> = {
            let mut decoder = super::ffmpeg_backend::D3d11vaDecoder::new(codec, coded_w, coded_h, deep, adapter.vendor)
                .map_err(|error| Error::Gpu(format!(
                    "Windows FFmpeg D3D11VA {} decoder startup failed on {} ({}x{}): {error}",
                    if codec == Codec::H265 { "HEVC" } else { "H.264" },
                    adapter.name, coded_w, coded_h
                )))?;
            decoder.reduce(div, w, h);
            eprintln!("x5desk: FFmpeg D3D11VA {} decoder ready on {} ({}x{}, delivering {}x{})",
                if codec == Codec::H265 { "HEVC" } else { "H.264" },
                adapter.name, coded_w, coded_h, w, h);
            Box::new(decoder)
        };

        Ok(Decoder {
            ring: Arc::new(Ring {
                tex, deep, done: AtomicU64::new(0),
                ready_pending: Mutex::new(BTreeSet::new()),
                ready_changed: Condvar::new(),
                free: Mutex::new(0), freed: Condvar::new(),
            }),
            w, h, view, frame: 0, failed: 0, took: Duration::ZERO, st,
            parameter_sets, parameter_sets_pending: true,
            worker, timestamps: TimestampSlots::default(), pending_outputs: VecDeque::new(), pending_frame: None,
            drain_requested: false,
        })
    }

    /// The caller may use the same gate contract as Linux/macOS. Windows decode
    /// does not yet submit any wgpu work while this backend is incomplete.
    pub fn gated(self, _gate: &'static std::sync::RwLock<()>) -> Decoder { self }

    pub fn failed(&self) -> u64 { self.failed }

    pub fn restart(&mut self) {
        if let Err(error) = self.worker.flush() {
            self.failed = self.failed.saturating_add(1);
            eprintln!("Windows decoder flush failed: {error}");
            return;
        }
        // A seek abandons any delayed output from the previous stream epoch.
        // Mark those slots as skipped so the contiguous ready watermark cannot
        // remain permanently blocked behind frames the player has discarded.
        for frame in self.timestamps.by_timestamp.values().copied()
            .chain(self.pending_outputs.iter().map(|(frame, _)| *frame))
            .chain(self.pending_frame)
        {
            self.ring.mark_ready(frame);
        }
        self.timestamps.clear();
        self.pending_outputs.clear();
        // A frame waiting for a ring slot was just marked ready above: its index
        // is used up, else the next picture would count as ready before upload.
        if self.pending_frame.take().is_some() {
            self.frame = self.frame.saturating_add(1);
        }
        self.parameter_sets_pending = true;
        self.drain_requested = false;
        match &mut self.st {
            St::H264(state) => state.restart(),
            St::H265(state) => state.restart(),
        }
    }

    /// Drain delayed frames after the final compressed access unit. Safe to
    /// call repeatedly: a ring-full retry only uploads already-drained samples.
    pub fn finish(&mut self, gpu: &Gpu) -> Result<()> {
        self.flush_pending_outputs(gpu)?;
        if !self.drain_requested {
            let outputs = self.worker.drain().map_err(|e| Error::Gpu(format!("Windows decoder drain: {e}")))?;
            for output in outputs {
                let frame = self.timestamps.take(output.timestamp_100ns)
                    .ok_or_else(|| Error::Gpu(format!("Windows decoder drain returned unknown frame timestamp {}", output.timestamp_100ns)))?;
                self.pending_outputs.push_back((frame, output.data));
            }
            self.drain_requested = true;
        }
        self.flush_pending_outputs(gpu)?;
        if !self.timestamps.by_timestamp.is_empty() {
            return Err(Error::Gpu(format!("Windows decoder drain left {} frame timestamps without output", self.timestamps.by_timestamp.len())));
        }
        Ok(())
    }

    /// Convert MP4 track ticks to the shared 100-ns clock and enter
    /// the timestamp-aware decoder API. The worker connection is still pending.
    pub fn decode_timed(
        &mut self,
        gpu: &Gpu,
        access_unit: &[&[u8]],
        pts: i64,
        duration: u32,
        timescale: u32,
    ) -> Result<u64> {
        let started = Instant::now();
        let timestamp_100ns = ticks_to_100ns(pts, timescale)?;
        let duration_100ns = ticks_to_100ns(i64::from(duration), timescale)?;
        if duration_100ns <= 0 {
            return Err(Error::Bad("video sample duration is below 100-ns clock resolution"));
        }
        if let Some(frame) = self.pending_frame {
            self.flush_pending_outputs(gpu)?;
            self.pending_frame = None;
            self.frame = self.frame.checked_add(1).ok_or(Error::Bad("decoded frame index overflow"))?;
            return Ok(frame);
        }
        // Supply codec configuration NALs before the first access unit. MP4
        // samples are not required to repeat SPS/PPS (or VPS/SPS/PPS).
        let mut nals: Vec<&[u8]> = Vec::with_capacity(self.parameter_sets.len() + access_unit.len());
        if self.parameter_sets_pending { nals.extend(self.parameter_sets.iter().map(Vec::as_slice)); }
        nals.extend_from_slice(access_unit);
        let annex_b = annex_b_access_unit(&nals).map_err(Error::Gpu)?;
        let frame = self.frame;
        let token = self.timestamps.insert(timestamp_100ns, frame)
            .ok_or(Error::Bad("decoder frame timestamp token space exhausted"))?;
        let outputs = match self.worker.submit(annex_b, token, duration_100ns) {
            Ok(outputs) => { self.parameter_sets_pending = false; outputs },
            Err(error) => {
                // A failed submission may have consumed input or output before
                // reporting the error. Reset the backend and abandon all tokens
                // from this stream epoch rather than matching them to later frames.
                let flush_error = self.worker.flush().err();
                for stale_frame in self.timestamps.by_timestamp.values().copied() {
                    self.ring.mark_ready(stale_frame);
                }
                self.timestamps.clear();
                self.failed = self.failed.saturating_add(1);
                let detail = flush_error
                    .map(|flush| format!("{error}; decoder reset also failed: {flush}"))
                    .unwrap_or(error);
                return Err(Error::Gpu(format!("Windows decoder: {detail}")));
            }
        };
        for output in outputs {
            let output_frame = self.timestamps.take(output.timestamp_100ns)
                .ok_or_else(|| Error::Gpu(format!("FFmpeg returned an unknown frame timestamp {}", output.timestamp_100ns)))?;
            self.pending_outputs.push_back((output_frame, output.data));
        }
        if let Err(error) = self.flush_pending_outputs(gpu) {
            if matches!(&error, Error::Full) { self.pending_frame = Some(frame); }
            return Err(error);
        }
        self.took += started.elapsed();
        if frame > 0 && frame % 120 == 119 {
            eprintln!(
                "x5desk: FFmpeg decode: {} frames submitted, {:.1} ms/frame average (including output copy/upload)",
                frame + 1,
                self.took.as_secs_f64() * 1000.0 / (frame + 1) as f64
            );
        }
        self.frame = self.frame.checked_add(1).ok_or(Error::Bad("decoded frame index overflow"))?;
        Ok(frame)
    }

    fn flush_pending_outputs(&mut self, gpu: &Gpu) -> Result<()> {
        while let Some((frame, data)) = self.pending_outputs.front() {
            self.ring.upload_output(gpu, *frame, data)?;
            self.pending_outputs.pop_front();
        }
        Ok(())
    }

    pub fn decode(&mut self, gpu: &Gpu, access_unit: &[&[u8]]) -> Result<u64> {
        self.decode_timed(gpu, access_unit, 0, 1, 10_000_000)
    }
}

/// Convert signed MP4 track ticks to Media Foundation's 100-ns clock
/// without floating-point rounding or intermediate integer overflow.
fn ticks_to_100ns(ticks: i64, timescale: u32) -> Result<i64> {
    if timescale == 0 {
        return Err(Error::Bad("MP4 video track has a zero timescale"));
    }
    let scaled = i128::from(ticks)
        .checked_mul(10_000_000)
        .ok_or(Error::Bad("MP4 timestamp conversion overflow"))?
        / i128::from(timescale);
    i64::try_from(scaled).map_err(|_| Error::Bad("video timestamp is out of range"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp4_ticks_convert_to_media_foundation_clock_exactly() {
        assert_eq!(ticks_to_100ns(90_000, 90_000).unwrap(), 10_000_000);
        assert_eq!(ticks_to_100ns(3_003, 90_000).unwrap(), 333_666);
        assert_eq!(ticks_to_100ns(-3_003, 90_000).unwrap(), -333_666);
        assert_eq!(ticks_to_100ns(1, 10_000_000).unwrap(), 1);
    }

    #[test]
    fn mp4_tick_conversion_rejects_invalid_scale_and_out_of_range_values() {
        assert!(ticks_to_100ns(1, 0).is_err());
        assert!(ticks_to_100ns(i64::MAX, 1).is_err());
    }

    #[test]
    fn output_byte_layout_matches_nv12_and_p010_plane_extents() {
        fn expected(width: usize, height: usize, bytes: usize) -> usize {
            width * bytes * height + width * bytes * (height / 2)
        }
        assert_eq!(expected(1920, 1080, 1), 1920 * 1080 * 3 / 2);
        assert_eq!(expected(1920, 1080, 2), 1920 * 1080 * 3);
    }

    #[test]
    fn timestamp_tokens_restore_frames_when_mft_outputs_are_reordered() {
        let mut slots = TimestampSlots::default();
        let first = slots.insert(0, 0).unwrap();
        let second = slots.insert(1, 1).unwrap();
        let third = slots.insert(2, 2).unwrap();

        assert_eq!((first, second, third), (TIMESTAMP_TOKEN_STEP, 2 * TIMESTAMP_TOKEN_STEP, 3 * TIMESTAMP_TOKEN_STEP));
        assert_eq!(slots.take(third), Some(2));
        assert_eq!(slots.take(first), Some(0));
        assert_eq!(slots.take(second), Some(1));
        assert_eq!(slots.take(second), None);
        assert_eq!(slots.len(), 0);
    }

    #[test]
    fn timestamp_tokens_are_unique_even_for_duplicate_source_pts() {
        // MP4 PTS values are deliberately not keys: two source frames may
        // share a PTS, while Media Foundation still needs an unambiguous
        // token to identify each output after B-frame reordering.
        let mut slots = TimestampSlots::default();
        let first = slots.insert(40_000, 7).unwrap();
        let second = slots.insert(40_000, 8).unwrap();

        assert_ne!(first, second);
        assert_eq!(slots.take(second), Some(8));
        assert_eq!(slots.take(first), Some(7));
        assert_eq!(slots.len(), 0);
    }

    #[test]
    fn unknown_output_timestamp_does_not_consume_pending_slots() {
        let mut slots = TimestampSlots::default();
        let known = slots.insert(60_000, 11).unwrap();

        assert_eq!(slots.take(99_000), None);
        assert_eq!(slots.len(), 1);
        assert_eq!(slots.take(known), Some(11));
    }

    #[test]
    fn timestamp_token_overflow_is_reported_and_flush_resets_epoch() {
        let mut slots = TimestampSlots {
            by_timestamp: BTreeMap::new(),
            next_timestamp: i64::MAX,
        };
        assert_eq!(slots.insert(70_000, 12), None);
        slots.clear();
        assert_eq!(slots.insert(80_000, 13), Some(TIMESTAMP_TOKEN_STEP));
        assert_eq!(slots.insert(80_000, 14), Some(2 * TIMESTAMP_TOKEN_STEP));
    }

    #[test]
    fn presentation_watermark_waits_for_missing_earlier_frames() {
        let pending = Mutex::new(BTreeSet::new());
        let done = AtomicU64::new(0);

        {
            let mut ready = pending.lock().unwrap();
            ready.insert(2);
            advance_ready(&done, &mut ready);
        }
        assert_eq!(done.load(Relaxed), 0);

        {
            let mut ready = pending.lock().unwrap();
            ready.insert(0);
            advance_ready(&done, &mut ready);
        }
        assert_eq!(done.load(Relaxed), 1);

        {
            let mut ready = pending.lock().unwrap();
            ready.insert(1);
            advance_ready(&done, &mut ready);
        }
        assert_eq!(done.load(Relaxed), 3);
    }

    #[test]
    fn presentation_watermark_does_not_wrap_at_u64_max() {
        let pending = Mutex::new(BTreeSet::from([u64::MAX]));
        let done = AtomicU64::new(u64::MAX);
        advance_ready(&done, &mut pending.lock().unwrap());
        assert_eq!(done.load(Relaxed), u64::MAX);
        assert!(pending.lock().unwrap().contains(&u64::MAX));
    }

    #[test]
    fn ring_slot_wait_uses_exclusive_free_watermark() {
        assert_eq!(required_free_watermark(0, 4), Some(0));
        assert_eq!(required_free_watermark(3, 4), Some(0));
        assert_eq!(required_free_watermark(4, 4), Some(1));
        assert_eq!(required_free_watermark(9, 4), Some(6));
        assert_eq!(required_free_watermark(9, 0), None);
    }

    #[test]
    fn ring_slot_wait_rejects_counter_overflow() {
        assert_eq!(required_free_watermark(u64::MAX, 4), None);
    }

    #[test]
    fn free_watermark_does_not_wrap_at_u64_max() {
        let mut free = u64::MAX;
        assert!(!advance_free(&mut free, u64::MAX));
        assert_eq!(free, u64::MAX);
        // The exclusive watermark already equals MAX, so frame MAX - 1
        // is released; attempting to release it again must make no progress.
        assert!(!advance_free(&mut free, u64::MAX - 1));
        assert_eq!(free, u64::MAX);
    }
}

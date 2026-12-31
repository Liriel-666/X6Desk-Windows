//! FFmpeg-backed Windows codec implementations.
//!
//! Encoding uses AMD AMF, Intel Quick Sync (QSV), or the Windows Media Foundation
//! software MFT. Frames are already read back as tightly packed NV12/P010 by
//! the shared export pipeline; FFmpeg returns ordinary H.264/HEVC access units.
use super::scale::{shrink, Scaler};
use super::worker::{DecodedFrame, DecoderBackend, EncodedPacket, EncoderBackend};
use crate::{pic::Codec, stream::{Cfg, Rate}};
use ffmpeg;
use std::{
    sync::{atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}, Mutex, OnceLock},
    time::Instant,
};

const FFMPEG_EAGAIN_ERRNO: i32 = 11;

/// Where the decode time goes, in microseconds summed over all decoders (for the log).
pub(super) static TRANSFER_US: AtomicU64 = AtomicU64::new(0);
pub(super) static COPY_US: AtomicU64 = AtomicU64::new(0);
pub(super) static WAIT_US: AtomicU64 = AtomicU64::new(0);
pub(super) static UPLOAD_US: AtomicU64 = AtomicU64::new(0);
pub(super) static TIMED_FRAMES: AtomicU64 = AtomicU64::new(0);

pub(super) fn add_time(total: &AtomicU64, since: Instant) {
    total.fetch_add(since.elapsed().as_micros() as u64, Relaxed);
}

static FFMPEG_INIT: OnceLock<std::result::Result<(), String>> = OnceLock::new();

/// Select only the D3D11 hardware pixel format. Returning AV_PIX_FMT_NONE
/// makes decoder startup fail rather than silently switching to software.
unsafe extern "C" fn select_d3d11_format(
    _context: *mut ffmpeg::ffi::AVCodecContext,
    formats: *const ffmpeg::ffi::AVPixelFormat,
) -> ffmpeg::ffi::AVPixelFormat {
    unsafe {
        if formats.is_null() {
            return ffmpeg::format::Pixel::None.into();
        }
        let wanted: ffmpeg::ffi::AVPixelFormat = ffmpeg::format::Pixel::D3D11.into();
        let none: ffmpeg::ffi::AVPixelFormat = ffmpeg::format::Pixel::None.into();
        let mut current = formats;
        loop {
            let format = *current;
            if format == none {
                return none;
            }
            if format == wanted {
                return format;
            }
            current = current.add(1);
        }
    }
}


fn initialize() -> std::result::Result<(), String> {
    FFMPEG_INIT
        .get_or_init(|| ffmpeg::init().map_err(|error| format!("FFmpeg initialization failed: {error}")))
        .clone()
}


/// D3D11VA decoder using FFmpeg's hardware-device context. Frames are
/// transferred from D3D11 surfaces to NV12/P010 system memory for the
/// existing wgpu upload ring. The backend rejects software-decoder output.
pub(crate) struct D3d11vaDecoder {
    /// Taken only when dropped, to go back into [`IDLE`].
    decoder: Mutex<Option<ffmpeg::decoder::Video>>,
    key: DecoderKey,
    deep: bool,
    /// Size of the upload ring's textures: the coded picture size divided by `div`.
    width: u32,
    height: u32,
    /// Preview reduction: 1 (full), 2 or 4.
    div: u32,
    /// Shrinks on the GPU when `div` is above 1; made at the first frame.
    scaler: Mutex<Option<Scaler>>,
}

/// Set once the GPU's scaler fails: from then on reduced pictures are shrunk on the CPU.
static GPU_SCALE_FAILED: AtomicBool = AtomicBool::new(false);

/// `X6DESK_SCALER=cpu` shrinks on the CPU, for a driver whose GPU scaler gives wrong pictures.
fn scale_on_cpu() -> bool {
    static CPU: OnceLock<bool> = OnceLock::new();
    *CPU.get_or_init(|| std::env::var_os("X6DESK_SCALER").is_some_and(|v| v == "cpu"))
}

/// What an open decoder can be reused for: codec, coded size, bit depth, GPU vendor.
type DecoderKey = (bool, u32, u32, bool, u32);

/// Open decoders nobody uses. Opening one creates a D3D11 device and its
/// surfaces, far too slow to repeat for every timeline thumbnail.
static IDLE: Mutex<Vec<(DecoderKey, ffmpeg::decoder::Video, Option<Scaler>)>> = Mutex::new(Vec::new());
const IDLE_MAX: usize = 4;

impl Drop for D3d11vaDecoder {
    fn drop(&mut self) {
        let Some(mut decoder) = self.decoder.get_mut().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        // Forget the old stream, also the end-of-stream state after a drain.
        decoder.flush();
        let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
        if idle.len() >= IDLE_MAX {
            idle.remove(0);
        }
        let scaler = self.scaler.get_mut().unwrap_or_else(|e| e.into_inner()).take();
        idle.push((self.key, decoder, scaler));
    }
}

impl D3d11vaDecoder {
    pub(crate) fn new(codec: Codec, width: u32, height: u32, deep: bool, vendor: u32) -> Result<Self, String> {
        initialize()?;
        let key = (codec == Codec::H265, width, height, deep, vendor);
        let reused = {
            let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
            idle.iter().position(|(k, ..)| *k == key).map(|i| idle.remove(i))
        };
        if let Some((_, decoder, scaler)) = reused {
            return Ok(Self { decoder: Mutex::new(Some(decoder)), key, deep, width, height, div: 1, scaler: Mutex::new(scaler) });
        }
        let codec_name = match codec { Codec::H264 => "h264", Codec::H265 => "hevc" };
        let codec_impl = ffmpeg::decoder::find_by_name(codec_name)
            .ok_or_else(|| format!("FFmpeg {codec_name} decoder is unavailable"))?;
        // Configure the unopened AVCodecContext first. Decoder::video()
        // opens immediately, which would be too late to attach hw_device_ctx
        // and the D3D11 pixel-format selector.
        let mut decoder = ffmpeg::codec::context::Context::new_with_codec(codec_impl).decoder();

        // Let FFmpeg create the D3D11VA device on the GPU the app renders with
        // (matched by vendor), else on the default adapter.
        unsafe {
            let mut device: *mut ffmpeg::ffi::AVBufferRef = std::ptr::null_mut();
            let device_type = ffmpeg::ffi::av_hwdevice_find_type_by_name(
                b"d3d11va\0".as_ptr().cast(),
            );
            let mut options = ffmpeg::Dictionary::new();
            options.set("vendor_id", &format!("0x{vendor:04x}"));
            let mut result = ffmpeg::ffi::av_hwdevice_ctx_create(
                &mut device,
                device_type,
                std::ptr::null(),
                *options.as_mut_ptr(),
                0,
            );
            if result < 0 || device.is_null() {
                result = ffmpeg::ffi::av_hwdevice_ctx_create(
                    &mut device,
                    device_type,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    0,
                );
            }
            if result < 0 || device.is_null() {
                return Err(format!("creating FFmpeg D3D11VA device failed ({result})"));
            }
            (*decoder.as_mut_ptr()).hw_device_ctx = device;
            (*decoder.as_mut_ptr()).get_format = Some(select_d3d11_format);
        }
        decoder.set_threading(ffmpeg::codec::threading::Config {
            kind: ffmpeg::codec::threading::Type::Frame,
            count: 1,
            ..Default::default()
        });
        // Packet and decoded-frame timestamps use the application's 100-ns clock.
        unsafe {
            (*decoder.as_mut_ptr()).pkt_timebase = ffmpeg::ffi::AVRational {
                num: 1,
                den: 10_000_000,
            };
        }
        let opened = decoder.open_as(codec_impl)
            .map_err(|error| format!("opening FFmpeg D3D11VA {codec_name} decoder failed: {error}"))?;
        let decoder = opened.video()
            .map_err(|error| format!("opening FFmpeg D3D11VA video decoder failed: {error}"))?;
        Ok(Self { decoder: Mutex::new(Some(decoder)), key, deep, width, height, div: 1, scaler: Mutex::new(None) })
    }

    /// Delivers pictures divided by `div`, into a ring of `width`×`height`.
    pub(crate) fn reduce(&mut self, div: u32, width: u32, height: u32) {
        (self.div, self.width, self.height) = (div, width, height);
    }

    fn collect_frames(
        decoder: &mut ffmpeg::decoder::Video,
        deep: bool,
        coded_width: usize,
        coded_height: usize,
        div: u32,
        scaler: &mut Option<Scaler>,
    ) -> Result<Vec<DecodedFrame>, String> {
        let mut result = Vec::new();
        loop {
            let mut hardware = ffmpeg::frame::Video::empty();
            match decoder.receive_frame(&mut hardware) {
                Ok(()) => {}
                Err(ffmpeg::Error::Other { errno }) if errno == FFMPEG_EAGAIN_ERRNO => break,
                Err(ffmpeg::Error::Eof) => break,
                Err(error) => return Err(format!("FFmpeg D3D11VA receive frame failed: {error}")),
            }
            if hardware.format() != ffmpeg::format::Pixel::D3D11 {
                return Err(format!("FFmpeg decoder did not return D3D11 hardware frames (format {:?})", hardware.format()));
            }
            // the picture without the surface's padding
            let (full_width, full_height) = (hardware.width() as usize, hardware.height() as usize);
            let started = Instant::now();
            if div > 1 && !GPU_SCALE_FAILED.load(Relaxed) && !scale_on_cpu() {
                let bytes = if deep { 2 } else { 1 };
                let full_row = coded_width.checked_mul(bytes).ok_or("D3D11VA row size overflow")?;
                let y_len = full_row.checked_mul(coded_height).ok_or("D3D11VA luma size overflow")?;
                let mut data = vec![0u8; y_len + y_len / 2];
                let first = scaler.is_none();
                let attempt =
                    unsafe { Scaler::read(scaler, hardware.as_ptr(), div, deep, &mut data, full_row, coded_height) };
                match attempt {
                    Ok(()) => {
                        if first {
                            eprintln!("x5desk: preview pictures are shrunk by {div} on the GPU");
                        }
                        add_time(&TRANSFER_US, started);
                        let timestamp_100ns = hardware.timestamp().or_else(|| hardware.pts())
                            .ok_or_else(|| "FFmpeg D3D11VA output frame has no presentation timestamp".to_string())?;
                        result.push(DecodedFrame { timestamp_100ns, data });
                        continue;
                    }
                    Err(error) => {
                        *scaler = None;
                        if !GPU_SCALE_FAILED.swap(true, Relaxed) {
                            eprintln!("x5desk: GPU preview scaling unavailable, shrinking on the CPU instead: {error}");
                        }
                    }
                }
            }
            let on_cpu = div > 1;
            let mut software = ffmpeg::frame::Video::empty();
            let transfer = unsafe {
                ffmpeg::ffi::av_hwframe_transfer_data(
                    software.as_mut_ptr(),
                    hardware.as_ptr(),
                    0,
                )
            };
            if transfer < 0 {
                return Err(format!("transferring D3D11VA frame to system memory failed ({transfer})"));
            }
            add_time(&TRANSFER_US, started);
            let started = Instant::now();
            // av_hwframe_transfer_data copies pixel planes, but does not
            // guarantee that AVFrame timing metadata is copied. Preserve PTS,
            // packet DTS and other properties explicitly before reading the
            // timestamp used to correlate this output with its input packet.
            let props = unsafe {
                ffmpeg::ffi::av_frame_copy_props(software.as_mut_ptr(), hardware.as_ptr())
            };
            if props < 0 {
                return Err(format!("copying D3D11VA frame timestamp metadata failed ({props})"));
            }
            let expected_format = if deep { ffmpeg::format::Pixel::P010LE } else { ffmpeg::format::Pixel::NV12 };
            if software.format() != expected_format {
                return Err(format!("D3D11VA transfer returned {:?}, expected {:?}", software.format(), expected_format));
            }
            // FFmpeg reports the cropped picture (e.g. 1920x1080), while the ring
            // holds the coded size (1920x1088). Pad the difference.
            let step = div as usize;
            let width = if div > 1 { (full_width / step) & !1 } else { software.width() as usize };
            let height = if div > 1 { (full_height / step) & !1 } else { software.height() as usize };
            let width = width.min(coded_width);
            let height = height.min(coded_height);
            let bytes_per_sample = if deep { 2 } else { 1 };
            let row = width.checked_mul(bytes_per_sample).ok_or("D3D11VA row size overflow")?;
            let full_row = coded_width.checked_mul(bytes_per_sample).ok_or("D3D11VA row size overflow")?;
            let y_len = full_row.checked_mul(coded_height).ok_or("D3D11VA luma size overflow")?;
            let mut data = vec![0u8; y_len + y_len / 2];
            for (plane, rows, offset) in [(0usize, height, 0), (1usize, height / 2, y_len)] {
                let stride = software.stride(plane);
                if on_cpu {
                    let comps = plane + 1;
                    let target = data.get_mut(offset..).ok_or("D3D11VA plane offset is out of range")?;
                    shrink(target, full_row, software.data(plane), stride, width / comps, rows, step, comps, deep)?;
                    continue;
                }
                if stride < row {
                    return Err(format!("D3D11VA plane {plane} stride {stride} is smaller than {row}"));
                }
                let source = software.data(plane);
                for y in 0..rows {
                    let start = y * stride;
                    let target = offset + y * full_row;
                    data[target..target + row].copy_from_slice(source.get(start..start + row)
                        .ok_or_else(|| format!("D3D11VA plane {plane} data is truncated"))?);
                }
            }
            let timestamp_100ns = software.timestamp()
                .or_else(|| software.pts())
                .ok_or_else(|| "FFmpeg D3D11VA output frame has no presentation timestamp".to_string())?;
            add_time(&COPY_US, started);
            result.push(DecodedFrame {
                timestamp_100ns,
                data,
            });
        }
        Ok(result)
    }
}

impl D3d11vaDecoder {
    fn collect(&self, decoder: &mut ffmpeg::decoder::Video) -> Result<Vec<DecodedFrame>, String> {
        let mut scaler = self.scaler.lock().unwrap_or_else(|e| e.into_inner());
        Self::collect_frames(decoder, self.deep, self.width as usize, self.height as usize, self.div, &mut scaler)
    }
}

impl DecoderBackend for D3d11vaDecoder {
    fn flush(&self) -> Result<(), String> {
        if let Some(decoder) = self.decoder.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            decoder.flush();
        }
        Ok(())
    }

    fn drain(&self) -> Result<Vec<DecodedFrame>, String> {
        let mut guard = self.decoder.lock().unwrap_or_else(|e| e.into_inner());
        let decoder = guard.as_mut().ok_or("decoder is closed")?;
        decoder.send_eof().map_err(|error| format!("sending D3D11VA decoder EOF failed: {error}"))?;
        self.collect(decoder)
    }

    fn submit(&self, data: Vec<u8>, timestamp: i64, duration: i64) -> Result<Vec<DecodedFrame>, String> {
        let mut packet = ffmpeg::Packet::copy(&data);
        packet.set_pts(Some(timestamp));
        packet.set_dts(Some(timestamp));
        packet.set_duration(duration);
        let mut guard = self.decoder.lock().unwrap_or_else(|e| e.into_inner());
        let decoder = guard.as_mut().ok_or("decoder is closed")?;
        match decoder.send_packet(&packet) {
            Ok(()) => {}
            Err(ffmpeg::Error::Other { errno }) if errno == FFMPEG_EAGAIN_ERRNO => {
                let mut frames = self.collect(decoder)?;
                decoder.send_packet(&packet)
                    .map_err(|error| format!("submitting access unit to D3D11VA failed after drain: {error}"))?;
                frames.extend(self.collect(decoder)?);
                return Ok(frames);
            }
            Err(error) => return Err(format!("submitting access unit to D3D11VA failed: {error}")),
        }
        self.collect(decoder)
    }
}

/// The hardware encoder family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Vendor {
    Amf,
    Qsv,
    MediaFoundation,
}

impl Vendor {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Vendor::Amf => "AMD AMF",
            Vendor::Qsv => "Intel Quick Sync",
            Vendor::MediaFoundation => "Windows Media Foundation CPU",
        }
    }
}

/// A hardware encoder selected explicitly by FFmpeg's codec name.
/// No software encoder is substituted here: startup fails if the encoder
/// is absent or rejects the requested pixel format/profile.
pub(crate) struct HwEncoder {
    encoder: Mutex<ffmpeg::encoder::video::Encoder>,
    width: u32,
    height: u32,
    deep: bool,
}

impl HwEncoder {
    pub(crate) fn new(cfg: &Cfg, vendor: Vendor) -> std::result::Result<Self, String> {
        initialize()?;
        let Cfg { codec, w: width, h: height, deep, fps: frame_rate, gop, .. } = *cfg;
        let name = match (codec, deep, vendor) {
            (Codec::H264, false, Vendor::Amf) => "h264_amf",
            (Codec::H264, false, Vendor::Qsv) => "h264_qsv",
            (Codec::H265, _, Vendor::Amf) => "hevc_amf",
            (Codec::H265, _, Vendor::Qsv) => "hevc_qsv",
            (Codec::H264, true, _) => return Err("H.264 10-bit encoding is not supported".into()),
            (Codec::H264, false, Vendor::MediaFoundation) => "h264_mf",
            (Codec::H265, false, Vendor::MediaFoundation) => "hevc_mf",
            (Codec::H265, true, Vendor::MediaFoundation) => {
                return Err("the Windows CPU HEVC encoder supports 8-bit Main profile only; disable 10-bit output or choose a hardware encoder".into());
            },
        };
        let codec_impl = ffmpeg::encoder::find_by_name(name)
            .ok_or_else(|| format!("FFmpeg encoder {name} is not present in this FFmpeg build"))?;
        let mut video = ffmpeg::codec::context::Context::new_with_codec(codec_impl)
            .encoder()
            .video()
            .map_err(|error| format!("could not create {name} context: {error}"))?;
        video.set_width(width);
        video.set_height(height);
        video.set_format(if deep { ffmpeg::format::Pixel::P010LE } else { ffmpeg::format::Pixel::NV12 });
        // Rate control as requested: constant QP must not be turned into a bitrate.
        let mut options = ffmpeg::Dictionary::new();
        // AMF takes the mode as an option; QSV derives it from the fields set
        // (QSCALE flag: constant QP; peak equal to average: CBR, above it: VBR).
        match cfg.rate {
            Rate::Qp(qp) => {
                let qp = qp.min(51);
                match vendor {
                    Vendor::Amf => {
                        options.set("rc", "cqp");
                        options.set("qp_i", &qp.to_string());
                        options.set("qp_p", &qp.to_string());
                    }
                    Vendor::Qsv => unsafe {
                        let context = video.as_mut_ptr();
                        (*context).flags |= ffmpeg::ffi::AV_CODEC_FLAG_QSCALE as i32;
                        // 0 would mean "not set" to QSV, so the lowest QP is 1.
                        (*context).global_quality = i32::from(qp.max(1)) * ffmpeg::ffi::FF_QP2LAMBDA as i32;
                    },
                    Vendor::MediaFoundation => {
                        // MF exposes a 0..100 quality mode rather than a fixed QP.
                        options.set("rate_control", "quality");
                        let quality = (51u32.saturating_sub(u32::from(qp.min(51)))) * 100 / 51;
                        options.set("quality", &quality.to_string());
                    },
                }
            }
            Rate::Cbr(rate) => {
                match vendor {
                    Vendor::Amf => options.set("rc", "cbr"),
                    Vendor::MediaFoundation => options.set("rate_control", "cbr"),
                    Vendor::Qsv => {}
                }
                video.set_bit_rate(rate as usize);
                video.set_max_bit_rate(rate as usize);
            }
            Rate::Vbr(average, peak) => {
                match vendor {
                    Vendor::Amf => options.set("rc", "vbr_peak"),
                    Vendor::MediaFoundation => options.set("rate_control", "pc_vbr"),
                    Vendor::Qsv => {}
                }
                video.set_bit_rate(average as usize);
                video.set_max_bit_rate(peak.max(average) as usize);
            }
        }
        if vendor == Vendor::Qsv {
            // Requested key frames must be IDR; keep few pictures in flight.
            options.set("forced_idr", "1");
            options.set("async_depth", "1");
        } else if vendor == Vendor::MediaFoundation {
            // Do not request D3D11 hardware MFTs: this is the CPU-only setting.
            options.set("hw_encoding", "0");
        }
        // Colour description for the stream's VUI; without it players guess,
        // and full-range pictures show with crushed shadows and highlights.
        unsafe {
            use ffmpeg::ffi::*;
            let context = video.as_mut_ptr();
            // The Windows HEVC MFT is more reliable when its 8-bit profile is
            // explicit instead of leaving AVCodecContext.profile unspecified.
            if vendor == Vendor::MediaFoundation && codec == Codec::H265 {
                (*context).profile = ffmpeg::ffi::FF_PROFILE_HEVC_MAIN;
            }
            if let Rate::Cbr(rate) | Rate::Vbr(rate, _) = cfg.rate {
                let bits = rate.saturating_mul(u64::from(cfg.vbv)) / 1000;
                (*context).rc_buffer_size = i32::try_from(bits).unwrap_or(i32::MAX);
            }
            (*context).color_range = if cfg.full {
                AVColorRange::JPEG
            } else {
                AVColorRange::MPEG
            };
            (*context).color_primaries = AVColorPrimaries::BT709;
            (*context).color_trc = AVColorTransferCharacteristic::BT709;
            (*context).colorspace = AVColorSpace::BT709;
            (*context).chroma_sample_location = match cfg.chroma {
                1 => AVChromaLocation::CENTER,
                2 => AVChromaLocation::TOPLEFT,
                _ => AVChromaLocation::LEFT,
            };
        }
        video.set_gop(gop);
        video.set_max_b_frames(0);
        video.set_time_base((1, 10_000_000));
        video.set_frame_rate(Some((frame_rate[0] as i32, frame_rate[1] as i32)));
        let encoder = video.open_as_with(codec_impl, options)
            .map_err(|error| format!("opening {name} encoder failed: {error}"))?;
        Ok(Self { encoder: Mutex::new(encoder), width, height, deep })
    }

    fn make_frame(&self, bytes: &[u8], timestamp: i64) -> std::result::Result<ffmpeg::frame::Video, String> {
        let bytes_per_sample = if self.deep { 2usize } else { 1usize };
        let row = (self.width as usize).checked_mul(bytes_per_sample)
            .ok_or_else(|| "encoder input row size overflow".to_string())?;
        let y_len = row.checked_mul(self.height as usize)
            .ok_or_else(|| "encoder luma size overflow".to_string())?;
        let expected = y_len.checked_add(y_len / 2)
            .ok_or_else(|| "encoder frame size overflow".to_string())?;
        if bytes.len() != expected {
            return Err(format!("encoder input frame has {} bytes; expected {expected}", bytes.len()));
        }
        let format = if self.deep { ffmpeg::format::Pixel::P010LE } else { ffmpeg::format::Pixel::NV12 };
        let mut frame = ffmpeg::frame::Video::new(format, self.width, self.height);
        frame.set_pts(Some(timestamp));
        for (plane, rows, source) in [
            (0usize, self.height as usize, &bytes[..y_len]),
            (1usize, self.height as usize / 2, &bytes[y_len..]),
        ] {
            let stride = frame.stride(plane);
            if stride < row {
                return Err(format!("FFmpeg encoder plane {plane} stride {stride} is smaller than row size {row}"));
            }
            let target = frame.data_mut(plane);
            for y in 0..rows {
                let src_start = y * row;
                let dst_start = y * stride;
                target.get_mut(dst_start..dst_start + row)
                    .ok_or_else(|| format!("FFmpeg encoder plane {plane} buffer is too small"))?
                    .copy_from_slice(&source[src_start..src_start + row]);
            }
        }
        Ok(frame)
    }

    fn collect_packets(
        encoder: &mut ffmpeg::encoder::video::Encoder,
        fallback_timestamp: i64,
    ) -> std::result::Result<Vec<EncodedPacket>, String> {
        let mut packets = Vec::new();
        loop {
            let mut packet = ffmpeg::Packet::empty();
            match encoder.receive_packet(&mut packet) {
                Ok(()) => {
                    let data = packet.data().unwrap_or_default();
                    if !data.is_empty() {
                        let timestamp_100ns = packet.pts().unwrap_or(fallback_timestamp);
                        packets.push(EncodedPacket { timestamp_100ns, data: data.to_vec() });
                    }
                }
                Err(ffmpeg::Error::Other { errno }) if errno == FFMPEG_EAGAIN_ERRNO => break,
                Err(ffmpeg::Error::Eof) => break,
                Err(error) => return Err(format!("reading FFmpeg encoder output packet failed: {error}")),
            }
        }
        Ok(packets)
    }
}

impl EncoderBackend for HwEncoder {
    fn submit(
        &self,
        bytes: Vec<u8>,
        timestamp: i64,
        _duration: i64,
        force_keyframe: bool,
    ) -> std::result::Result<Vec<EncodedPacket>, String> {
        let mut frame = self.make_frame(&bytes, timestamp)?;
        if force_keyframe {
            frame.set_kind(ffmpeg::picture::Type::I);
        }
        let mut encoder = self.encoder.lock().unwrap_or_else(|e| e.into_inner());
        let mut packets = Vec::new();
        match encoder.send_frame(&frame) {
            Ok(()) => {}
            Err(ffmpeg::Error::Other { errno }) if errno == FFMPEG_EAGAIN_ERRNO => {
                packets.extend(Self::collect_packets(&mut encoder, timestamp)?);
                encoder.send_frame(&frame)
                    .map_err(|error| format!("submitting frame to FFmpeg encoder failed after draining: {error}"))?;
            }
            Err(error) => return Err(format!("submitting frame to FFmpeg encoder failed: {error}")),
        }
        packets.extend(Self::collect_packets(&mut encoder, timestamp)?);
        Ok(packets)
    }

    fn drain(&self) -> std::result::Result<Vec<EncodedPacket>, String> {
        let mut encoder = self.encoder.lock().unwrap_or_else(|e| e.into_inner());
        match encoder.send_eof() {
            Ok(()) | Err(ffmpeg::Error::Eof) => {}
            Err(ffmpeg::Error::Other { errno }) if errno == FFMPEG_EAGAIN_ERRNO => {
                let mut packets = Self::collect_packets(&mut encoder, 0)?;
                encoder.send_eof()
                    .map_err(|error| format!("starting FFmpeg encoder drain failed: {error}"))?;
                packets.extend(Self::collect_packets(&mut encoder, 0)?);
                return Ok(packets);
            }
            Err(error) => return Err(format!("starting FFmpeg encoder drain failed: {error}")),
        }
        Self::collect_packets(&mut encoder, 0)
    }
}

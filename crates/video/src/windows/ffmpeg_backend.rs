//! FFmpeg-backed Windows codec implementations.
//!
//! The first hardware path is AMD AMF encoding. Frames are already read back
//! as tightly packed NV12/P010 by the shared export pipeline; FFmpeg owns the
//! AMF codec context and returns ordinary H.264/HEVC access units.
use super::worker::{EncodedPacket, EncoderBackend};
use crate::pic::Codec;
use ffmpeg_the_third as ffmpeg;
use std::sync::{Mutex, OnceLock};

static FFMPEG_INIT: OnceLock<std::result::Result<(), String>> = OnceLock::new();

fn initialize() -> std::result::Result<(), String> {
    FFMPEG_INIT
        .get_or_init(|| ffmpeg::init().map_err(|error| format!("FFmpeg initialization failed: {error}")))
        .clone()
}

/// An AMD AMF hardware encoder selected explicitly by FFmpeg's codec name.
/// No software encoder is substituted here: startup fails if the AMF encoder
/// is absent or rejects the requested pixel format/profile.
pub(crate) struct AmfEncoder {
    encoder: Mutex<ffmpeg::encoder::video::Encoder>,
    width: u32,
    height: u32,
    deep: bool,
}

impl AmfEncoder {
    pub(crate) fn new(
        codec: Codec,
        width: u32,
        height: u32,
        deep: bool,
        frame_rate: [u32; 2],
        bitrate: u32,
        gop: u32,
    ) -> std::result::Result<Self, String> {
        initialize()?;
        let name = match (codec, deep) {
            (Codec::H264, false) => "h264_amf",
            (Codec::H265, false) | (Codec::H265, true) => "hevc_amf",
            (Codec::H264, true) => return Err("AMF H.264 10-bit encoding is not supported".into()),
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
        video.set_bit_rate(bitrate as usize);
        video.set_gop(gop);
        video.set_max_b_frames(0);
        video.set_time_base((1, 10_000_000));
        video.set_frame_rate(Some((frame_rate[0] as i32, frame_rate[1] as i32)));
        let encoder = video.open_as(codec_impl)
            .map_err(|error| format!("opening AMD {name} encoder failed: {error}"))?;
        Ok(Self { encoder: Mutex::new(encoder), width, height, deep })
    }

    fn make_frame(&self, bytes: &[u8], timestamp: i64) -> std::result::Result<ffmpeg::frame::Video, String> {
        let bytes_per_sample = if self.deep { 2usize } else { 1usize };
        let row = (self.width as usize).checked_mul(bytes_per_sample)
            .ok_or_else(|| "AMF input row size overflow".to_string())?;
        let y_len = row.checked_mul(self.height as usize)
            .ok_or_else(|| "AMF luma size overflow".to_string())?;
        let expected = y_len.checked_add(y_len / 2)
            .ok_or_else(|| "AMF frame size overflow".to_string())?;
        if bytes.len() != expected {
            return Err(format!("AMF input frame has {} bytes; expected {expected}", bytes.len()));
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
                return Err(format!("FFmpeg AMF plane {plane} stride {stride} is smaller than row size {row}"));
            }
            let target = frame.data_mut(plane);
            for y in 0..rows {
                let src_start = y * row;
                let dst_start = y * stride;
                target.get_mut(dst_start..dst_start + row)
                    .ok_or_else(|| format!("FFmpeg AMF plane {plane} buffer is too small"))?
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
                Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => break,
                Err(ffmpeg::Error::Eof) => break,
                Err(error) => return Err(format!("reading AMD AMF output packet failed: {error}")),
            }
        }
        Ok(packets)
    }
}

impl EncoderBackend for AmfEncoder {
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
            Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                packets.extend(Self::collect_packets(&mut encoder, timestamp)?);
                encoder.send_frame(&frame)
                    .map_err(|error| format!("submitting frame to AMD AMF failed after draining: {error}"))?;
            }
            Err(error) => return Err(format!("submitting frame to AMD AMF failed: {error}")),
        }
        packets.extend(Self::collect_packets(&mut encoder, timestamp)?);
        Ok(packets)
    }

    fn drain(&self) -> std::result::Result<Vec<EncodedPacket>, String> {
        let mut encoder = self.encoder.lock().unwrap_or_else(|e| e.into_inner());
        match encoder.send_eof() {
            Ok(()) | Err(ffmpeg::Error::Eof) => {}
            Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                let mut packets = Self::collect_packets(&mut encoder, 0)?;
                encoder.send_eof()
                    .map_err(|error| format!("starting AMD AMF drain failed: {error}"))?;
                packets.extend(Self::collect_packets(&mut encoder, 0)?);
                return Ok(packets);
            }
            Err(error) => return Err(format!("starting AMD AMF drain failed: {error}")),
        }
        Self::collect_packets(&mut encoder, 0)
    }
}

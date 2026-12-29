//! Windows backend: D3D12 graphics/compute and FFmpeg D3D11VA/AMF codecs.
pub mod gpu;
pub mod decode;
pub mod encode;
pub(crate) mod ffmpeg_backend;
pub(crate) mod worker;

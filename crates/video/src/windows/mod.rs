//! Windows backend: D3D12 for graphics/compute, FFmpeg D3D11VA/AMF hardware codecs, and Media Foundation fallback.
pub mod gpu;
pub mod decode;
pub mod encode;
pub(crate) mod ffmpeg_backend;
pub(crate) mod mf;
pub(crate) mod worker;

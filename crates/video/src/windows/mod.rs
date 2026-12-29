//! Windows backend: D3D12 for graphics/compute and Media Foundation for codec sessions.
pub mod gpu;
pub mod decode;
pub mod encode;
pub(crate) mod ffmpeg_backend;
pub(crate) mod mf;
pub(crate) mod worker;

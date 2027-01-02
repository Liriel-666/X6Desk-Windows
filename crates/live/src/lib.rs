//! Live output: FLV and an RTMP publisher, the frame protocol for our OBS plugin, DMA-BUF export of render targets and
//! the PipeWire camera node; on macOS the plugin's IOSurface ring and Syphon servers, which OBS's Syphon Client source
//! shows; on Windows the plugin's ring of shared D3D11 textures.
// wgpu's types nest deeper than 128 when checked for Send / Sync (rust-lang/rust#159228)
#![recursion_limit = "256"]

mod amf;
#[cfg(any(target_os = "linux", windows))]
mod barrier;
#[cfg(windows)]
pub mod d3d11;
#[cfg(target_os = "linux")]
pub mod dmabuf;
pub mod flv;
#[cfg(target_os = "macos")]
pub mod iosurf;
pub mod obs;
#[cfg(target_os = "linux")]
pub mod pw;
pub mod rtmp;
#[cfg(not(target_os = "linux"))]
mod stub;
#[cfg(target_os = "macos")]
pub mod syphon;
#[cfg(not(target_os = "linux"))]
pub use stub::{dmabuf, pw, unsupported};
#[cfg(all(test, target_os = "linux"))]
mod tests;

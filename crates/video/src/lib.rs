//! The shared device (`Gpu`), H.265 / H.264 parsers, hardware decode into NV12 / P010 pictures that wgpu samples and
//! encode from NV12 / P010 pictures that wgpu fills: Vulkan Video on Linux, VideoToolbox on macOS (`mac`), with the
//! same API. Windows currently exposes D3D12 adapter/device setup; Media Foundation codec interop is not implemented.
mod bits;
// the Vulkan encoder writes its parameter sets; `check` and the parser tests write test streams
#[cfg(any(target_os = "linux", target_os = "macos", test))]
mod bitw;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod check;
#[cfg(target_os = "linux")]
pub mod decode;
#[cfg(target_os = "linux")]
pub mod encode;
#[cfg(target_os = "linux")]
pub mod gpu;
pub mod h264;
pub mod h265;
#[cfg(target_os = "macos")]
mod mac;
mod pic;
mod stream;

#[cfg(target_os = "windows")]
pub mod windows;

/// Windows D3D12 adapter discovery and device creation. This is intentionally a separate API until
/// Media Foundation decode/encode and the cross-device surface path are implemented.
#[cfg(target_os = "windows")]
pub use windows::gpu as windows_gpu;

#[cfg(target_os = "macos")]
pub use mac::{decode, encode, gpu};

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use decode::{Codec, Decoder, Ring};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use encode::{Cfg, Encoder, Input, Packet, Rate};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use gpu::Gpu;
#[cfg(target_os = "linux")]
pub use gpu::VideoQueue;

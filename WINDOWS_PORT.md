# Windows port: portable X6Desk

This document tracks the Windows port. It is intentionally separate from the Linux/macOS
backends until each native path has been implemented and tested.

## Target machine used for initial compatibility work

- Windows 10/11 x64
- Intel Core i7-7700K with Intel HD Graphics 630
- AMD Radeon RX Vega 64

## Backend design

### GPU compute and rendering

Use wgpu's Direct3D 12 backend on Windows. Keep adapter selection explicit so a user
can choose the Vega 64 or the Intel integrated GPU. Automatic selection should prefer
the discrete Vega 64, then fall back to the Intel adapter if device creation fails.
The existing wgpu compute shaders and stitch pipeline should remain backend-neutral.

### Video decode and encode

Use Windows Media Foundation hardware MFTs, with Direct3D 11-aware transforms where
the driver exposes them. Enumerate decoder and encoder MFTs per adapter/device rather
than assuming that every adapter supports every codec. The Intel HD Graphics 630 and
Vega 64 have different codec capabilities and driver exposure.

The first implementation should use NV12/P010 frame surfaces and a conservative
copy/interop path into wgpu textures. Zero-copy interop can be added after correctness
and synchronization are proven. If a hardware MFT is unavailable or rejects a stream,
report that clearly and use a software fallback when one is available.

References:
- [wgpu backends](https://wgpu.rs/doc/wgpu/enum.Backend.html)
- [Direct3D 11 video decoding in Media Foundation](https://learn.microsoft.com/en-us/windows/win32/medfound/supporting-direct3d-11-video-decoding-in-media-foundation)
- [Direct3D-aware Media Foundation transforms](https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-aware-mfts)
- [Hardware Media Foundation transforms](https://learn.microsoft.com/en-us/windows/win32/medfound/hardware-mfts)

## Porting milestones

- [x] Add a Windows x64 CI workflow that checks the video crate and app, builds a release executable, and assembles a portable ZIP artifact (build result still pending).
- [x] Add a Windows wgpu/D3D12 shared graphics-device API and adapter selection compatible with the app's global GPU manager.
- [x] Add the Media Foundation process-runtime binding (`MFStartup`/`MFShutdown`) as the base for native codec sessions.
- [ ] Implement the Windows `Decoder`/`Ring` API and Media Foundation H.264/H.265 decode to NV12/P010; the app's clip/player pipeline still depends on these types.
- [ ] Implement the Windows `Encoder`/`Input` API and Media Foundation H.264/H.265 encode from NV12/P010; live output and export still depend on these types.
- [ ] Add cross-device texture transfer/synchronization and test Intel + AMD combinations.
- [ ] Verify Insta360 X6 .insv parsing, stitching, gyro metadata, and export.
- [ ] Package a portable folder (executable plus required runtime assets), no installer.

## Current status

The Linux Vulkan Video and macOS VideoToolbox implementations are not Windows
implementations. The Windows branch now exposes a shared D3D12 graphics-device API,
adapter listing/selection through the app's common GPU manager, and a process-wide
Media Foundation runtime lease.
The app is not yet buildable on Windows because its player/export/live pipelines
still require the platform-specific Decoder, Ring, Encoder and Input APIs. Media Foundation decode/encode, X6 playback/stitching,
export validation, and GPU interop are still outstanding; no working Windows
release is claimed until the CI build and real-camera-file tests pass.

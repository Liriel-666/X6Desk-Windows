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

Use Windows Media Foundation transforms for H.264/H.265. MFT registration is
machine-wide, so enumeration alone does not identify which GPU a transform will use.
The runtime must create a D3D11 device manager for the selected adapter and pass it
to D3D11-aware transforms. The Intel HD Graphics 630 and Vega 64 can expose different
codec/profile support through their drivers.

The initial transfer path should be conservative: copy decoded NV12/P010 output into
wgpu textures and copy the stitcher's NV12/P010 input to encoder-owned surfaces. Keep
the D3D11/MFT and D3D12/wgpu resources separate until an explicit shared-resource or
D3D11-on-12 bridge is implemented and synchronized. Zero-copy interop can follow
after correctness is demonstrated. Hardware MFTs are asynchronous, so the codec
worker must drain output independently of input submission and preserve sample
timestamps/B-frame order. If a hardware MFT is unavailable or rejects a profile,
report that clearly and use a software fallback only where available.

References:
- [wgpu backends](https://wgpu.rs/doc/wgpu/enum.Backend.html)
- [Direct3D 11 video decoding in Media Foundation](https://learn.microsoft.com/en-us/windows/win32/medfound/supporting-direct3d-11-video-decoding-in-media-foundation)
- [Direct3D-aware Media Foundation transforms](https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-aware-mfts)
- [Hardware Media Foundation transforms](https://learn.microsoft.com/en-us/windows/win32/medfound/hardware-mfts)

## Porting milestones

- [x] Add a Windows x64 CI workflow that checks the video crate and app, compiles video unit tests, builds a release executable, and assembles a portable ZIP artifact (build result still pending).
- [x] Make Windows CI fetch Git LFS model assets and run the `stitch::calib` parser tests as well as the video-crate tests.
- [x] Add a Windows wgpu/D3D12 shared graphics-device API and adapter selection compatible with the app's global GPU manager.
- [x] Port RAFT's device-specific cache slot/lock code away from unconditional Unix file-permission APIs; keep Unix-only permission/symlink tests gated.
- [x] Add the Media Foundation process-runtime binding (`MFStartup`/`MFShutdown`) as the base for native codec sessions.
- [x] Add Windows `Decoder`/`Ring` compatibility types and allocate NV12/P010 plane textures; actual MFT input, asynchronous output drain, sample timestamps and B-frame reordering are still missing.
- [x] Add Windows `Encoder`/`Input` compatibility types and a wgpu render-pass copy from the export buffer into NV12/P010 planes; actual MFT session creation, frame submission, parameter-set extraction and packet drain are still missing.
- [ ] Connect Media Foundation decoder output to the timestamped frame queue used by Player and Export; preserve B-frame presentation order and seek/restart semantics. A tested unique-token timestamp-to-frame-slot helper handles reordered output without relying on possibly duplicated source PTS values; token exhaustion is checked and a stream flush resets the token epoch. The shared clip loop now passes each Windows sample's original MP4 PTS, duration, and track timescale into a Windows-only timed decode entry point; exact integer conversion to Media Foundation 100-ns units is covered by tests. The Windows entry point now also converts the MP4 demuxer's length-prefixed NAL list into Annex-B start-code framing, with empty-NAL and overflow tests. The converted access unit is prepared at the Windows boundary but is not yet submitted to an MFT worker; the entry point still reports unsupported.
- [x] Add timestamped compressed-sample submission to an activated decoder MFT and a ProcessOutput drain primitive that returns owned, tightly packed NV12/P010 bytes with the MFT presentation timestamp, and explicitly distinguishes `NEED_MORE_INPUT` from `STREAM_CHANGE`. A stream-change renegotiation helper now enumerates available output types and accepts only the requested NV12/P010 subtype and exact coded dimensions, then refreshes output-buffer requirements. A pure matching predicate is covered by tests for correct format, wrong subtype, and changed dimensions; resolution changes are rejected because the ring textures are fixed-size. The 2D-buffer copier honors positive row pitch and rejects unsupported negative-pitch layouts.
- [ ] Connect Media Foundation encoder input/output to Export and RTMP; produce validated SPS/PPS/VPS and MP4/FLV packets.
- [x] Create a D3D11 video device on the DXGI adapter matching the selected D3D12 GPU and expose the `MF_SA_D3D11_AWARE` / `MFT_MESSAGE_SET_D3D_MANAGER` attachment helper.
- [x] Add an apartment-bound hardware-MFT activation wrapper with explicit shutdown and COM/MF lifetime ownership; MFT enumeration runs on a dedicated COM MTA worker.
- [x] Add a combined adapter-bound MFT session constructor that creates the selected adapter's D3D11 manager, activates the transform on the same MTA thread, and attaches the manager before media-type negotiation.
- [x] Make the COM apartment lease non-Send/non-Sync and reject an existing STA instead of treating it as an MTA.
- [x] Add progressive video media-type construction and single-stream decoder input/output type negotiation, including dimensions, frame rate, pixel aspect ratio, and negotiated output-buffer requirements.
- [ ] Add D3D11/MFT-to-D3D12/wgpu texture transfer and synchronization; test Intel + AMD combinations.
- [ ] Implement a timestamped asynchronous decoder output queue that preserves H.264/H.265 B-frame order.
- [x] Recognize X6 bare-air lens ID 193 in V6 offset parsing and reject mismatched dual-lens IDs/dimensions; this is synthetic structural coverage only, not validation of X6 projection geometry.
- [ ] Verify Insta360 X6 .insv parsing, stitching, gyro metadata, and export.
- [ ] Package a portable folder (executable plus required runtime assets), no installer.

## Current status

The Linux Vulkan Video and macOS VideoToolbox implementations are not Windows
implementations. The Windows branch now exposes a shared D3D12 graphics-device API, adapter listing/selection,
a process-wide Media Foundation runtime and hardware-transform enumeration, an adapter-matched
D3D11 video-device manager with its D3D-aware MFT attachment helper and a combined
adapter-bound MFT session constructor, plus a progressive video media-type builder and single-stream decoder type-negotiation entry point, plus the shared
Decoder/Ring and Encoder/Input compatibility types. The encoder input has a GPU-side copy
path from the renderer's NV12/P010 buffer into plane textures.

The media-type negotiation and sample I/O helpers currently target the conventional stream-ID-zero, single-input/single-output MFT shape. They can submit a timestamped compressed access unit and retrieve one output sample with its presentation timestamp. The output path requires a single IMF2DBuffer2 NV12/P010 surface, strips positive row-pitch padding into tightly packed Y + UV planes, and rejects negative pitch or unsupported buffer shapes rather than silently misreading them. The output helper reports MFT stream-change separately from normal need-more-input, and a helper can renegotiate the requested output subtype and exact dimensions and refresh buffer requirements. The future worker still needs to call this helper when it receives that signal. These helpers are not yet connected to a decode worker or the wgpu plane upload path. A tested timestamp-to-frame-slot FIFO helper is present, including duplicate-PTS and reordered-output cases, but no production caller uses it yet. Transforms requiring custom stream IDs or multiple streams still need explicit handling. The compatibility types are not yet a working codec backend: the decoder deliberately returns
an explicit unsupported error rather than inventing frames, and the encoder does not yet create
an MFT session or emit packets. The remaining major work is wiring the MFT activation wrapper into real codec sessions, negotiating input/output
media types, implementing asynchronous ProcessInput/ProcessOutput and per-frame timestamps/B-frame reordering,
transferring NV12/P010 surfaces, and validating real X6 files. No working Windows release is claimed until the app builds and actual X6 recordings
play, stitch, stabilize and export correctly.


Windows Media Foundation sessions now expose explicit begin/start-of-stream, flush-and-restart, and end-of-stream lifecycle notifications. These are prerequisites for seek-safe worker integration and are not yet called by the decoder path.

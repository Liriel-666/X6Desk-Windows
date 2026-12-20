# X6Desk for Windows (portable)

This is an experimental Windows x64 port. It is not yet a supported or validated
Insta360 X6 release.

## Run

1. Extract the ZIP to a writable folder.
2. Run `x5desk.exe`.
3. Keep the original camera files unchanged and work on copies until export has
   been validated.

No installer is used. The application is built for Windows x64 with the MSVC
Rust target.

## X6 camera compatibility

The Windows target and the camera-format port are separate tasks. The current stitching calibration is still X5-specific; the X6 lens IDs, front/back geometry, IMU coordinate conversion and video-track order are not yet validated. See [X6_COMPATIBILITY.md](X6_COMPATIBILITY.md) for the concrete blockers and validation plan. Do not treat a successful Windows compile as evidence that X6 footage is supported.

## Current Windows-port status

- Direct3D 12 adapter discovery/device creation is implemented in the Windows video backend.
- The calibration parser recognizes the X6 bare-air lens ID `193` in V6 offsets and checks matching profile IDs and dimensions for both lenses. This is parser-level groundwork only; the synthetic test is not a real X6 recording, and X6 stitching geometry remains unverified.
- The Windows workflow checks out Git LFS assets because TinyCLIP's ONNX models are LFS-backed; the X6 calibration parser tests run as part of the CI job. The model weights are embedded during compilation.
- The RAFT model cache is now platform-neutral for its lock and directory handling; Linux-only cache permission tests remain gated.
- The discrete AMD Radeon is preferred automatically; the Intel integrated adapter can be selected as an alternative.
- Media Foundation hardware-transform discovery runs on a dedicated COM MTA worker; a D3D11 device-manager factory for the selected adapter and an apartment-bound MFT activation helper are present. Actual decoder/encoder sessions and frame-surface interop are not connected yet.
- Media Foundation hardware-transform discovery is implemented, but the decoder and encoder session pipelines are not connected yet. Windows Decoder/Ring and Encoder/Input compatibility APIs exist; decode and encoded-packet output are not operational.
- The Windows decoder currently reports an explicit not-yet-connected error instead of returning fake frames; the encoder does not yet emit H.264/H.265 packets.
- Insta360 X6 `.insv` playback, gyro stabilization, stitching, export,
  and GPU interoperability still require implementation and tests on actual X6 recordings.
- The read-only `x5desk.exe --x6-status [--watch]` command can query an X6 in USB Android App mode for model, firmware, battery, storage and capture state. It does not change settings or start capture. Full camera control and live USB preview are not part of this Windows target yet.

The CI ZIP, if produced, is a development artifact, not a claim that all editing features work. The Windows app still needs compile verification. Even if it builds, the codec session and packet pipelines are incomplete, so the ZIP is not yet a usable X6 video editor.

## Troubleshooting

If startup fails, update the AMD and Intel graphics drivers and install current
Windows updates. Keep the CI build log with any crash report.

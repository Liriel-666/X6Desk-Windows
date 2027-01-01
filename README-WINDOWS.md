# X6Desk for Windows (portable)

This is an **experimental, unofficial Windows x64 development build** of the X5Desk fork. It is not a supported release and is not yet a validated Insta360 X6 editor.

For the overall fork scope and project status, see [README.md](README.md). For X6 camera-format blockers and the validation plan, see [X6_COMPATIBILITY.md](X6_COMPATIBILITY.md).

## Run the portable build

1. Download the x6desk-windows-x64-portable artifact from a successful run of the [Windows x64 GitHub Actions workflow](https://github.com/Liriel-666/X6Desk-Windows/actions/workflows/windows.yml).
2. Extract the ZIP to a writable folder.
3. Run x5desk.exe.

No installer is used. The package includes the FFmpeg runtime DLLs and license material assembled by CI. Keep original camera files unchanged and work on copies until playback and export have been validated.

## Windows implementation

- The application is built for Windows x64 with the MSVC Rust target and wgpu's Direct3D 12 backend.
- GPU adapter discovery and D3D11 device setup are implemented for the Windows video paths. The selected discrete AMD Radeon is preferred when available; the Intel integrated adapter can be selected as an alternative.
- The video crate includes FFmpeg D3D11VA decode / AMF encode support and a Media Foundation transform path. The decoder attempts FFmpeg D3D11VA first and falls back to Media Foundation if startup fails.
- Media Foundation transform activation and worker operations use a dedicated COM MTA thread. Decoder output is copied into system memory before upload to the application's GPU textures; this is not a zero-copy pipeline.
- The H.264/HEVC Media Foundation encoder is connected to the export-facing API. NV12/P010 frames are submitted, output is drained, and encoded packets are passed to the MP4 muxer.
- The Windows workflow checks out Git LFS assets, builds the application, runs selected crate tests and assembles a portable ZIP.

These are implementation details, not a claim that hardware acceleration or export works reliably on every machine. GPU/driver compatibility, actual hardware transform selection, output bitstream compatibility, rate control, frame ordering, audio/video synchronization and MP4 playback still require validation on real systems. The current QP mode is a bitrate approximation, not exact constant-QP encoding.

## Known limitations

- Decoder presentation timestamps and reordered frames are still being investigated. Some Media Foundation transforms return missing or zero timestamps; the current recovery logic includes a FIFO fallback and is not a complete B-frame reordering solution.
- A successful CI build verifies compilation and the tests run by that workflow. It does not prove real-time playback, correct audio/video synchronization, 4K/HEVC stability or successful export on a user's GPU.
- X6 calibration parsing recognizes the bare-air lens ID 193 in the relevant V6 layout, but the lens geometry and coordinate conversion are not validated against real X6 footage.
- X6 INSV playback, gyro stabilization, front/back lens ordering, stitching and end-to-end export remain unverified on actual X6 recordings.
- X6 dive-case lens IDs 198 and 199 are not supported.
- The read-only x5desk.exe --x6-status [--watch] command can query selected camera information when an X6 is connected in USB Android App mode. It does not change settings or start capture. Full camera control and live USB preview are not included.

## X6 camera compatibility

The Windows target and the camera-format port are separate tasks. The inherited stitching calibration and motion conventions are X5-specific. The X6 lens IDs, front/back geometry, IMU coordinate conversion and video-track order must be validated independently.

See [X6_COMPATIBILITY.md](X6_COMPATIBILITY.md) for the concrete blockers and validation plan. Do not treat a successful Windows compile as evidence that X6 footage is supported.

## Troubleshooting

- Install current Windows updates and update the Intel/AMD graphics drivers.
- Extract the portable ZIP to a normal writable folder rather than running it from inside the ZIP.
- When reporting a problem, include the Windows version, GPU model and driver version, the exact build/workflow run, and the relevant log output.
- Test with copies of source footage. Do not use experimental builds as the only copy of important recordings.
- Preview resolution (player, media library, editor): Full, HQ (half width and height) or SD (a quarter). HQ and SD shrink the decoded pictures on the GPU, so playback needs less work; small videos are reduced less. Export always uses the full source and the resolution chosen in the export dialog. If reduced pictures look wrong, set the environment variable X6DESK_SCALER=cpu.
- Export encoder "Software (CPU)" (Settings): H.265 uses x265 (8 and 10 bit), H.264 the Windows encoder. It is much slower than AMD or Quick Sync. x265 is GPL-2.0-or-later, which does not fit this project's noncommercial license: use builds that include it privately and do not pass them on.

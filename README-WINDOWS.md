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

## Current Windows-port status

- Direct3D 12 adapter discovery/device creation is being added through wgpu.
- The intended preferred compute/render adapter is the discrete AMD Radeon.
- The Intel integrated adapter is intended as a selectable alternative.
- Media Foundation H.264/H.265 decode and encode are not implemented yet.
- Insta360 X6 `.insv` compatibility, gyro stabilization, stitching, export,
  and GPU interoperability still require testing on actual X6 recordings.
- No camera control or live USB preview is part of this Windows target.

The CI ZIP is a development artifact, not a claim that all editing features work.

## Troubleshooting

If startup fails, update the AMD and Intel graphics drivers and install current
Windows updates. Keep the CI build log with any crash report.

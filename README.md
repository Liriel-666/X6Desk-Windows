# X6Desk — unofficial Windows / Insta360 X6 development fork

This repository is an **unofficial development fork of [X5Desk](https://github.com/anlumo/x5desk)**. It tracks two related but separate goals:

1. Bring the X5Desk desktop application to **Windows x64**.
2. Investigate and implement **Insta360 X6** camera support.

Neither goal should be considered complete just because the application compiles. This branch is experimental; playback, editing, stitching and export still require validation on real Windows systems and real camera recordings.

## What this fork changes

### Windows x64 port

- Adds a Windows desktop build using Rust's x86_64-pc-windows-msvc target.
- Uses wgpu's Direct3D 12 backend for the application GPU work.
- Adds Windows video paths based on FFmpeg D3D11VA / AMF and Windows Media Foundation transforms.
- Builds a portable ZIP rather than an installer. The package includes the executable, FFmpeg runtime DLLs, license material and required model assets.
- Provides a Windows CI workflow that builds and tests the relevant crates and application.

The Windows video work is still under active development. Hardware transform availability varies by GPU and driver; decoder timestamp/reordering, hardware encoder behavior, MP4 output and end-to-end playback/export still need real-device testing. A successful CI build is a compile/test result, not proof that every media path works.

See **[README-WINDOWS.md](README-WINDOWS.md)** for Windows build and run notes.

### Insta360 X6 work

The upstream project is X5-focused. X6 support requires more than changing the executable target or recognizing a camera model. Lens calibration, lens order, image geometry, IMU coordinate conversion, stabilization and stream layout must all agree with actual X6 footage.

Work in this fork includes early parser support for the X6 bare-air lens ID and reading selected X6 camera/trailer metadata. These are groundwork only; they do not mean X6 footage is fully supported.

See **[X6_COMPATIBILITY.md](X6_COMPATIBILITY.md)** for known blockers and the validation plan.

## Current status at a glance

| Area | Status |
| --- | --- |
| Windows x64 compilation | CI build succeeds on tested branch revisions |
| Portable Windows package | Produced by the Windows CI workflow |
| Windows GPU/video integration | In progress; hardware-specific runtime validation remains |
| H.264 / HEVC decode and encode | Code paths are integrated; timestamp, reordering, driver and playback behavior remain under test |
| X6 metadata and calibration parsing | Partial, parser-level work only |
| X6 playback, stitching and stabilization | Not yet validated against real X6 recordings |
| Full X6 editing/export workflow | Not yet validated |

Status can change as development continues. Check the branch's [latest Actions runs](https://github.com/Liriel-666/X6Desk-Windows/actions/workflows/windows.yml) for the current CI result.

## Getting a Windows build

1. Open the [Windows x64 workflow](https://github.com/Liriel-666/X6Desk-Windows/actions/workflows/windows.yml).
2. Select a successful run on the windows-portable-x6 branch.
3. Open its Artifacts section and download x6desk-windows-x64-portable.
4. Extract the ZIP to a writable folder and run x5desk.exe.

The portable artifact is a development build, not a supported release. Keep original camera files unchanged and test with copies. Do not rely on it for important footage until playback and export have been checked.

## Building from source

The Windows workflow documents the tested CI setup. In broad terms it requires:

- Windows x64 with the MSVC C++ build tools and Windows SDK.
- A stable Rust toolchain and the x86_64-pc-windows-msvc target.
- Git LFS, because some model assets are stored as LFS objects.
- The FFmpeg development SDK and libraries used by the Windows video crate; CI installs these through vcpkg.

Typical commands after installing the prerequisites:

```powershell
git lfs install
git clone https://github.com/Liriel-666/X6Desk-Windows.git
cd X6Desk-Windows
git switch windows-portable-x6
rustup target add x86_64-pc-windows-msvc
cargo check --locked -p app --target x86_64-pc-windows-msvc
cargo build --locked --release -p app --target x86_64-pc-windows-msvc
```

The workflow is the authoritative reference for the complete FFmpeg/vcpkg environment and packaging steps. A local build may need the same environment variables and SDK configuration as CI.

## Camera status command

The Windows build includes a read-only diagnostic command for an X6 connected in USB Android App mode:

```powershell
x5desk.exe --x6-status
x5desk.exe --x6-status --watch
```

It can query available camera information such as model, firmware, battery, storage and capture state. It does not change camera settings or start recording. Full camera control and live USB preview are not part of this Windows target yet.

## Upstream and licensing

- Upstream project: [anlumo/X5Desk](https://github.com/anlumo/x5desk)
- This fork: [Liriel-666/X6Desk-Windows](https://github.com/Liriel-666/X6Desk-Windows)
- License: [PolyForm Noncommercial License 1.0.0](LICENSE)

This is an independent, unofficial fork and is not affiliated with or endorsed by Insta360. The project is provided as-is; consult the license before using, modifying or redistributing it.

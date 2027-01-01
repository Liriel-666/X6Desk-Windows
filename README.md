# <picture><source media="(prefers-color-scheme: dark)" srcset="docs/logo/logo-dark.svg"><img src="docs/logo/logo-light.svg" alt="X5Desk" width="360"></picture>

X5Desk (x5desk until December 2026) is an unofficial desktop app for the Insta360 X5 360° camera: a player, an editor,
camera control, live output and export. It runs on Linux (Wayland or X11, Vulkan), on macOS (Metal) and, experimentally,
on Windows (Vulkan); everything from decoding to the AI models runs on the GPU, and no FFmpeg is involved. The interface
follows your system's language: British English where that is the custom (spelling, number plates, dates and a 24-hour
clock), US English otherwise (Settings › General › Language overrides it).

[![The Viewer showing a 360° recording of the Brandenburg Gate in the Wide lens preset with Dewarp, paused, the seek bar
below it and the View, Stabilize, Follow a subject and Privacy settings beside it](docs/screenshots/viewer.webp)](docs/screenshots/viewer.webp)

<table>
  <tr>
    <td><a href="docs/screenshots/library.webp"><img src="docs/screenshots/library.webp" width="390" alt="The Library
      showing the connected camera's album grouped by day as thumbnails, one recording selected and its details and
      Download button on the right"></a><br>Library: the camera's album by day, with details</td>
    <td><a href="docs/screenshots/edit.webp"><img src="docs/screenshots/edit.webp" width="390" alt="Edit with three
      clips on the timeline with highlight marks and their audio, the viewer at the playhead and the first clip's color
      adjustments in the inspector"></a><br>Edit: three clips, highlight marks, color</td>
  </tr>
  <tr>
    <td><a href="docs/screenshots/export.webp"><img src="docs/screenshots/export.webp" width="390" alt="The Export
      sheet over the Viewer: preset cards, range, look, processing with face and license plate blur on, audio filters
      and the size estimate"></a><br>The Export sheet over the Viewer</td>
    <td><a href="docs/screenshots/camera.webp"><img src="docs/screenshots/camera.webp" width="390" alt="The Camera
      place with the X5 connected over USB: the live preview in the Linear lens preset, the camera's modes, the record
      button and its settings"></a><br>Camera: the live preview, modes and settings</td>
  </tr>
  <tr>
    <td><a href="docs/screenshots/stream.webp"><img src="docs/screenshots/stream.webp" width="390" alt="Stream
      following a person on the camera's live preview while live to OBS, the preview showing the person sharp and the
      rest blurred, with the RTMP, OBS source and PipeWire camera cards"></a><br>Stream: following a person, live to
      OBS with the background blurred</td>
    <td><a href="docs/screenshots/activity.webp"><img src="docs/screenshots/activity.webp" width="390" alt="Activity
      listing downloads from the camera and two exports, running, waiting and finished, with progress and the folders
      files go to"></a><br>Activity: downloads and exports</td>
  </tr>
</table>

X5Desk is a personal project. It is not affiliated with, endorsed by or supported by Insta360 (Arashi Vision Inc.).
"Insta360" and "X5" are their trademarks and are used here only to say which camera the app works with.

## What it does

- **Library and player.** One browser of the recordings and photos in your X5Desk folder, exports and recent files, on
  the connected camera and on a card, by day, with details and the next action beside them. Opens X5 recordings
  (`.insv`, `.lrv`) and photos (`.insp`, `.jpg`) and stitches the two lenses live. Views: the X5's lens presets (Tiny
  Planet, Wide, Linear, Narrow) with Dewarp, a zoom, or the whole sphere. Stabilization from the camera's gyro: free,
  horizon lock, direction lock, or a forward view along the direction of travel. The seam is aligned by optical flow
  (RAFT). Recordings with the X5's 360° audio play its omnidirectional channel on both sides. Frame grabs as JPEG, with
  noise reduction on night footage.
- **Tracking and framing.** Follow a subject you box or click on a paused frame, or let auto framing pick the clip's
  main subject. Faces and license plates can be blurred. Highlights become an auto edit, cut to a music
  track's beats if you give it one.
- **Library search.** Type words to rank your recordings and photos, and the camera's files by their thumbnails, by
  what their pictures show; tags (night, ride, city, …) and near-duplicates come from the same model.
- **Editor.** A timeline with trim, split, speed ramps, freeze frames and each clip's waveform; reframing with keys in
  the Viewer's lens presets and camera movement presets; looks (`.cube` LUTs) and color adjustments per clip; music
  that ducks under the clips' audio, a wind filter and voice denoise; text, stickers, watermark and a nadir patch; undo
  and project files.
- **Effects.** On a clip of the edit, in its Effects tab: Empty Scene, Light Trails, Frame Stack, Frame Delay, Freeze
  Trail, Echo Trail, Planet Pair, New Sky, and editing presets such as Dolly Zoom, Pull Out or Passing Vehicle.
- **Camera.** One screen over USB, Wi-Fi or Bluetooth: the live preview in the Viewer's lens presets, the camera's
  modes and settings, the shutter with timelapse, self-timer and highlight marks, its details and clock; the album in
  the Library with thumbnails and resumable downloads (listed in Activity), import from the card. On Linux the X5's
  Webcam Mode works as a source as well.
- **Stream.** Send the player or the live preview (on Linux also the webcam picture) to an RTMP server, to OBS (a source
  plugin, whose view source can leave out or blur the background behind the person it follows; on macOS also a Syphon
  output for OBS's Syphon Client source and VJ apps) or, on Linux, to other apps as a PipeWire camera, with one Go live;
  the view can follow a person, in a recording or on the live camera.
- **Export.** H.265 (8 or 10 bit) and H.264, as 360 video with spherical metadata or flat along the view, with the
  options above. Every Export… opens a sheet over what you're looking at: presets or your own size, codec and rate,
  the range, a look, the seam, stabilization, blur and audio filters, and where the file goes, with its size estimated;
  for a flat export that follows a person, a color, a picture or a blur behind them. The camera's stereo audio is
  copied where nothing changes it; 360° audio is mixed to stereo.
  The job runs in Activity, with the camera's downloads and the jobs agents start through `x5desk mcp`; there you
  follow, cancel or retry it. Closing X5Desk while exports run asks first: quit when they're done, quit now (they're
  canceled) or cancel.
- **For AI agents.** `x5desk mcp` is an MCP server that lets an agent list and download the album, render stills and run
  exports (the 360 sphere or a flat view, the Viewer's lens presets too), in tiers you enable in Settings › AI agents
  (or `x5desk mcp enable`); the command that adds X5Desk to Claude Code is there too (`x5desk mcp --print-config` also
  prints Claude Desktop's entry). While the X5Desk window is open (Linux and macOS), agents work through it and share
  its camera, their renders in a helper process rather than on the window's GPU; when it closes, an agent's
  `x5desk mcp` takes over. The Player tier (on only once you switch it on) lets agents open files in the Viewer, play,
  seek, turn the view and see its picture; it needs the X5Desk window open (without it the player tools say so), and an
  older `x5desk mcp` doesn't know it (Settings warns while it's on). A file an agent opens shows in the Viewer, marked
  "Opened by an agent" until you open a file yourself (that one too); it doesn't take you to the Library from another
  place, bring the window forward or join your recent files, and while a live output streams the Viewer agents can only
  see its picture. Settings › AI agents says who hosts them: if another program holds the camera when the window
  starts, the window hosts agents once its own camera is connected; while an agent's `x5desk mcp` finishes a job
  first, Take over now cancels it, and after a failure Retry tries again.
  In Activity, Agents shows the same at the top, with Pause agents while this window is open and Resume (switch tiers
  off in Settings for a lasting stop), Stop agents' jobs (it asks first, then pauses agents, cancels their renders and
  downloads and stops a recording an agent started), the recent calls (agents' and your own Cancel) and Show log.
  Disconnecting the camera while an agent's recording runs on it asks first, then pauses agents and stops that recording
  before it disconnects (if the recording ends while it asks, it just disconnects). The Camera place says when an agent
  is taking a photo or deleting files on the camera, and the Library says when an agent opened a card, with Back to the
  camera. Closing the window while an agent's render or recording or a live output runs asks first, listing them: Quit
  when done (agents get no new jobs meanwhile, and the window closes once they end; an agent's export waiting for your
  RTMP stream, which ends only with the window, isn't waited for, nor are live outputs: with only those running it
  offers Quit now and Cancel), Quit now (renders canceled, the recording and the live outputs stopped) or Cancel;
  agents' downloads go on when an agent next uses X5Desk. With unsaved changes to the project, New, Open and quitting
  ask first whether to save them: Save, Don't Save or Cancel. On macOS Cmd-Q and the Dock's Quit ask the same way,
  bringing a minimized, hidden or background X5Desk to the front to ask (with nothing running and nothing unsaved it
  just quits); logging out, restarting or shutting down doesn't ask (X5Desk hands the agents over and quits).

The app's Help has a page for each place, with its keys. Every command with a keyboard shortcut, apart from Escape, is
in the menus, shown with its main key: on macOS in the menu bar, on Linux and Windows under the X5Desk logo at the top
left (or F10). Help › Keyboard Shortcuts lists every key, second keys and Escape included. Settings X5Desk has not been
run with on a real X5 are marked untested in the app. `ARCHITECTURE.md` describes the code, `TODO.md` what is open.

## Requirements

- Linux on x86-64 with Wayland or X11, PipeWire (1.2 or newer for the archive, see Install), ALSA and D-Bus (BlueZ
  for Bluetooth); file dialogs come from xdg-desktop-portal.
- A GPU whose Vulkan driver decodes and encodes H.265 and H.264 (Vulkan Video). X5Desk is developed on AMD graphics with
  Mesa's RADV (Mesa 26). On NVIDIA it has been run on one card, an RTX 4090 with driver 620.73, without a display
  attached: playback, stills and exports work there. That driver now and then leaves a picture half decoded; X5Desk
  notices and decodes it again (Settings → Graphics counts them). Intel graphics are untested. Settings → Graphics shows
  what the app found; on a machine with two GPUs the app takes the faster one, or the other when the faster one doesn't
  come up (Settings → Graphics then says why). Settings → Graphics › GPU to use picks one from the next start (if it
  doesn't come up, the app starts on the fastest that does and Graphics says why),
  `x5desk --gpu <number or part of the name>` (e.g. `--gpu radeon`) overrides it for one start, and `x5desk --gpu list`
  lists the GPUs with what they decode and encode; `x5desk mcp` takes `--gpu` too.
- An Insta360 X5. Other Insta360 cameras have not been tried.
- macOS 15 or later on Apple silicon also works (Metal, VideoToolbox); see "macOS" below and in `ARCHITECTURE.md`.
- Windows 10 or later is experimental. It needs a GPU driver with Vulkan Video (tried on an NVIDIA RTX 3080, driver
  621.47): playback, export and the camera's album and live preview work. Over Wi-Fi the camera needs no driver; over
  USB its app mode needs Windows' WinUSB driver bound to it once, which Zadig does (see "Windows" below); its U-disk
  mode needs none. The OBS source is written but has not run on Windows yet. Not done: Webcam Mode, the PipeWire
  camera's counterpart (a virtual camera) and waking the camera over Bluetooth. See "Windows port" in `TODO.md`.

## Install

X5Desk has no published release yet. Until it has one, build it from source (below); this section describes the
release's downloads.

Download `x5desk-<version>-x86_64.AppImage` from the Releases page, make it executable and run it:

```bash
chmod +x x5desk-<version>-x86_64.AppImage
```

```bash
./x5desk-<version>-x86_64.AppImage
```

The AppImage is built in Debian 12, so it needs glibc 2.36 or newer (Debian 12, Ubuntu 24.04, Fedora, Arch and later),
and brings PipeWire's client library, so the system's PipeWire may be older than 1.2. It mounts itself with FUSE
(`fusermount3` from fuse3, or `fusermount`); without FUSE, `--appimage-extract-and-run` runs it unpacked.
`--appimage-extract` unpacks it into `squashfs-root`, with this README, the license and the license texts of everything
bundled (`licenses/`).

`x5desk-<version>-x86_64-linux.tar.gz` holds the binary on its own: unpack it and run `x5desk`. It takes the system's
PipeWire library and so needs PipeWire 1.2 or newer as well as glibc 2.36 (Debian 13, Ubuntu 25.04, Fedora 42, Arch and
later). The archive also holds the desktop entry (`x5desk.desktop`), the icon, the udev rule (`70-x5desk.rules`), this
README, the license and the license texts of everything bundled (`licenses/`).

To use the camera over USB, choose **Android App** on the camera's USB menu. X5Desk talks to the camera directly, so
your user needs access to the USB device. If the camera is not found, add the rule (the archive's `70-x5desk.rules`)
and plug the camera in again:

```
# /etc/udev/rules.d/70-x5desk.rules
SUBSYSTEM=="usb", ATTR{idVendor}=="2e1a", TAG+="uaccess"
```

## Build from source

You need:

- Rust 1.100.1 (what X5Desk is developed with) or newer, from [rustup](https://rustup.rs).
- Git LFS. Two model files are stored in LFS; without it the checkout holds pointer files and the build fails while
  importing the models.
- A C toolchain, pkg-config, clang (for bindgen) and the development files of ALSA, D-Bus and PipeWire 1.2 or newer
  (Ubuntu 24.04's PipeWire 1.0 is too old: the link fails):

  ```bash
  # Debian 13, Ubuntu 25.04 or newer
  sudo apt install build-essential pkg-config clang libclang-dev git-lfs libasound2-dev libdbus-1-dev libpipewire-0.3-dev
  ```

  ```bash
  # Arch
  sudo pacman -S --needed base-devel clang git-lfs alsa-lib dbus pipewire
  ```

Then:

```bash
git lfs install
```

```bash
git clone https://github.com/anlumo/X5Desk.git
```

```bash
cd X5Desk && cargo build --release --locked -p app
```

The app is `target/release/x5desk`. The workspace's release profile keeps line tables, which makes that binary about
1.1 GB; `CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=debuginfo cargo build --release --locked -p app`
builds it without them.

The release archive and the AppImage are built by `.github/release-linux.sh` in a Debian 12 container, on a GitHub
runner for every `v<version>` tag (`.github/workflows/release.yml`) or by hand:

```bash
docker run --rm -v "$PWD:/src" -e CARGO_HOME=/src/target/cargo -e RUST=1.100.1 -e DIR=x5desk-local-x86_64-linux -e IMG=x5desk-local-x86_64.AppImage -e CARGO_PROFILE_RELEASE_DEBUG=0 -e CARGO_PROFILE_RELEASE_STRIP=debuginfo debian:12 /src/.github/release-linux.sh
```

It links PipeWire 1.4 from bookworm-backports. The AppImage is the AppImage project's runtime
([type2-runtime](https://github.com/AppImage/type2-runtime) 20251108, downloaded into `target/` once and checked against
its SHA-256) followed by a squashfs of an AppDir: `AppRun`, the app, PipeWire's client library with the plugins, modules
and `client.conf` it loads (and libselinux, which one of the modules links), the desktop entry and icon, and the
archive's README and license texts plus those of the runtime, PipeWire and libselinux. `AppRun`, the desktop entry and
the udev rule are in `packaging/`. `packaging/aur` holds the `PKGBUILD` of an AUR package, `x5desk-bin`, which is not
published.

The OBS source plugin is built separately and is not part of the release archive. It is licensed under the GPL,
version 2 or later (`crates/obs/LICENSE`), as OBS requires of its plugins: `cargo build --release --locked -p
obs` makes `target/release/libx5desk_obs.so`, which OBS loads as
`~/.config/obs-studio/plugins/x5desk-obs/bin/64bit/x5desk-obs.so`. On macOS it is a bundle, `x5desk-obs.plugin`,
which X5Desk.app carries and copies into OBS (macOS, below); on Windows a DLL that X5Desk copies there too (Windows,
below).

`cargo test --workspace` runs the tests. Those that need footage read X5 recordings of your own from the folder named
by `X5_SAMPLES` and skip without it; the repository contains no footage. On macOS crate obs's `layout` test, which
checks the plugin's FFI against libobs's headers, needs `X5_OBS_SRC`: the `libobs` directory of obs-studio 33.0.3's
source (OBS.app ships no headers; they are all it reads, so a shallow clone of tag 33.0.3 will do); without it the test
prints a note and passes.

## macOS

There is no macOS download yet: build it from source as above (the Linux packages aside), on Apple silicon with Xcode
and its Metal Toolchain (`xcodebuild -downloadComponent MetalToolchain`, once). Then build Syphon.framework, which
the Syphon output needs (from source, at a pinned commit, into `target/syphon`; `cargo run` and the tests load it from
there, and the Syphon tests fail without it), and the OBS plugin:

```bash
packaging/macos/syphon.sh
```

```bash
packaging/macos/obs-plugin.sh --sign -
```

`obs-plugin.sh` builds crate obs for release (arm64, macOS 13 as OBS 33 needs, in `target/obs-plugin/build`) and lays
out `target/obs-plugin/x5desk-obs.plugin` (`--out <dir>` puts it elsewhere): the binary, its Info.plist
(`packaging/macos/obs-plugin.plist`; its CFBundleVersion is the build's UTC time, so X5Desk tells a new build from the
copy in OBS), the GPL text, the commit it was built from and the notices of the crates compiled into it. It checks the
binary (arm64 only, system libraries only, every libobs symbol it imports present in `/Applications/OBS.app`'s libobs
(or `X5_OBS_APP_DIR`'s; without an OBS.app only a note), no build paths, a notice for every crate) and signs the bundle
with the hardened runtime: `--sign -` ad hoc, which a development build's Install in OBS copies as it is; without
`--sign` with `signing-identity` in `crates/app/Cargo.toml`, the maintainer's Developer ID, which needs the login
keychain. `--install` copies it into `~/Library/Application Support/obs-studio/plugins/` itself (with OBS closed; start
OBS again).

`cargo packager --release` (`cargo install cargo-packager --locked`) runs both scripts too, then makes
`target/release/X5Desk.app` with the framework and the plugin inside, and a disk image. It signs them with
`signing-identity`: put your own there, one with a Team ID (Apple Development or Developer ID Application). The plugin
goes into Contents/Resources (cargo-packager 0.11.8 fills no Contents/PlugIns), and the packager signs it again, as a
bundle, with the app's identity, the hardened runtime and a timestamp: that signature ships. An ad hoc identity (`-`)
packages too, but the app, signed with the hardened runtime, then refuses the ad hoc framework, and the Syphon card
shows the load error.

A build that ships is packaged from a clean, pushed commit: the plugin's `SOURCE` file names the commit for the GPL
source offer, and `obs-plugin.sh` only marks a dirty tree `-dirty`. To notarize it, it must be signed with a Developer
ID Application identity (Apple Development code comes back Invalid); give notarytool a keychain profile once (it asks
for an app-specific password and keeps it in the keychain; the Team ID is the one in `signing-identity`):

```bash
xcrun notarytool store-credentials <profile> --apple-id <Apple ID> --team-id <Team ID>
```

Then send the disk image, which covers the app, the framework and the plugin in it, and staple the ticket to the disk
image and to the app (should the submission come back Invalid, `xcrun notarytool log <submission id>
--keychain-profile <profile>` says why):

```bash
xcrun notarytool submit target/release/X5Desk_<version>_aarch64.dmg --keychain-profile <profile> --wait
```

```bash
xcrun stapler staple target/release/X5Desk_<version>_aarch64.dmg
```

```bash
xcrun stapler staple target/release/X5Desk.app
```

`spctl -a -vv target/release/X5Desk.app` and `spctl -a -vv -t open --context context:primary-signature
target/release/X5Desk_<version>_aarch64.dmg` then say "source=Notarized Developer ID" (a plain `spctl -a` rejects any
disk image as not an app). The app inside the disk image carries no ticket of its own (`syspolicy_check distribution`
says so); spctl accepts it all the same, by its code's hash. No notarized copy has been launched yet, from Finder or
otherwise, online or offline. With `APPLE_KEYCHAIN_PROFILE=<profile>` in the environment (or the Apple credentials
listed in `crates/app/Cargo.toml`'s comment), `cargo packager --release` notarizes and staples the app itself before
it makes the disk image, which it signs but doesn't notarize, so the image's app would carry its own ticket; that is
untried, and the disk image still needs the steps above.

**Connect over Wi-Fi** in the Camera place finds the X5 over Bluetooth, joins its own Wi-Fi network and starts the live
preview. macOS asks for three permissions the first time: Bluetooth, the local network and your location. It tells only
apps with the location permission the names of Wi-Fi networks; X5Desk doesn't read your location. Without it, go step
by step under **Bluetooth and Wi-Fi** at the side and join the camera's network in the Wi-Fi menu yourself.

OBS gets X5Desk's picture through our plugin, as on Linux, in OBS 33 or later (its Apple silicon build) on both of its
renderers, OpenGL and Metal. On the Stream place the **OBS source** card says whether OBS has the plugin X5Desk
carries; **Install in OBS** (**Update in OBS** when OBS has another build) copies it into OBS's plugin folder, and OBS
loads it at its next start: restart OBS if it was running. Switch the card on and Go live; in OBS add **X5 Camera
(X5Desk)** and pick `360` (the 3840 × 1920 equirect) or `view` (the 1920 × 1080 view) in its properties. Frames reach
OBS as IOSurfaces without a copy, with the Player's sound in sync; the background behind a followed person set to
Transparent needs nothing checked in OBS. For heavy OBS scenes keep OBS on its OpenGL renderer: there the plugin hands
a replaced frame back to X5Desk once OBS's GPU is done with it, while on Metal nothing tells it when, so it hands it
back two OBS frames later, and a scene that keeps OBS's GPU further behind may then show a frame X5Desk is already
drawing over. A scene that heavy (30 sharpened 4K items on an M4) also slows the source itself to about 8 to 11 fps
on OpenGL, while OBS keeps its own rate.

Syphon is the other way, for OBS's Syphon Client source and other Syphon apps; it is off by default. On the Stream place
switch on **Syphon** and Go live; in OBS add a **Syphon Client** source and pick `[X5Desk] view` or `[X5Desk] 360`.
Frames stay on the GPU; each renders while a Syphon client on it exists, shown or hidden, and Stop clears it in OBS. The
servers stay while the card is on, so OBS keeps them across Stop and Go live; switching the card off or quitting X5Desk
retires them. Set X5Desk's frame rate to OBS's. With the background behind a followed person set to Transparent, check
**Allow Transparency** on the Syphon Client source. Syphon works only on OBS's default OpenGL renderer: OBS 33's Metal
renderer shows a Syphon source as a single color. Sound doesn't go through Syphon: the OBS source carries it (with
Syphon alone, add a **macOS Audio Capture** source in OBS with Application X5Desk; OBS needs the Screen Recording
permission, and X5Desk must play the sound).

The plugin's end-to-end test (`crates/obs/tests/e2e.rs`) runs OBS.app with the plugin, once per renderer, and drives
it over obs-websocket: a test sender's sources compared pixel for pixel, straight alpha, a restart of the sender, the
sound, and X5Desk itself serving OBS (`app`). It runs only with `X5_OBS` set, `app` on any X5Desk binary (here a debug
build):

```bash
cargo build -p app
```

```bash
X5_OBS=<scratch>/obs X5_OBS_APP=<scratch>/obs-app X5_APP=$PWD/target/debug/x5desk X5_SAMPLES=<samples> cargo test -p obs --test e2e -- --test-threads=1
```

- `X5_OBS`: a fresh dir the test owns (it deletes only trees it marked as its own). OBS runs on a throwaway home in it
  (`HOME`, `CFFIXED_USER_HOME` and `TMPDIR` there), never on your settings; the dir may not be your home, above it, or
  in its Library or Movies.
- `X5_OBS_APP` (another fresh dir), `X5_APP` (an absolute path) and `X5_SAMPLES` (a folder with `v635.insv`) are for
  `app`. With `X5_OBS` set a missing one fails the test; `X5_OBS_NO_APP=1` skips `app`, saying the app-to-OBS path was
  not checked.
- `X5_OBS_RENDERER`: `OpenGL`, `Metal` or `both` (the default).
- `X5_OBS_BUNDLE`: a bundle to install as it is, such as the script's, instead of one made from the test build. The
  shipped pieces: `X5_OBS_BUNDLE=$PWD/target/release/X5Desk.app/Contents/Resources/x5desk-obs.plugin` with
  `X5_APP=$PWD/target/release/X5Desk.app/Contents/MacOS/x5desk`.
- `X5_OBS_LOAD`: the scene items of the load phases at the end of `obs` on OpenGL, rising (default `12,30`); the
  heaviest must put OBS's GPU behind. The test sets `X5_OBS_PROBE=1` in OBS's environment: on OpenGL a debug build of
  the plugin then checks that it handed no frame back before OBS's GPU was done with it (a release bundle has no such
  probe).

OBS starts only from a GUI login and while no other OBS runs: quit yours first. Before each start the test notes your
own OBS files (settings, preferences, saved state, caches) and fails if they changed; once per run it copies them, if
there are any, to `<X5_OBS>.user-obs-backup-<pid>`. The test's OBS runs in a process group of its own, which a
terminal's Ctrl-C doesn't reach: the test passes a Ctrl-C (or SIGTERM) on to it, so that OBS quits too.

## Windows

Windows is experimental and has no download yet: build it from source as above (the Linux packages aside), with Rust's
MSVC toolchain, which needs Visual Studio's Build Tools and the Windows SDK. The camera works over Wi-Fi without a
driver, or over USB once Windows' WinUSB driver is bound to it.

### OBS

This part has not run on Windows yet. `cargo build --release --locked -p obs` makes `target\release\x5desk_obs.dll`,
which a X5Desk built beside it finds; a X5Desk shipped to others carries it as `x5desk-obs.dll` beside `x5desk.exe`. On
the Stream place the **OBS source** card says whether OBS has that build; **Install in OBS** copies it to
`C:\ProgramData\obs-studio\plugins\x5desk-obs\bin\64bit\x5desk-obs.dll`, where OBS (32 or later, 64-bit) looks for
every user's plugins. That needs no administrator rights, unless an administrator or another user put a copy there
before. A portable OBS looks only in its own folder: copy the DLL into its `obs-plugins\64bit` as `x5desk-obs.dll`.
Restart OBS, switch the card on and Go live; in OBS add **X5 Camera (X5Desk)** and pick `360` or `view`.

Frames reach OBS as shared Direct3D 11 textures without a copy through the CPU, with the Player's sound. OBS has to draw
with Direct3D 11 (its default) on the GPU X5Desk runs on: with two GPUs, give both programs the same one in Windows'
Settings › System › Display › Graphics, or start X5Desk with `--gpu`. Otherwise the source stays empty and its
properties and OBS's log say why.

### The camera over Wi-Fi

Over the camera's own Wi-Fi network X5Desk needs no driver. On Linux and macOS **Connect over Wi-Fi** in the Camera place
does all of it; on Windows you join the network yourself:

1. In the Camera place, under **Bluetooth and Wi-Fi** (it shows by itself while no camera is connected), connect and pair
   the camera under **Bluetooth**; allow the computer on the camera's screen when it asks.
2. Press **Read access point**: it switches the camera's Wi-Fi on and shows the network's name and password.
3. Join that network in Windows' Wi-Fi settings, then press **Connect on the camera's network**. Without another
   connection, such as Ethernet, the computer is offline meanwhile.

Bluetooth has not been tried on Windows yet, and waking the camera over Bluetooth isn't there.

### The camera over USB, with Zadig

Over USB, X5Desk talks to the camera's app mode through Windows' own WinUSB driver, which Windows doesn't bind to the
camera by itself. [Zadig](https://zadig.akeo.ie) binds it, once, with administrator rights:

1. Plug the camera in and choose **Android App** on its USB menu.
2. In Zadig, choose **Options › List All Devices** and pick the camera: USB ID `2E1A` `0002` (if it is listed per
   interface, Interface 0).
3. Pick **WinUSB** as the driver and press **Install Driver** (**Replace Driver** if Windows shows another one there).

In app mode the camera waits only about 15 seconds for a program to connect, then goes back to its disk mode: if it
drops out of Zadig's list, choose **Android App** on the camera again. Zadig makes a driver package for that USB ID,
signs it with a certificate it creates and trusts on this computer only, and installs it; the driver doing the work is
Windows' own WinUSB. To undo it, uninstall the camera in Device Manager (while it is in app mode) with the option to
remove its driver ticked.

## X6 USB status (experimental)

The window doesn't connect to an Insta360 X6 yet. To read an X6's status over USB, run `x5desk --x6-status --watch`
before choosing Control with Android on the camera. The first X6 found is identified by its USB product name and the
model and firmware it reports. The command prints one JSON object per successful reading to stdout: model, firmware,
battery, storage and capture state. Battery and storage are null when the camera leaves them out. The capture state is
the camera's raw value (0 is idle), and the unit of its elapsed time depends on the shooting mode. The command changes
no settings, doesn't set the clock or start a capture, and needs no window or GPU.

Watch mode reconnects after transient disconnects and reports errors on stderr. Stop it with Ctrl-C before starting
another camera client. Without `--watch` it reads once and closes. Exit codes are 0 for success, 1 for camera errors and
2 for invalid arguments.

## Contributors

Thanks to everyone who has helped build x5desk:

- [Joey Babcock](https://github.com/joeybab3) started the Windows port ([#2](https://github.com/anlumo/X5Desk/pull/2)).

## License

X5Desk is licensed under the [PolyForm Noncommercial License 1.0.0](LICENSE): you may use, change and share it for any
non-commercial purpose. The OBS source plugin (`crates/obs`) is the exception: it is licensed under the
GPL, version 2 or later, and the files it shares with the app (`crates/live/src/obs.rs` with its transports
`obs_unix.rs` and `obs_mach.rs`, the frame protocol between them) and those that build the macOS plugin
(`packaging/macos/obs-plugin.sh` and `obs-plugin.plist`) are available under either license. The macOS bundle,
`x5desk-obs.plugin`, carries in its Contents/Resources the GPL's text (`LICENSE`), `SOURCE` (this repository and the
commit it was built from, whose source is the plugin's), `THIRD-PARTY.txt` (the notices of libc and mach2, and of
addr2line and object, which Rust's standard library compiles in) and `RUST-STD-COPYRIGHT.html` (rustc's notice for the
standard library); X5Desk's About page shows its license text too.

That covers what you do with the app, not only its code: making videos for a commercial purpose with X5Desk (paid
work, footage for sale, a monetized channel) is a commercial use and not permitted. The license makes no claim on what
you export: a video made for a non-commercial purpose is yours without conditions.

Required Notice: Copyright 2026 Andreas Monitzer (https://github.com/anlumo/X5Desk)

It is non-commercial because of what it bundles. The neural networks compiled into the app are published under
permissive licenses, but several were trained on datasets whose terms allow non-commercial use only, and one on data
that states no license at all:

| Model | Used for | License of the weights | Training data to know about |
|---|---|---|---|
| RAFT-small (torchvision) | seam alignment | BSD-3-Clause | FlyingChairs, FlyingThings3D: research only |
| YOLOX-nano (Megvii) | detecting subjects | Apache-2.0 | COCO 2017 |
| VitTrack (OpenCV zoo) | tracking a subject | Apache-2.0 | includes GOT-10k: CC BY-NC-SA 4.0 |
| YuNet (OpenCV zoo) | face detection for the blur | MIT | WIDER FACE: non-commercial |
| YOLOX-nano license plates (this project's fine-tune) | plate detection for the blur | Apache-2.0 (YOLOX) | open datasets, own footage, and one dataset without a stated license |
| PP-HumanSeg (PaddleSeg) | person segmentation for Freeze Trail, Echo Trail and the background behind a followed person | Apache-2.0 | a Baidu dataset |
| EfficientViT-seg B1 (MIT HAN Lab) | sky segmentation for New Sky | Apache-2.0 | ADE20K, ImageNet: non-commercial research and education |
| TinyCLIP ViT-39M/16 (Microsoft) | library search | MIT | YFCC-15M (partly non-commercial), distilled from a LAION-2B model |
| RNNoise (Xiph.Org) | voice denoise | BSD-3-Clause | public datasets |

The app's About page shows each model's source, license text and training data in full; the `models/README` files in
`crates/track`, `crates/stitch`, `crates/effects` and `crates/media` record where every file came from and how it was
converted. No Insta360 model is used.

The interface's fonts, Inter (4.001) and JetBrains Mono (2.304), are compiled into the app unmodified; both are
licensed under the SIL Open Font License 1.1. The About page and the release archive (`licenses/fonts`) carry their
license texts; `crates/app/fonts/README` records where they came from.

On macOS, X5Desk.app carries Syphon.framework for the Syphon output, built unmodified from
[Syphon-Framework](https://github.com/Syphon/Syphon-Framework) at commit f476167 by `packaging/macos/syphon.sh`. It is
under a BSD license (3-clause; its Metal files 2-clause), whose text the About page shows
(`crates/live/LICENSE-syphon`).

The Rust crates the app is built from are under permissive licenses (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0),
a few under MPL-2.0 (Symphonia and three small crates, used unmodified from crates.io). The release archive carries
their license texts in `licenses/crates`, with an index of every crate, its license and its source.

X5Desk contains its own AAC encoder and reads and writes H.264 and H.265 streams through the GPU. These formats are
covered by patents in some countries; the license above grants no rights to third parties' patents.

## Why releasing this app is legitimate

X5Desk is an independent program that works with a camera its user owns. This is how the author understands the legal
position; it is not legal advice.

- **It is its own work.** All code in this repository was written for this project. The repository contains no
  Insta360 source code, binaries, firmware, AI models, artwork, LUTs or footage, and the app uses neither Insta360's
  SDK nor its accounts or servers. Stitching, stabilization, tracking and the effects are implemented here, with the
  open models listed above.
- **What it shares with the camera is an interface.** To talk to the camera and to read its files, a program has to use
  the message layouts the camera expects over USB, Wi-Fi and Bluetooth (`crates/proto/proto`) and the layout of the
  metadata in its recordings. That is interface information, written down here under names of this project's own, and it
  is included only as far as working with the camera requires. Copyright protects the code of a program, not the
  protocols and file formats it uses: in the EU, Directive 2009/24/EC excludes the ideas and principles behind a
  program's interfaces from protection (Article 1(2)), and the Court of Justice held that a program's functionality and
  its data file formats are not protected expression (SAS Institute v World Programming, C-406/10). US law draws the
  same line (17 U.S.C. § 102(b)).
- **Interoperability is a recognized purpose.** The same Directive treats making an independently created program work
  with other programs as a legitimate aim (recitals 10 and 15, Article 6), and contract terms cannot rule out what it
  allows for that aim (Article 8). In the US, 17 U.S.C. § 1201(f) and the case law on interoperability (Sega v.
  Accolade, Sony v. Connectix) recognize the same aim.
- **Nothing is circumvented.** The camera's recordings are ordinary MP4 and JPEG files with unencrypted metadata, and
  its protocol is not encrypted. X5Desk breaks no encryption, copy protection or license check and does not touch the
  camera's firmware. It connects the way the camera offers: over USB once its owner picks the mode on the camera's
  menu, over Wi-Fi once the owner allows the computer on the camera's screen.
- **The names say what it is compatible with.** "Insta360" and "X5" identify the camera; nothing suggests that the
  app comes from or is approved by Insta360.

What this means for you: use X5Desk with your own camera and for non-commercial purposes, and expect no warranty.
It is not the vendor's software, so it can behave differently from the official app and may stop working with a
firmware update.

If you hold rights in something here and see a problem, please open an issue.

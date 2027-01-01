# X5Desk

Desktop app for the Insta360 X5: player, camera control, live output, export. Linux (Wayland, RADV) first; macOS (Metal, VideoToolbox) as well.
The plan with decisions, measurements and milestones (`PLAN.md`, cited by milestone and section) is not part of this
repository. The camera's messages are `crates/proto/proto`; the protocol and the file formats are described where the
code uses them.

## Rules

- No FFmpeg. Video goes through Vulkan Video (Linux) or VideoToolbox (macOS) on the one shared device.
- No Insta360 data in this repo unless the code needs it to run (the `.proto` files the app uses). Lens calibration
  comes from each file's trailer, never from the repo. Seam flow uses RAFT (open model), no Insta360 models.
- The UI thread never paces playback. Media threads decode ahead of the audio clock.
- Tests that need sample footage read the directory in `X5_SAMPLES` (`v635.insv`, `v606.insv`, `v627.insv`, `v635.lrv`)
  and return early with a note when it is unset. The app's `faces`, `plates` and `timeline_faces` (and `ai`'s
  `track_v606` and `auto_v635`) check what those clips show; its blur parity tests (`privacy_parity`,
  `agent_grab_parity`, `privacy_level`) compare two passes, so any X5 recording will do (`v635.insv`, else the first
  `.insv`; `X5_PLATES_AT`, `X5_BLUR_AT`: a time with vehicles, with a face or plate). `track`'s `tests/footage.rs`
  `subject` with `X5_REF` (a reference track checked by eye) asserts the box on the subject itself on half the frames,
  without it just a box. `track`'s `tests/footage.rs` `plates` checks the plate pass against plates labelled by eye
  (`<clip>_plates.txt` in `X5_FIXTURES`, never in git) and skips each clip without them; `X5_STAB=off` measures it and
  `plates_rides` in the frame of an export with stabilisation off. Track test results depend on the kernels burn's
  autotune picks (other kernels round VitTrack's confidence across its thresholds differently): a cold cubecl slot (App,
  burn's cache) tunes them under whatever else runs on the GPU. `media`'s `aac_matches_ffmpeg` also takes `v001.insv`
  (2-channel) and the 360°-audio clips `v718.insv`, `v718.lrv` and `v722.insv` (4-channel); `insv::tests::audio_mode`
  checks their trailers' audio mode #61 (10 in the 360°-audio clips, 9 in `v001.insv`), and
  `foa::tests::stereo_of_foa_is_w` plays the three as W on both sides, and `export`'s `quad_mixed` exports `v718.insv`;
  each skips a file that is missing.
- `track`'s and `stab`'s `tests/footage.rs` decode the lens streams with the ffmpeg CLI on the adapter the test runs
  on, through a hardware decoder whose frames are the software decoder's, so their results don't depend on the decode
  (`hwaccel`): NVDEC through CUDA on NVIDIA (its Vulkan Video decode now and then leaves a picture unfinished and still
  signals it done, which FFmpeg's doesn't catch), Vulkan Video on that device by name elsewhere, VideoToolbox on macOS;
  the software decoder, with a note, where ffmpeg can't open it.
- Tests on numbered clips (`clip::tests::numbered`, made with the ffmpeg CLI: the B-frame, open-GOP and 10-bit tests of
  the app's `clip.rs`, movie's B-frame test) skip with a note when ffmpeg is missing or cannot make the clip (an encoder
  or filter it lacks, drawtext without fontconfig). Where ffmpeg has no drawtext (Homebrew's) the clip carries its
  number in binary only, all the tests read.
- Music tests skip their Vorbis cases with a note where ffmpeg has no libvorbis (Homebrew's); the editor's `count`
  makes its Ogg with FFmpeg's own Vorbis encoder there.
- `link`'s `holes_fs` checks that a download on FAT or exFAT runs one connection in a dir on one named by
  `X5_NOHOLES` (on macOS a mounted `hdiutil create -fs ExFAT` image will do), without it only the temp dir's four.
- `media::part`'s `finish_cases` runs in a dir named by `X5_FAT_DIR` too (on FAT or exFAT, where macOS renumbers a
  file as it is written; such an image will do), and mcp's `tests/render.rs` `fat_refused` only there.
- On macOS the Syphon tests (crate live's `syphon`, the app's `syphon`, `syphon_bg` and `tests/syphon.rs`) need
  `target/syphon/Syphon.framework` (`packaging/macos/syphon.sh`) and fail without it, naming the script: never a skip.
- On macOS no test serves the OBS source's default Mach name `io.github.anlumo.x5desk.obs`: Mach names are per login
  session (`gui/<uid>`), not per HOME, so a scratch home keeps no test from the user's X5Desk or OBS. Tests serve
  `io.github.anlumo.x5desk.test.<what>.<pid>`; a hook run serves `io.github.anlumo.x5desk.test.hook.<pid>` unless
  `obsaddr=` names another (`live::obs_sock`).
- The OBS e2e (crate obs's `tests/e2e.rs`) starts OBS only with `X5_OBS`. On macOS OBS.app runs on a throwaway home in
  it (`HOME`, `CFFIXED_USER_HOME`, `TMPDIR`), never on the user's settings, only while no other OBS runs (the user's
  own closed) and from a GUI login; it fails if the user's OBS files changed (OBS plugin, macOS below).
- Tests that make paths in `$XDG_RUNTIME_DIR` name them `<name>-<pid>` and remove them through a drop guard, also
  when they fail. The test hook's burn cache is the exception: `x5desk-cubecl/<vendor>-<device>/<n>`, shared by
  every hook run on purpose, one process to a slot (`flock`), kept.
- Concurrent test runs share `X5_FIXTURES`, `X5_OUT` and the temp dir: stitch, fx, the player's proxy and live's
  `tests/rtmp.rs` write a fixture cached under a fixed name under a name of the process (and thread) and rename it into
  place whole, and live's `tests/rtmp.rs` names what its listeners receive `<pid>-<name>`; other fixed-name caches
  (stab's `.tracks`) are still written in place. Within one process, tests name their dirs apart: a
  `clip::tests::Tmp` (`x5desk-<name>-<pid>`) is removed whole when it drops, also under another test using that dir.
- The RTMP tests' `ffmpeg -listen` listeners (app `live.rs`, live `tests/rtmp.rs`) and `pw_gst`'s gst-launch are
  each held in a `Kid` drop guard, which kills and reaps the process also when the test fails; the listeners' `Kid`
  removes the file it received too, and gst-launch's output has a `Run` guard. `Kid` spawns with `PR_SET_PDEATHSIG`
  (SIGKILL), so a test process that is killed or aborts leaves none running. The signal follows the spawning thread:
  the test's own thread spawns and owns the child. Both take a listener's port from `bind(0)` (`serve`; a reconnect
  test's second listener takes the first one's again), trust the listener only once a listening socket on that port is
  one of ffmpeg's own fds (its inode among `/proc/<pid>/fd`), and move to another port, 5 in all, if ffmpeg exits first.

## Crates

| Crate | Content |
|---|---|
| `video` | `Gpu` (one Vulkan device via wgpu-hal with decode and encode queues; macOS: the Metal device; `Gpu::trim`: an idle host's parked decoder memory freed, macOS the texture cache flushed; on the adapter `PICK` names, `--gpu`'s, matched by `pick`, else wgpu's high-performance one; `Gpu::first`: that adapter, else (no `--gpu`) the next in wgpu's rank whose device opens and passes the caller's check, `passed_over` saying why the ones before failed; `FAIL`: the test hook's failed first adapter; `gpus`: `--gpu list`'s text), H.265 / H.264 parsers, Vulkan Video (macOS: VideoToolbox, `mac/`) decode and encode, NV12 / P010 pictures for wgpu (`Ring::planes`); `Decoder::failed`, the pictures concealed (macOS) or a driver left unfinished despite redos (Linux), `Decoder::redone`, the redos, both summed over the device's decoders in `Gpu::checks` (Linux); `check`, a host's GPU self-test: an exact decode of hand-made H.264 High I_PCM pictures (`pcm`), the X5's H.265 at its size from the driver's caps without a session (`h265`), the decode and encode caps per profile, H.265 Main, Main 10, H.264 High (`caps`), one 640 × 360 picture through an encoder (`encode`), and its test streams (`sets`, `flat`, `skip`, `broken`; the bit writer gains `se`, `align`) |
| `media` | MP4 demux and mux (`sv3d` / `st3d`; `Mux::new` writes into a file made elsewhere, emptied first, `Mux::finish_with` asks a stop before each 4 MiB chunk of the faststart shift, `Mp4::from_file` reads an open file), output files beside their name (`part`: `<p>.part` made `O_CREAT\|O_EXCL`, never through a link, read + write, 0o666 under the umask, known by its identity from then on, `Id`: dev, inode, birth time, inode and birth alone when dev differs, Windows the volume serial and file index; `publish` never replaces: Linux `renameat2(RENAME_NOREPLACE)`, macOS `renamex_np(RENAME_EXCL)`, Windows `MoveFileExW` without replacing, where the file system lacks it a hard link and an unlink, without hard links a look and a rename, said once per volume; `settle`, the one cleanup by identity: dst, then the `.part`, then dst again; `finish`, a job's end: the stop checked last, the `.part` still the open file as it is now, the publish, every error removing it only if it is that file; `free`: nothing at a name or its `.part`, a dangling link included; `avail`: free space and volume; `fat`: FAT or exFAT, whose inode numbers may change across mounts, on macOS as a file is written), an RGBA area downscaler (`scale`: an agent's still preview), `.insv` / `.insp` trailer (calibration, gyro, exposure, highlight marks, the audio mode #61: 10 for 360° audio), AAC decode (symphonia; `audio::Aac` takes AAC-LC of channel configurations 1–7, by a track (`Aac::of`) or an ASC alone (`Aac::new`: the live outputs): 1 and 2 on symphonia's decoder alone, 3–7 through `aacsplit`, which parses each access unit's elements (SCE, CPE, LFE, matched to the configuration by position and channel count, an LFE for an SCE alike; FIL and DSE skipped, a PCE or CCE refused) and decodes each on a stock decoder of one or two channels, the planes in ffmpeg's order: for configuration 4, the X5's 360° audio, CPE.L (W), CPE.R, SCE 0, SCE 1; every consumer builds its decoder with these two (the player, music import, the editor's preview and waveforms, the export's mixdown, Auto edit's loudness, the live outputs) and hears it through `Aac::stereo`; under M/S on every band, ms_mask_present 2, intensity bands keep their sign, as ISO/IEC 14496-3 has it and FAAD2 and FDK AAC decode it, where FFmpeg's decoder inverts them all: FFmpeg's encoder writes that mode with intensity bands in stereo under `-aac_ms 1`, never above three channels), what a track's channels are (`foa`: `Layout`, from the AAC channel configuration and the track's `SA3D` box, `mp4::Track::sa3d`, kept out of the codec: mono, stereo, loudspeakers, first-order ambisonics: the X5's 360° audio, configuration 4, W first, its dipoles' convention unconfirmed (`foa::X5`), or first-order AmbiX in configuration 4 by its `SA3D` box (`foa::AMBIX`), any other box W alone on more than two channels, from the channel its map gives W; a box on one or two channels, or a malformed one, ignored; `Foa` layouts compare by which static, not by value; `foa::kind` says it in a word, `foa::check` logs once per file a trailer's audio mode that the track does not bear out), any track on two channels (`Aac::stereo`: one channel on both sides, stereo as decoded, loudspeakers by ITU-R BS.775, `foa::bs775`, as music import mixes them, first-order ambisonics as W on both sides, by the static's `w`, 1.0 for the X5 until it is measured; a layout set by hand that does not fit the channels: the first two; `Aac::decode` keeps the planes) and AAC-LC encode (`aacenc`), editor mixer with ducking and limiter (`mix`), music import (`music`) and its beats (`beat`: spectral-flux onset envelope, tempo, Ellis's dynamic-programming beat tracker, no model), resampler, RNNoise denoise, wind filter (`wind`: a low cut and gust bands taken down to their floor, STFT 1920 / 480, both sides with one gain, `DELAY` 1440, subtracting what it removes), audio output and master clock (cpal; `audio::Player::open_on` plays on a picked device, `audio::device(id)` resolves the settings' device id by exact match: it lists the devices, so resolve when the choice changes, never per open; macOS: the app's settings look a gone or missing picked device up again on the opening thread), `audio::Conv` to a stream's format (`Conv::on`: macOS the device's own rate and up to 2 channels, else the source's; the clock counts source frames), MJPEG decode, baseline JPEG encode (`jpeg`), UVC capture of the X5's Webcam Mode. Feature `synth`: AAC tracks of tones for the tests of the crates above (`synth::aac`, `m4a`), 360° audio joined from the encoder's mono and stereo ones |
| `proto` | Protobuf messages for the camera (prost, compiled with protox from `proto/`), package `cam`, only what X5Desk sends or reads: `session` (authorization, phone, errors), `settings` (`Settings` by `Setting` number, `ReadSettings` / `WriteSettings`), `params` (per-mode `Params` by `Param` number under a `Profile`, `ReadParams` / `WriteParams`; enum values spell the `/CONF` strings), `capture` (`TakePhoto`, `StartRecording`, `StartLapse`, `Mark`, `StartPreview`, `CaptureState`), `files` (`ListFiles`, `ListEntries`, `Metadata`, `ReadExtra`, favourites), `notes` (notifications) |
| `link` | Camera link: packet framing, session, requests, notifications, HTTP tunnel with several connections, downloads (each connection writes its range at its offset of `<dst>.part`; on FAT and exFAT, which hold no holes and zero-fill up to an out-of-order write, one connection writes in order; Windows marks the file sparse first); USB (nusb), Wi-Fi (TCP); BLE lives in `ble`. The I/O thread (`io`) frames packets only through `framing::Framing`, which the link picks (`Link::framing`): the X5's packets after a sync marker, a request in fragments, or UCD2 envelopes (`ucd2`: the X6 over USB; no sync marker, a CRC, one host counter for every packet that skips 0, request ids from a random start); the USB tunnel's packets (`Link::http_*`) are still the X5's alone. Connections start as `link::Opening` (dropping it cancels the sync); `Error::Silent` after 30 s without a sync answer; a session that ends on a transport error, or whose close of a connection fails, sends nothing more (no closes, no last request): a camera that stopped taking data is lost after the one packet's timeout (5 s over USB) instead of one more per open connection; `Camera::set_time` sends its two WRITE_SETTINGS at once and returns both pending answers; `scan` / `watch` report `Plug::Disk` for an Insta360 product string under vendor 070a (the X5 in U-disk mode, or the first seconds of app mode) and `Plug::X6` for an X6 in app mode (`2e1a:0002` with the product string `Insta360 X6`), which the camera worker never connects: `x6::Session` (`x5desk --x6-status`) reads its status, read-only; feature `sim`: a simulated camera (a handler status 0 leaves the request unanswered; `Sim::stall`: it answers nothing more and each packet out fails as a USB OUT transfer it does not take; `Sim::pause`: its file server sends nothing for a while) |
| `stitch` | Dual fisheye → equirect / perspective on the shared device from NV12 / P010 textures: template seam, RAFT flow, colour matching, stabilisation rotation; burn's attachment per device (`attach`) and its cache dir (`cache`: a slot of the process's own, else memory only) |
| `stab` | Stabilisation maths: trailer gyro / accelerometer → per-frame orientation, smoothing, horizon and direction lock, the forward view (`fwd`: the direction of travel from the feature motion the gyro leaves, its focus of expansion fitted per pair of frames; `Lock::Forward` follows it, smoothed, and keeps the horizon lock's heading, turned by the last offset, below walking pace), rolling-shutter terms |
| `fx` | Image effects on the shared device: colour adjustments (incl. brightness, brilliance), automatic colour and underwater correction, `.cube` LUTs and our own looks, defringe (purple / green / blue), clarity, overlays (watermark, stickers, text); non-local means for stills from video (`Nlm`: weights from luma patches, h from the frame's own noise, nothing filtered under a knee daylight footage stays below) |
| `edit` | Editor model: timeline, clips with a look and colour adjustments each (`fx::Params`: edit depends on fx), trim / split / speed / freeze, reframing keyframes and camera-movement presets, undo (a drag that ends where it started leaves no undo step and keeps the redo list), project files |
| `export` | Render jobs: decode → stitch → stabilise → effects → encode → mux, 360 and flat, queue; the forward view's analysis (`flow`: every 15th of a second stitched 1024 wide with the gyro's rotation out and its corners tracked by `stab::vis`; `travel`: the direction of travel per pair, kept for the process per file, which a job with `Lock::Forward` runs in its plan unless the player, an app export or auto edit ran it first); editor timelines (`Cut::Edit`: speed ramps, freeze frames, views, each clip's adjustments and look via `fx`, audio mixed with music, wind-filtered (`Edit::wind`) and RNNoise-denoised (`Edit::denoise`) after the time-stretch, in that order, and AAC-encoded in stereo, or copied for plain 1× cuts without denoise of clips with one or two channels, `copied`; more, the X5's 360° audio, are mixed); photo frame grabs (JPEG with GPano, their noise reduced first at `Enc::Jpeg`'s strength by `fx::Nlm` right after the stitch; the encoder is `media::jpeg`, also reachable as `export::jpeg`). `export::locks(gate, burn)` hands it the app's GATE / BURN; `Job::flat` keeps a flat 2:1 picture from a 360 hook untagged. Output: `<path>.part` made new at the job's start (`media::part::create`; one there fails it, "being written by another export") or reserved by the caller (`run_into`'s `Dest`), written through the open file, published only if nothing is at `path` and `stop` is still clear after the last write, every error removing it and only it (`media::part::finish`; the job's closures dropped first, one that panics as it drops failing the job). `Dest::strict`: the MP4's frame count or the still's JPEG decode and size checked before the publish, and a concealed picture (`Progress::concealed`, from `Decoder::failed`) fails the job (`CONCEALED`) unless `frozen_ok`. `stop` reaches the decode pass (its catch-up from the sync sample too), the renderer (a 100 ms `recv_timeout`: a stalled decode), the encoder's drain and the faststart shift. `Queue`: `with(name)` (queues on one device run side by side), `push_into` (a reserved `.part`; Err: the thread gone, the `.part` removed), a queued job's cancel final at once (its `.part` removed), a panic failing its job alone (`catch_unwind` per job), a device poll after each job (`lost`), `busy`, `alive`, `trim` (its RAFT model dropped), `forget`, `detach` (no join; `Drop` joins). `source` reads a recording as a job would, without the GPU (`Src`: rate, frames, length, each lens's codec, depth and size, IMU, AAC); `scoped` is public (a host's GPU work). `Job::pre`: what a job's frames need first (an agent's blur pass), run once on its render thread in an error scope of its own, after the plan and before RAFT loads, with the job's stop (looked at again after it); a hook it hands back runs on each frame before `Job::fx`. Feature `synth`: a synthetic X5 recording for the tests of this crate and those above it (`synth::insv`, `damaged`: both lenses as H.264 High tracks of `video::check`'s I_PCM pictures, an IDR every 30 frames, 29.97 fps, a V3 trailer with a synthetic calibration, no IMU, no audio; one grey per lens and GOP, or with `insv_as`'s `Look::Pattern` bands on lens 0 and squares on lens 1 that the colour fit keeps, so views at other aims differ; `insv_aac`: with a track of `media::synth`'s) |
| `track` | AI with open models (burn on the shared device; macOS: the face detector through Core ML, `coreml.rs`): subject tracker on the sphere with re-identification (LOMO colour and texture histograms with Fisher weights learnt per session, no model), detector, auto framing, face and licence plate privacy blur regions (plates: our fine-tune of YOLOX-nano, `models/README`, on square crops around the vehicles YOLOX finds at score 0.1 or more: `Ai::plates`, `plate_crops`; on a clip's searched frames also on half of a ring of 18 crops of 22° along the horizon, the halves alternating (`plate_ring`), which adds only plates no vehicle crop holds and none wider than 4.5°, linked into tracks of their own (`Hide::ring`); a photo's and a one-frame pass's plates without it; regions through the same `Hide` and `Blur` as faces; a region is upright along its `up`, Z where found, and `Region::turn` takes it into another frame), highlights → `edit::Timeline` (highlight marks first, each kept: `Scorer::marks`; `fit`: their cuts onto a music track's beats, within each one's scored span, a marked one's end at least 0.5 s past its last mark). Library search (`search`: TinyCLIP ViT-39M/16, MIT, `models/README`, both towers embedded with int8 weights; pictures cut from the equirect by the crop pass, which also takes equirect windows; CLIP's byte-level BPE in Rust from OpenAI's merges, no tokenizer crate). The tracker finds a lost subject again only within its reach (`Seen::prior`, `Seen::speed`: the speed, in its own heights a second, it needs to be a candidate since it was last seen for sure, its heading carried on for up to a second; beyond what it reaches setting off at a walk and speeding up by 3 heights/s² to a sprint's 3, it is someone else; within it, its similarity loses 0.1 × (speed / 1 height a second)²), and a person only with the pick's template's box on it (`vit::hit`: never on the detector's box alone); a person at least as like one `find` took and the tracker lost again before VitTrack was sure of them as like the subject (`vit::Tried`, the last 8; not added to the gallery, as the subject can be one) needs VitTrack 0.5, not 0.25 (`Tried::need`, also for whoever the tracker takes on its own after a gap). `Tracker::fps` is the clip's frame rate (30 until set) |
| `ble` | Camera BLE: scan, wake, pairing, Wi-Fi credentials (btleplug). The X5's wake-up brings up its radios and session, never its screen. Feature `sim`: `Ble::sim`, a simulated adapter and camera on the real session code ; macOS: `Error::Off` / `Error::Denied` and `Event::Adapter` (Bluetooth off, not allowed, back) |
| `live` | FLV and RTMP client, OBS frame protocol (Linux: Unix socket + DMA-BUF fds; macOS: Mach ports + IOSurfaces, `iosurf`; Windows: a named pipe + shared D3D11 textures, `d3d11`), DMA-BUF export, PipeWire camera node (both Linux only: elsewhere `stub.rs` keeps their API and refuses to start); macOS: Syphon servers for OBS's Syphon Client source (`syphon`: Syphon.framework opened at run time, macOS below) |
| `obs` | OBS source plugin (`cdylib`; macOS the bundle `x5desk-obs.plugin`, below; Windows `x5desk-obs.dll`) that imports our frames |
| `cam` | The app's camera code without its UI, so the app and a headless host run the same session code: the camera worker (`camera`: session, clock, album and thumbnails, download queue, commands, mounted cards; at its end a running download, a card import too, goes back to the queue stopped, `dl::Queue::quit`, one whose cancel it had yet to see paused, and kept so whatever ends its transfer; the queue file leaves out an entry its lines cannot hold: a line break in a URI or path, a tab in a URI, a path that is no UTF-8) and the capture worker (`capture`: mode, settings and shutter from `/CONF`; a command sent as `Cmd::Ask` gets its outcome, `capture::Out`, in the report after it under the caller's number, kept across sessions, refused unless the camera is as the caller checked it: mode, lens block, a sub-mode the protocol knows, `capture::Seen`; a start whose capture state cannot be read first, or that the camera answers with an error, sent or began nothing, `Out::No`, a failure after it went out may have begun, `Out::Failed`; `St::vals` names the mode whose values the last load read, and a setting is written, a photo taken, only with them, read once more first when a load failed; the 10 s status poll reads the capture state too, and loads again while a load failed, at most once a minute; a `/CONF` that did not parse is not fetched again in the session; a reload the session's close cuts short notes nothing), with `album` (an AEB shot's brackets one item: listing metadata group kind 4, one identify, one directory, in bracket order, the first bracket's key, metadata and thumbnail, `Item::brackets`; `Up::Album` says when its listing began), `dl`, `disk`, `conf`, `work` (a recording's files), `dirs` (config, cache and video folders; on Windows the profile's), `awake` (App Nap's `hold`; `keep`, for an agent's renders: an activity of its own that keeps idle system sleep off too; both nothing elsewhere), `mono`. The workers guard what any host sends: no delete while the camera records or captures (`Info::busy`, and the capture status read before the delete), a setting only to a value `/CONF` allows now (`St::allowed`), no mode or setting change while the camera captures (its capture state read first), no exposure write without the camera's exposure values (a default one would reset the program and shutter), no start of a recording or timelapse at 5 % battery or less unless charging (`camera::empty`), an explicit `Start` / `Stop` (the camera's capture state read first, nothing sent when it already is so); a connect sets the camera clock only when asked to (`Cmd::Connect { clock }`, the app's own always; its retries and its reconnects after a lost link, by the 2 s timer or the camera back on the bus, the same). The camera's listing leaves out files whose names are no safe file names (`album::safe`: a separator, `:`, `..`, a control character, a trailing dot or space, a Windows device name), in a note, so no host joins them to a folder. Outside Linux and macOS: no card found (a card source given still lists, its URIs `/`-separated); Windows: the IANA zone from its calendar (WinRT, `iana-time-zone`), the offsets, so the favourite timestamp and the local time, from its zone rules (`GetTimeZoneInformation`; the date from them by `camera::stamp`); no zone found: the camera clock never set (said once). `conf` also holds what ran on an X5 (360, fw v1.13.21): the settings `CHECKED`, the mode switches `SWITCHED`, the shutters `SHOT`; `conf::known`: sub-mode values the protocol knows (one it does not reads as VIDEO_NORMAL or PHOTO_SINGLE); `conf::show`: a value as people read it. Another host on the same workers (M4: an agents' host in the window) takes copies of every report (`camera::Cmd::Tee`, the current `Info` and the last album first; `capture::Cmd::Tee`, the next report first; one whose receiver went is dropped; a report is copied only to tees there are, the camera worker keeping its last album for a later one), runs its own download queue beside the app's (`camera::Cmd::Lane`: one camera transfer at a time across both, the app's queue first: the lane's end is collected before the app's turn, so a download of the app's waiting goes before the lane's next; the holds and the worker's end cover it; its finished files go to the tees only; let go of, its running download goes back to it stopped, its end waited for up to 2 s, the queue saved, then acked), asks deletes and favourite flags by number (`camera::Cmd::Ask`: no note, the outcome in `Up::Acted`, by URI: done, failed and why, left and why it stopped; a stopped delete's files answered in its last round count as done, not looked up again; one beside a lane refused when it starts if the app's queue has one of its files queued, running or paused), sees what of the app's own runs that a Disconnect would cut off (`Info::acting`: a connect of the app's, which sets the clock, from its opening until the clock sync is answered; Sync time; the app's delete), defers its plug-in connect while X5Desk's window takes the agents' endpoint over (`Tap::defer`, set before the worker hears the bus: a camera plugged in for the app meanwhile is connected once it is cleared, its clock set, as the plug would have, unless a connect of the window's was opening at the plug or began since: it stands for the plug's), says when its last connect's claim was another process's (`Info::held`, `link::Error::in_use`: nusb's busy claim, macOS `kIOReturnExclusiveAccess`, Linux `EBUSY`; a simulated camera's `ResourceBusy`; never retried), follows the session without reloading it (`capture::Cmd::Follow`, a no-op for the worker's session or an older one; `Cmd::Cam` always reloads) and reads the app's queue through `dl::Ro`. A delete runs in passes, one request each (batches of 200 URIs, an asked delete's beside a lane of 10, 150 ms apart, one by one after a refused batch; up to five rounds, each ending in a fresh listing, a pass of its own), the worker's commands, events, thumbnails and both queues handled between them (a relist the camera's notifications ask for waits for its end); camera changes sent meanwhile wait for its end; a Disconnect, the worker's end, a lost link, the camera's shutdown or a recording begun stops it after the pass running (the app's note: `delete: stopped after k of n files: why`, after the note of what stopped it, so the Camera pane shows it; a stop that ends the session refuses the camera changes still waiting, not connected, just before that note, which counts the app's, although they were sent before what stopped it); a delete's first request goes only after the commands already waiting, so a Disconnect sent while another delete ran stops one that waited behind it before it sends anything. Feature `sim`: a simulated X5 with a fake card for the tests above it, capture on request (`sim::capture`: a `/CONF` of tested and untested modes and settings, sub-modes as raw values, params per profile, photos (AEB in PHOTO_SINGLE's params: an `.insp` and a `.dng` a bracket, the answer naming the last) and clips added with their notifications; CAPTURE_STATUS answers the capture time since a start, `Card::cap_at`; each stopped capture's time kept, `Card::clips`). No egui, wgpu or video |
| `mcp` | X5Desk as an MCP server (rmcp 3.8, stdio framing; clients on 2025-11-25 and 2026-07-28). `host`: the headless host, cam's camera worker following USB but never connecting on its own or setting the camera clock, its capture worker kept on the same session (a thread of its own, recording every asked command's outcome by number; a report of the connection come or gone moves the state's session on at once, so a gone session's capture state is never read as the camera's, while that session's late reports still end a recording this host started), the download queue, the jobs and the render jobs (kept in `<config>/x5desk` for the next host, see Agents), cards watched, a pump thread turning the worker's reports into the state the tools wait on, a poller following this host's renders (their records, the watchdog, a suspect GPU's probe, the idle trim, idle sleep kept off); the camera is released after 5 min without a call (not while a call runs, a download runs or can start: a card import whose card went does not count, a delete runs, or the camera captures; renders don't hold it) and by `Host::shutdown`, which first cancels this host's renders (waited for up to `RENDERS`, 8 s, then settled by identity) and stops a recording this host started; a stopped download keeps its `.part`, which downloading the item again resumes, in a later host too. One `Host` per process, one rmcp service per connection over it (`Host::serve` on any reader and writer, narrowed by that client's own `--tiers` if any). `Host::attach` (M4, `Kind::Window`) runs a host over X5Desk's window's own camera and capture workers instead (Hosted by the window, below). `server`: the tools, a table by tier (`read`, `local`, `camera`, `delete`, `player`; `untested` has none, it widens `camera`) that `tools/list` and `tools/call` both filter by the enabled tiers, the GPU tools only with a backend (`server::listed`), the capture tools and the camera's file writes in `server::capture`, the GPU tools and the render jobs in `server::render`, the player tools in `server::player` (Player tools, below); results are JSON built field by field (never the access point's password or the Wi-Fi client id), thumbnails JPEG; a Wi-Fi connect goes only to a private or link-local address. `config`: the tiers in `<config>/x5desk/mcp` (0600; a host skips a tier name it does not know, a later X5Desk's, with a warning, as the window's Settings card does, which keeps the name in the line, `Watch::unknown`), `--tiers` only narrowing, re-read every 2 s, a change sent as `tools/list_changed` (2026-07-28: on `subscriptions/listen`); its writers (`enable`, `disable`, a host keeping its Wi-Fi id) take turns under an `flock` on `mcp.lock` (0600), each through a temp name of its own. `job`: downloads and renders followed by `<host id>-<n>` handles, of the host that made the job, numbered over both kinds (`Jobs::which`; downloads kept with the queue as a JSON object a line, so they work in later hosts; one that ended and is not kept, an ended host's or one this host pruned, says so); jobs of one item share a file's download while it waits or runs; one that stopped, failed, or finished and went is the job's alone that starts it again (the older jobs show it as it was then); a cancel stops only the job's own downloads that no other uncancelled job shares, and downloading an item again resumes its stopped files under their names, the finished ones kept. The jobs are locked before the queue. `paths`: writes only into `<videos>/x5desk/agent` (subfolders without `..`, `:` or control characters, made only where no link leads out of it: the part that exists is checked first; names in use, a dangling link too, or being written numbered alike per item, camera names checked again), reads only of X5 files under the canonicalised read roots (the agent folder, the app's `dest=` and `<videos>/x5desk` looked up at each use, cards, `--allow-dir`s), a path outside them answered alike whether it exists or not; on Windows paths shown without `\\?\`. `scrub`: every line written to a client and to the log with each secret, raw and JSON-escaped, masked (none under 4 bytes); a client's line stays JSON, only its strings and keys masked (a result's text, JSON in a string, as JSON too), numbers as they are, one that does not parse masked as bytes. `log`: `<cache>/x5desk/mcp.log`, a line per call, 1 MB then `.1`; the newest 20 calls' lines, scrubbed as written, kept in memory too (`Log::calls`). `sim`: `--sim`, cam's simulated X5 (an access-point password the host learns only from it, and a marker it knows from its start, both looked for by the scrub tests) and a fake card in temp dirs, or in one dir several processes share (`X5DESK_TEST=mcp-sim-dir=<dir>`, the window's `msim=<dir>`): one camera, a session holding `<dir>/usb.lock` (a connect while another holds it refused as a claim another process holds, "in use"), what it did a line each in `<dir>/camera.log` (`<pid> connected`, `<pid> in use`, `<pid> clock`, `<pid> get <uri> <range start>`) for the process tests, and one fake card (`sim::Opts::share`: what sessions change on it, files captured or deleted with their bytes, favourites, capture state and when its capture began, modes and settings, file numbers, the clock, kept in `<dir>/album.json` and `<dir>/album/`, read at each connect once the session holds `usb.lock` and written after each request that changed it, so only the session's holder writes; a file whose bytes do not read at a connect is said and left as it is, listed on and never removed by that process; what tests set on the card and what it counts stay each process's). `render`: the seam to the GPU, plain data (`Render`, `Run`, `Catalog`, `Plan`, `GpuInfo`, `Found`; `Backend`, which the app hands `mcp::main`: no GPU dependency here, no GPU tools without one). `player`: the seam to X5Desk's window's Viewer (`Player`, `St`, `Open`, `Look`, `Aim`, `Frame`, `Error`), which the window hands its host (`Attach::player`). `renders`: the render records in `mcp-renders`, their crash cleanup by identity. The process side (Agents, below): `cli` (`x5desk mcp …`, its `gpu-check` child), `out` (the stdout guard), `endpoint` (the per-user socket or pipe, the election, `take`: X5Desk's window taking it over), `front` (stdio's lines to the host of this process or another's, the handshake replayed and `tools/list_changed` after it, re-election, `--tiers` for its own client only, `x5desk/*` answered itself, its own host told of stdin's end first, `Host::closing`, the answers passed on after it; after its host yielded to the window with a GPU device held, the process started again, Takeover). `window` (unix): `Hosting`, X5Desk's window's takeover and hosting, its camera's connect, the split endpoint, and what the window's Activity, Camera place and Settings read of it (Agents, Takeover, The window hosts, What the window shows). `remote` (unix): `Remote`, the render backend of the window's host over its helper child `x5desk mcp render-worker`, whose request loop is `worker` (Agents, Render worker) |
| `child` | Child processes' hygiene: `stdio_only` (also the method `Only::stdio_only`) marks every descriptor above stdio close-on-exec between the fork and the exec (Linux `close_range(CLOSE_RANGE_CLOEXEC)`, else `fcntl` up to the highest open plus 1024), but for what the process inherited at its start (`inherit`: an AppImage runtime's keepalive pipe and mount dir, each kept while it is still the same file); not unix, nothing. Every child the app, mcp, export and live start goes through it (the window's: the render worker, `gpu-check`, `open` / `xdg-open` / `explorer`, `plutil`, `ditto`, `lsappinfo`, `pgrep`, the restart's exec; the tests' ffmpeg, ffprobe, `lsof`, `ps`, X5Desk), so a socket or pipe another thread makes just then (macOS marks std's close-on-exec only after `socket()` / `pipe()`) goes with none past its exec (`tests::other_thread`); the descriptors a pre-exec hook registered after it sets up are the hook's. mcp's `exec_again` marks its own (`cli::closing`); build scripts are left alone |
| `app` | egui (eframe 0.37) UI, binary `x5desk` (`x5desk mcp …` hands over to `mcp::main` first thing in `main`, the app's engine, `export::agent`, as its GPU backend; `_exit` after it while a GPU thread may be in the driver) |

## Shared device contract (`video::Gpu`)

- `Gpu::new()` opens the Vulkan adapter through wgpu-hal with every adapter feature, the experimental features,
  `TEXTURE_FORMAT_NV12`, the video decode and encode queue families, and the external memory / semaphore
  extensions (`VK_KHR_external_memory_fd`, `VK_EXT_external_memory_dma_buf`, `VK_EXT_image_drm_format_modifier`,
  `VK_KHR_external_semaphore_fd`, `VK_EXT_queue_family_foreign`).
- `Gpu::new` serialises instance creation (video's `gpu.rs` `SCAN`): the loader runs every ICD's negotiate function from
  overlapping scans, and NVIDIA's ICD (installed on this AMD host) crashes when two threads hit its lazy init. Any
  other `wgpu::Instance::new` in the process (eframe's `CreateNew`) bypasses it and can race.
- Public fields: `instance`, `adapter`, `device`, `queue` (wgpu) and the raw Vulkan handles the video and live code
  need. The app opens it in `gpu.rs` (`gpu::open`, the window's and the headless MCP host's one setup, App) and hands
  the wgpu handles to eframe with `WgpuSetup::Existing`.
- Decoded pictures are NV12 (8-bit) or P010 (H.265 Main 10) `wgpu::Texture`s: the first SPS's bit depth decides,
  `texture(f).format()` tells, and a picture of the other depth is `Error::Bad`. Plane views are `R8Unorm` /
  `Rg8Unorm` or `R16Unorm` / `Rg16Unorm`; a view with the plane aspect and no format gets them. A P010 view reads
  the 10-bit code d as 64·d / 65535. Home state is `RESOURCE`. Where the driver keeps DPB and output images
  distinct (RADV; preferred when both are offered), a picture decodes straight into its ring texture. Where they
  only coincide (NVIDIA: H.264 and H.265 alike), it decodes into its DPB slot and the same decode submit copies it
  into the ring texture (the decode family must have transfer; `decode::coincide`): DPB images never leave the
  decode queue, so later pictures reference a slot while wgpu samples its copy, and a slot is reused by reference
  marking alone, as with distinct images. The consumer's side is the same in both modes.
  Before each wgpu submit that samples picture `f`, call the decoder's `acquire(&gpu, f)` (stages the timeline wait
  `done ≥ f + 1`). After the last submit that samples it, call `release(&gpu, f)` (stages the signal `free = f + 1`).
  wgpu attaches staged semaphores to the next submit on the queue from any thread: a wait taken by an earlier submit
  and a signal taken by a later one are both still correct in submission order, so neither needs a lock. A paused
  view re-acquires the same frame each redraw and releases it when it moves on. `release(f)` frees `f` and every
  earlier frame of that ring (one timeline value), so holders release in frame order. There is no flush call: a
  decoder that finds its slot blocked by a release still staged sends it with an empty submit itself. A ring holds
  `Ring::slots()` frames, `decode::OUT` (4) unless made by `Decoder::with_out(…, n)` (n ≥ OUT); frame `f` sits in
  slot `f % slots()`, and consumers bind per slot.
- H.264 input may miss whole access units (the live preview drops packets when the decode thread falls behind):
  frame_num gaps infer non-existing frames (8.2.5.2) that stand in with the pushed-out picture, and an IDR always
  recovers a full DPB. Loss shows as concealment until the next IDR, never as a refused stream. The live preview, whose
  camera worker drops packets when its decode thread falls behind, hands none of that to the decoder (`feed::Gate`).
- A consumer that seeks calls `Decoder::restart()` before the access unit decoding restarts at: the DPB is emptied,
  the next decode resets the video session (VCN keeps state of its own: with only the DPB emptied, H.264 pictures some
  frames after a restart came out wrong), and the POC / frame_num state starts over, as in a new decoder; an H.265 CRA
  there is handled as a BLA (HandleCraAsBlaFlag). Leading pictures that may reference pictures from before where
  decoding started or restarted return `Error::Skip`: nothing decoded, no frame index used. These are the RASL
  pictures of an H.265 IRAP with NoRaslOutputFlag (that CRA, a BLA, a CRA first in the stream or after an end of
  sequence) and the H.264 pictures shown before the non-IDR I picture decoding started or restarted at (a recovery
  point; libx264's `open-gop` marks such I pictures as MP4 sync samples); the H.264 ones are still marked, a
  reference as a non-existing frame.
- Where the decode family reports a decode's result status (NVIDIA; RADV's doesn't), each decode is checked before
  its frame is ready: the decode submit signals the decoder's own timeline, and a checker thread per decoder signals
  `done ≥ f + 1` once picture f's status is complete. NVIDIA's driver (620.73, RTX 4090) now and then signals a
  decode done that stopped partway (status never complete; most often while host-to-device copies share the PCIe
  link); the checker then records that decode and every later one in flight anew and submits them (a command buffer
  submitted twice breaks NVIDIA's decoder for good), the redos reading their bitstream from a buffer in host-visible
  device memory, so no consumer sees the broken picture or one that references it. Without Resizable BAR that heap
  is 256 MiB and the buffer 32 MiB per decoder (`decode::BS` × the ring), so later decoders' redos read host memory,
  which fails more often (the first redo's log line says which). A DPB image an unchecked decode reads is not set
  up again until that decode is checked: spare DPB images, one per ring slot, stand in for the slot the parser picks
  (`Decoder::phys`, which also maps the slots in H.265's RPS); with none free, the decodes in flight are checked
  first, as before a session reset. The healthy path waits for nothing more: frames come out a checker wake-up
  later. The checker's lock covers host work only. An error in the checker (a lost device) lets its unchecked frames
  go as failed, so no wait on `done` outlives it, and `decode` returns the error from then on. Where decode and
  encode share a queue, decodes are only counted, not redone: a redo there could queue behind an encode batch that
  waits for frames filled only once their decodes are checked. `Decoder::redone()` counts the pictures a redo
  recovered, each once. Decoders come and go, so the device keeps the process's counts (`Gpu::checks`, `on` where
  decodes are checked): the pictures recovered and those given up (after redos or by a checker's error), each an
  atomic add where a redo or failure happens (nothing per decode), and whether redos read device or host memory.
  Settings → Graphics shows them (`settings::checks`; no row where decodes aren't checked), the MCP's `status` as
  `gpu.decode_checks` and `gpu-check`'s info as `checks`.
- `Decoder::failed()`: the pictures that showed the frame before them (macOS: VideoToolbox conceals a picture it
  fails on), or here a decode still unfinished after 3 redos, one a checker that ended in an error let go, or, where
  decodes are only counted, every unfinished one; it goes out as it is and crate export's strict jobs fail on it. A
  picture a driver refuses up front is an error.
- Anything else that stages a semaphore signal on wgpu's queue (DMA-BUF export, encoder input) stages it only after
  the submit it covers, never before: a signal staged first can be taken by another thread's earlier submit.
- Stitch sources are whole NV12 / P010 textures or rects in one (full range, BT.709; `Ctx::planes` also takes
  R16 / RG16 views as P010; side by side: `.lrv` and live preview, lens 0 left; the
  `.lrv` needs `Frame::shift`); the preview also draws from an RGBA equirect (paused RAFT stitch, Webcam Mode).
- Encoder input: `Encoder::input` (`Arc<Input>`) is a ring of `encode::SLOTS` NV12 / P010 textures, home state
  `COPY_DST`; producers fill them by copying (wgpu has no NV12 / P010 storage). Before the first wgpu submit that writes
  frame `f` call `input.acquire(&gpu, f)` (`Err(Full)` after 50 ms if the encoder still holds the slot); after the last
  one call `input.release(&gpu, f)`, then hand `f` to the encoder thread, which calls `encode(&gpu, pts)` and
  `packet(&mut Packet, ns)`. Frames are released in order. `Input::key()` makes the next frame an IDR. `Cfg.vbv` is the
  rate control buffer in ms (1000 for files, 100 for low-latency RTMP). The VCN firmware's CBR (RADV and radeonsi alike)
  runs 4 to 10 % over at 100 ms and near the target from about 500 ms on ordinary content (`video` test `cbr`); initial
  occupancy, GOP flags and GOP-remaining hints change nothing. RADV: no B-frames, quality level 3 of H.265 under rate
  control writes corrupt slices (excluded by `Encoder::levels`); Mesa 26.3.1 corrupts it at constant QP too (PSNR 7 to
  15 dB in the level sweep below; still allowed there, nothing asks for it). NVIDIA (620.73, RTX 4090): its CBR stays
  within 2 % at 100 to 1000 ms (test `cbr`) but gives an IDR about 2.6 frames' share and pays it back over the frames
  after (crate export's `queue`, 0.5 s of 854 × 480 H.264 at 20 Mbit/s: frame 7 56 kB at its default level, 43 at 0,
  RADV's 81 kB); it takes rate control only with the codec's layer struct chained
  (`VkVideoEncodeH26xRateControlLayerInfo`, optional in the spec; without it `vkEndCommandBuffer` returns
  `ERROR_INVALID_VIDEO_STD_PARAMETERS` for the control command), and writes the encode feedback (offset, size) as 32
  bits even when asked for 64, so `packet` reads 32-bit results on every driver.
- Quality levels: `Cfg.quality` counts from the driver's default and every caller passes 0: RADV and drivers not known
  their level 0, NVIDIA H.264 2 and H.265 3 (`encode`'s `NV`, 8 and 10 bit). NVIDIA's 7 H.265 and 5 H.264 levels all
  prefer VBR and a 250-frame GOP and differ in the B-frames (H.265 0, 1, 2, 3, 3, 3, 3; H.264 0, 0, 1, 3, 3) and
  references they prefer, which our P-only single-reference streams don't use (H.265 levels 0–2 write the same stream).
  Measured (scripts in `target/nv-scratch/level`, results in `worktable:/archive/x5desk/measurements/nv-scratch/level`:
  2 s of v606 and v627 exported flat 1080p and 360 4K, H.264, H.265 and Main 10,
  CBR 20 / 60 Mbit/s and QP 24, PSNR(Y) against a QP 0 export of the same frames; the encoder alone at 3840 × 1920 CBR
  60 Mbit/s): NVIDIA's 0 already lands −0.4 to +0.8 dB of RADV's 0 (worst frames higher under CBR) at 246 fps for H.265
  (RADV 200) and 215 for H.264 (RADV 207); its defaults add 0.05 to 0.17 dB (H.265 3, 136 fps) and 0.05 to 0.25 dB
  (H.264 2, 149 fps), the 4090's exports rendering as fast as at 0 (90 to 117 fps) and a 4K60 RTMP stream using 40 % of
  its frame time; H.265 5–6 would add up to 0.26 dB at 50 fps (the 360 export halves), H.264 4 up to 0.38 dB at 73.
- DMA-BUF export (`live::dmabuf`): `Image::acquire()` before the first submit that writes an exported image (content
  undefined afterwards), `Image::release()` after the last one; it returns the sync_file and also attaches it to the
  DMA-BUF as its write fence, so implicit-sync consumers (PipeWire clients) are correct too.
- A command encoder is either raw (`as_hal_mut`) or wgpu, never both.
- Freeing GPU memory while decodes are queued holds the process's graphics back (amdgpu): the page-table update that
  unmaps it waits for every submission queued in the process's VM, decodes included, and later graphics submissions
  wait for that update (another process's decodes are not in our VM). During playback the decode queue never drains
  (two 3840² lenses keep a VCN busy), so memory freed then delays the UI's frames by the backlog
  (`vkAcquireNextImageKHR` waits; 40–190 ms at the editor's cuts, where a deck is dropped while the next one decodes
  from its keyframe). So a dropped `Decoder` parks its session, DPB, bitstream and command buffers, and its `Ring`
  its textures, in `Gpu`'s bin (`decode::Bin`, two of each per shape: codec, profile, bit depth, size, DPB slots,
  ring size; freed with the `Gpu`, or by `Gpu::trim`: an idle MCP host's, Agents; running decoders keep theirs), and
  the next decoder of the shape takes them (new timelines, frames from 0): nothing may sample a ring's textures after
  its last `Arc` goes. A new `Decoder` grows its command buffers' upload memory before any decode (RADV frees outgrown
  upload buffers at a command buffer's next reset).
- The player's paused RAFT snapshot copies the lens planes as R8 / RG8, or R16 / RG16 for P010 (2 bytes per sample
  in the row stride).

## macOS (`video::mac`)

- wgpu runs on Metal (`Gpu::new`: every adapter feature, the experimental ones; needs `TEXTURE_FORMAT_16BIT_NORM`).
  burn compiles its kernels to MSL (stitch's manifest picks burn's `metal` feature there, `vulkan` on Linux). Metal
  compiles shaders with fast math (wgpu leaves the default): `pow` is approximate, ≈ 4 10-bit levels in fx's `blend`.
- wgpu's Metal backend has no NV12 / P010 textures, so a decoder slot is two textures, luma R8 / R16 and chroma RG8 /
  RG16 (half size). Consumers take a frame's planes through `Ring::planes(f)` (views), `Ring::plane(f, i)` (copies)
  and `Ring::textures(f)` (transitions), which both backends have; `Ring::texture(f)` (one NV12 / P010 texture) is
  Linux only. `stitch::Ctx::rect` takes the two views; `stitch::views` makes them from an NV12 / P010 texture.
- Decode: the parameter set parsers still do picture management (POC, references, `Error::Skip` for leading
  pictures, the same as on Linux), VideoToolbox decodes every other picture synchronously into an IOSurface of the
  stream's own range and depth (no conversion), and a copy on wgpu's queue moves its planes into the slot. All of it
  is on wgpu's one queue, which Metal orders by resource, so `acquire` stages nothing and `release` is a counter the
  decoder waits on (`Full` after 50 ms as on Linux). `restart` makes a new session. A picture VideoToolbox fails on
  still takes its frame and shows the frame before it (a copy of that slot: concealment, as on Linux;
  `Decoder::failed` counts them); with nothing decoded since the start or a `restart` it is an error. The next random
  access point (H.264 IDR or I picture, H.265 IRAP) after a failure gets a new session; while VideoToolbox has nothing
  to decode against (its session invalidated, -12903; a random access point failed), the pictures before the next one
  are concealed without decoding. Each copy flushes the CVMetalTextureCache (`Gpu::flush`; CoreVideo evicts only
  then); `Gpu::trim` is that flush (no decoder memory of ours is parked here). `Decoder::took`: the decode's own time
  once it has its slot (parsing, VideoToolbox, the copy), which the preview's pacing and decode stats use in place of
  Linux's done timeline. The parsers step over scaling lists here (VideoToolbox applies them; its own HEVC encoder
  writes them), rejecting a delta_scale outside −128..=127; on Linux they stay refused.
- GPU self-test (`video::check`, Agents): VideoToolbox has no query for sizes or Main 10, so `h265` asks
  `VTIsHardwareDecodeSupported` and `caps` is a fixed table: decode, for the codecs with a hardware decoder, from
  16 × 16 up to the app's limits (H.264 4096, H.265 8192: `H264_MAX`, `H265_MAX`); encode in CBR, VBR and constant
  QP, QP 0-51, no bit rate reported. The pixel check also catches VideoToolbox's concealment, a picture it returns `Ok`.
- `Decoder::gated(&GATE)`: the decoder holds GATE shared around its copy submits only, not the decode, waiting for it
  at most 50 ms (a GATE holder may be joining its thread). For consumers that decode outside GATE (the live preview,
  `clip::Video`); one that holds GATE around `decode` (crate export, effects's frames) must not, since std's RwLock
  queues a reader behind a waiting writer.
- Encode: each input slot is a CVPixelBuffer whose planes wgpu writes through Metal textures over the IOSurface;
  `copy_buffer` copies stitch's YUV buffer with a render pass (any even pitch; the buffer needs STORAGE usage).
  `release` stages an MTLSharedEvent signal (`filled`) on wgpu's queue as Linux stages its semaphore; `encode` waits
  for it, forces IDRs where the GOP or `Input::key` wants them, frame reordering off (dts = pts). `params` come from a
  picture a throwaway session encodes in `new`; each session's first sample must carry them, or `packet` fails.
  Hardware encoders only: H.264 7680 × 3840 fails on the M4 rather than run in software (about 1 fps). Every
  session is RealTime: off, as Apple advises for files, an 8K H.265 Main 10 stream encodes at 16.6 instead of 30.3
  fps on the M4 for 0.2 dB (`tests/mac.rs` `speed`). A `Cfg.vbv` under 1000 is a low-latency stream (RTMP); a file's
  session is asked to hold back one frame, an RTMP one none, but the M4's encoders don't take MaxFrameDelayCount (and
  hold nothing back with frame reordering off): `encode` makes one that holds `SLOTS` − 1 emit them, or the
  producer's `acquire` would wait for good, and `packet` makes a file's emit what it holds after 20 ms of waiting; a
  session invalidated with frames held back loses them there. `Rate::Cbr` is AverageBitRate with DataRateLimits
  of two buffers per `vbv` window (one undershoots by 30 %), not ConstantBitRate (it pads, overshoots 32 % with
  DataRateLimits, and its VBVBufferDuration changes no IDR); no mode caps an IDR at the buffer. `Rate::Qp` is
  VideoToolbox's min = max frame QP. `levels` is 1. `Packet::key` is the sample's sync flag. A frame VideoToolbox
  drops, or loses with an invalidated session, comes back without data and never as key, and the next frame is an IDR
  if the lost one was to be: RTMP sends no tag for it, `Mux::write` lengthens the previous sample. kVTInvalidSessionErr
  (sleep, a media server restart) makes `encode` start a new session at that frame with an IDR.
- USB app mode: macOS sets a device's configuration only for a driver of its own, and none takes the X5's app mode
  (`2e1a:0002`, the X6's too), so it stays unconfigured, without interfaces. `link::usb`'s `plug` counts such a device
  as `Plug::App` there (`Plug::X6` with the X6's product string), and `Usb::open` sets the configuration with the
  vendor interface 0 before claiming it (Linux's kernel sets it itself). The X5 gives up after about 15 s without a
  session ("switching mode failed" on its screen) and goes back to `070a:4027`: the app has to be running while the
  camera switches.
- BLE (btleplug's CoreBluetooth backend): a `Dev` is the peripheral's UUID. btleplug forgets a peripheral at every
  disconnect (also a failed or timed-out connect); a connect that misses it in `peripherals()` takes it back with
  `retrieve_peripherals` (`retrievePeripheralsWithIdentifiers`), so a listed camera reconnects without a scan.
  CoreBluetooth accepts a scan or connect in any state, so both check the adapter state first: `Error::Off`, or
  `Error::Denied` (btleplug folds unauthorized, unsupported and resetting into one state; `Ble::open` maps its
  PermissionDenied to it too). Each state update arrives as `Event::Adapter` and forgets the scan; a scan or find
  that was running starts again once Bluetooth is back (CoreBluetooth never resumes one), and so does one the
  Bluetooth panel asked for while it was off or not available (`bt.rs` `again`). Notifications and adapter events come
  through broadcast channels of 16 that drop what overflows: a pump task per link moves notifications to an unbounded
  channel as they come (also while the link writes) and asks `is_connected` every 2 s, since a lost
  DeviceDisconnected would leave the link up.
- Audio: cpal's CoreAudio backend sets a device's physical format, else its nominal rate, to the rate a stream asks
  for, for every app and for good, and fails on a rate the device lacks. Streams therefore open at the device's own
  rate and up to 2 of its channels (`media::audio::Conv::on`, from `default_output_config`); the player resamples its
  AAC in the decode thread and the editor its 48 kHz mix, and stream frame n is source time n / rate, so the clocks
  keep source time. A cpal device is a CoreAudio object id, which lasts while the device is connected:
  `settings::output` checks the kept device's UID and looks a picked device up again on the opening thread when it is
  gone or was missing at its pick (under 1 ms); the editor's preview falls back to the system default as the player
  does. CoreAudio pauses a stream on a picked device that goes away or changes rate under it: the player's error
  callback then hands its clock to a stand-in on wall time (`Shared::lost`, from a seek to where it stood, which the
  stand-in waits for the decode thread to take unless the dying callback acknowledged it first), so playback and seeks
  go on in silence (on Linux too).
- Faces: `track`'s face pass runs YuNet through Core ML on the Neural Engine and the CPU (`track/src/coreml.rs`,
  `models/yunet_b8.mlpackage`: batch 8, FP16, made from the ONNX by `models/coreml.py`; `models/README`), leaving the
  GPU to the stitcher. The compiled model is kept in `x5desk-coreml` in the temp dir (made 0700; used only if it is
  this user's and nobody else can write to it, else compiled into a dir of the process's own), one per package (its
  hash), compiled beside it and renamed into place by the first process that needs it, a stale one moved aside first;
  Core ML keeps its own Neural Engine cache under `~/Library/Caches/<process name>` (of `CFFIXED_USER_HOME` when set,
  not `HOME`), test-hook runs too. The first face pass loads it (≈ 0.6 s, against burn's 11 s of kernel compiles). The
  crops reach it through a mapped copy of the crop pass's buffer; its scores and boxes come back in burn's layout, so
  the decoding after is the same. Every Core ML call runs in an autorelease pool (the app's threads have none: a
  prediction autoreleases 12 MB of outputs). M4, footage medians (`tests/footage.rs` `privacy`, `X5_YUNET=burn` for
  burn's): 42 ms per frame of 20 tiles instead of 80, a run of up to 8 tiles with copies, read-back and decoding 11.5 ms
  instead of 24 (Core ML's prediction of 8 alone: 9 ms), the same faces and tracks. `Ai::coreml` (on) picks it,
  `Ai::coreml_used` tells whether it runs; a model that won't load, or a run it fails, leaves burn's YuNet, which the
  other platforms run. The plate pass stays on burn's GPU (YOLOX, the plate detector).
- App Nap: long work holds an `awake::Hold` (one ref-counted NSProcessInfo activity, user initiated, idle system sleep
  allowed; a no-op elsewhere): each job on the export thread (exports, frame grabs, Effects exports), subject tracking
  and auto edit, Effects previews, the live outputs while one runs (RTMP, a watched OBS output, the PipeWire camera;
  here also the OBS server and the Syphon servers while live, watched or not: an X5Desk covered by OBS would otherwise
  stretch the idle pass that sees OBS show a source; not the Stream place's preview alone), and the running download or
  card import (`dl::Cur`). An MCP host's renders hold an `awake::Keep` instead (its poller, while a render job of the
  host is unfinished): an activity of its own, user initiated, that keeps idle system sleep off too (the display may
  sleep), as nobody may be at the keyboard and a sleep invalidates VideoToolbox's sessions (pictures concealed until the
  next random access point); no hold's end weakens it.
- Covered windows: with all of the app's windows covered (AppKit's occlusion state, read at each `App::logic` pass,
  `main::hidden`: winit reports none for a window covered from the start) eframe paints on and its presents don't wait
  for vblank, so a playing player repaints on a timer, as with `novsync`, at twice the clip's rate and 60 Hz at least
  (`1 / max(2 · fps, 60)` s): no frame is skipped for want of a repaint (an X5Desk behind OBS, live). The pass runs
  before each UI frame and alone while eframe draws nothing for a window it knows hidden (minimised, or covered as
  winit reports it), so the state stays current there too (read in the UI frame, it froze at "visible" once eframe
  stopped drawing, leaving the live thread's ticks of the player on immediate repaints).
- Keys: egui's `command` is Cmd here (egui-winit), so Help and the editor's tooltips name Cmd for the shortcuts, Ctrl
  elsewhere (`help.rs` `cmd!`); Ctrl-click is a plain click. The menus' Cmd keys are the menu bar's (below), which
  AppKit matches before egui sees them; Help writes macOS's keys "Control+", "Option+", "Cmd+", "Shift+" (Apple's
  Control-Command-F), never "Ctrl+" (`menu::Key::text`). The key Mac keyboards label delete is Backspace to winit
  (fn+delete is Delete): the editor's clip delete takes both. wgpu's Metal adapter reports no driver: Settings' Driver
  row and About's Graphics line show the backend then (`settings::driver`).
- Elsewhere in the app: Webcam Mode (V4L2 UVC), the PipeWire camera and the BLE wake advertisement (BlueZ) are Linux
  only; our OBS plugin runs here too, Syphon beside it (both below). The screens say so and start none of them: Stream's
  PipeWire camera card (the switch turns off, not on; never an output ready), the Camera place's Webcam Mode pill and
  panel, and Stream's Webcam Mode source card (the pill and the card dimmed, not picked; the hook's `webcam=<file>`
  replay still runs). Mounted cards come from the kernel's mount table (`getfsstat`, `MNT_NOWAIT`: no file system is
  asked, so a share whose server went away holds nothing up): block devices under `/Volumes` that Finder shows (not
  `nobrowse`) with a `DCIM` tree, only then looked at. The camera's is the one whose USB device (the first IOKit
  registry entry up from its IOMedia with `idVendor` and a product string) calls itself `Insta360 …`, as Linux's sysfs
  test (registry only, no I/O on the disk). Config and cache default to `~/Library/Application Support` and
  `~/Library/Caches` (the XDG variables still win), downloads and exports to `~/Movies`.
- OBS plugin (crate obs; ported 2026-12-06, TODO): the Linux plugin's protocol, source and card, with Mach messages in
  place of the Unix socket and BGRA IOSurfaces in place of DMA-BUFs. OBS 33 or later, Apple silicon, both renderers.
  - Transport (`obs_mach.rs`, `obs.rs`'s `wire`; std, libc and mach2 only, as the plugin compiles it in): the app
    checks a service name in, in the user's bootstrap namespace, `io.github.anlumo.x5desk.obs` by default (the bundle
    id plus `.obs`; the plugin's Service setting names another, the hook's `obsaddr=` too), and holds its port S. A
    client makes its receive port R and a port P (receive and send) and sends CONNECT to S: a made send right to R and
    P's receive right. The server then sends to R and receives on P, the client the other way round: each connection
    has its own two. Every message is complex: header, one port descriptor per handle (COPY_SEND, received as an owned
    send right, `Port`), then `Hdr` and the payload, padded to 4 bytes. Sends never block (timeout 0): a full queue (16
    connects on S, 64 messages on R and on P) is `WouldBlock`, the rights the kernel hands back freed. A peer's death
    is a no-senders notification on the connection's own receive port (`UnexpectedEof`; on the server's P requested
    with sync 0, as a moved receive right's make-send count is 0) and `MACH_SEND_INVALID_DEST` on a send to it
    (`BrokenPipe`); no dead-name requests (the clients in one process share S's name). `bind` is `AddrInUse` ("another
    X5Desk serves OBS") while a live server holds the name; a dead holder, still listed for a moment, is waited out for
    up to 50 ms. `accept` takes only a CONNECT with exactly those two rights (R neither dead nor P). A connect never
    waits (`NotFound` while nobody serves, `WouldBlock` while S is full); the plugin's receive thread waits 100 ms at a
    time (2 ms while `done`s wait to go) and tries a lost connection again every 500 ms.
  - Frames (`live::iosurf`, app only, PolyForm): per watched source a `Ring` of `HOLD + 1` (6) BGRA IOSurfaces, not
    global, each a `Bgra8Unorm` wgpu texture over a Metal texture on the surface and with its Mach port (made once, sent
    COPY_SEND with every frame of that slot). The source draws into the size's RGBA scratch (`Outs.scr`, which Syphon
    publishes too), the view's background (`Bgo`) on it, then `Conv`'s pass converts it into the next slot neither held
    by a client nor pending. No fence crosses processes (an IOSurface carries none), so a frame goes out only once its
    GPU work is done: `Image::release` commits a command buffer on wgpu's Metal queue, after the submits that wrote the
    slot, that blits one texel of the surface into a 4-byte buffer (Metal's hazard tracking orders it after those
    writes); its completed handler unparks the output thread, and the next pass sends the pending frames oldest first
    once `Done::ready` (a failed command buffer, or one not done in 2 s, drops the frame with the card's error). Format
    AR24, modifier 0, one plane, no sync; the clients send no modifiers. Timestamps (frames and audio) are `cam::mono`:
    CLOCK_UPTIME_RAW here, OBS's `os_gettime_ns` (and std's `Instant`), which stops in system sleep.
  - The plugin's side (`lib.rs`, `mac.rs`): `IOSurfaceLookupFromMachPort` on the frame's port (the right freed with
    the frame), a frame that is not AR24, one plane, 'BGRA' and the announced size handed back at once (warned once per
    connection), the import cached per buffer index and `IOSurfaceGetID`, `gs_texture_create_from_iosurface`, drawn
    with OBS's default effect: the RECT one on OpenGL, whose IOSurface textures are rectangle textures, DEFAULT on
    Metal. One queued frame per OBS tick, `QUEUE` 2 (a full queue drops its oldest), as on Linux. No `gs_flush` (on
    Metal it would commit OBS's command buffer mid-frame).
  - Release (a replaced frame's `done`), per renderer. OpenGL: at the supersede in `video_render` (OBS's graphics
    context) a `glFenceSync` behind every command so far, the old frame's draws among them; `video_tick` reads the
    fences in order without waiting (`glClientWaitSync`, timeout 0) and the frame goes back once its fence signalled
    (under load OBS's GPU runs several ticks behind). The three GL functions come from OpenGL.framework by `dlopen`
    with `RTLD_NOLOAD` and `dlsym` (`mac::Gl`): nothing links OpenGL, a Metal OBS loads none, and the path rules out
    the ANGLE OBS.app carries, which exports the same names. A fence that fails falls back to ticks, warned once.
    Metal: no fence reaches OBS's command buffers (libobs-metal commits them without waiting), so `done` goes `LAG` = 2
    OBS ticks after the replacement, a heuristic: OpenGL forced to tick + 2 under 30 sharpened 4K scene items (OBS
    still at 58 fps) handed back 389 of 454 replaced frames (86 %) while OBS's GPU still read them, none under 12; so
    heavy scenes want OpenGL (README). `HOLD` is 5 on macOS (Linux 4): the queue, the frame shown and the two awaiting
    their release (`QUEUE + 1 + LAG <= HOLD`, a compile-time assert). The startup log line names the device type and
    the release it chose. `video_tick` enters OBS's graphics context before it locks `Gfx` (a screenshot's render holds
    the context and waits for `Gfx`): whether fences wait it reads from `Sh::pend`, never from `Gfx`. Once OBS shuts
    down no audio goes to it (`DOWN`, set by `free_type_data`; on both OSes): `obs_shutdown` frees the source types
    first and closes its audio before it destroys the sources, and audio passed on after that faulted in libobs.
  - The heavy-scene cost: at 30 such items on OpenGL the fences hold nearly every replaced frame past the next tick
    (281 to 287 of about 310 to 325), and the source shows about 8 to 11 fps while OBS keeps 58.
  - Bundle (`packaging/macos/obs-plugin.sh`, `obs-plugin.plist`, both dual-licensed like `obs.rs`, as GPLv2 counts the
    scripts that build a work as its source): `build.rs` links with `-undefined dynamic_lookup` (libobs's symbols
    resolve in OBS at load, flat namespace: nothing to build or test against) and the install name `@rpath/x5desk-obs`;
    `obs_module_ver` declares 33.0, the oldest OBS here. The script builds crate obs for release in its own target dir
    (`target/obs-plugin/build`: `MACOSX_DEPLOYMENT_TARGET` 13.0, no debug info, source paths remapped) and lays out
    `x5desk-obs.plugin`: `MacOS/x5desk-obs`, Info.plist (CFBundleShortVersionString the crate's version, CFBundleVersion
    the build's UTC time, `YYYYMMDD.HHMMSS`), `Resources/LICENSE`, `SOURCE` (the repository and commit, `-dirty` for a
    dirty tree), `THIRD-PARTY.txt` (libc, mach2, and std's addr2line and object, which rustc's notice file leaves out)
    and `RUST-STD-COPYRIGHT.html`. Checks, each fatal: arm64 only, the install name, system libraries only, minos 13.0,
    every flat-namespace import in OBS.app's libobs (`X5_OBS_APP_DIR` names another OBS.app; without one, skipped with a
    note), exactly the six module exports, no build path in any byte, a notice for every crate in the symbols and the
    dependency graph, the plist. Signed with the hardened runtime: by default `signing-identity` from
    `crates/app/Cargo.toml` with a timestamp, its Team ID checked (the login keychain: the real HOME), `--sign -` ad
    hoc; OBS loads either (it turns library validation off). cargo-packager 0.11.8 fills no Contents/PlugIns, so
    X5Desk.app carries it in Contents/Resources, and the packager signs it again as a bundle with the app's identity,
    hardened runtime and timestamp: that signature ships (Bundle, below). `--install` copies it into this HOME's OBS
    plugins (old bundle removed first, the quarantine stripped; OBS closed).
  - The app's copy (`live/plugin.rs`): `ours` looks in Contents/PlugIns, then Contents/Resources, then at
    `$X5DESK_OBS_PLUGIN`, then in this checkout's `target/obs-plugin` (fixed at build time), the first with an
    Info.plist; OBS's copy is `<home>/Library/Application Support/obs-studio/plugins/x5desk-obs.plugin`, the home
    `$CFFIXED_USER_HOME` (which OBS's Cocoa follows) else `$HOME`, never the user database's, so a run with a home of
    its own installs there. The card compares their CFBundleVersion (an XML plist read in process, a binary one through
    plutil), read on a thread at the card's first frame and every 5 s while it shows: none here (a dev run without the
    script's bundle: the card names the script), missing (Install in OBS), current (a small Reinstall), another build
    (Update in OBS; an older X5Desk's would downgrade). Install, on a thread: `ditto --noqtn` into
    `.x5desk-obs.plugin.new-<pid>-<n>` beside OBS's copy, the quarantine removed from every file (on APFS ditto clones
    files with their attributes, `--noqtn` notwithstanding), the old bundle renamed aside, the new one renamed into
    place, the old one removed: a signed binary OBS has mapped is never written in place; on an error OBS's copy stays,
    and what dead processes' installs left goes first. OBS loads plugins at its start: one that ran during the install
    (`lsappinfo` by bundle id, `pgrep -x OBS`) gets "restart OBS to load it" until it is gone. About's macOS table
    lists the plugin with its GPL text.
  - Outputs short of GPU time (`Source::strained`, macOS and since 2026-12-21 Linux, kept by the user's call,
    2026-12-06): a watched plugin source's frame whose GPU work is still pending half a period after its submit
    (`gpu_bound`: late work reaches OBS bunched and costs frames there before any slot runs out), or RTMP's full encoder
    while a frame before the last still lacks its GPU copy (`copy_bound`; VideoToolbox holding frames back is no
    strain). On Linux a frame goes to OBS at once with its sync_file, so `dmabuf::Image::late` asks that sync_file at
    the next tick (not the DMA-BUF, where a reader's submits can leave write fences); the PipeWire camera counts too
    (`Cam::late`: the same per image, on the MemFd path the readback's mapping), and RTMP reads the encoder's `filled`
    timeline (`Input::filled`). The player's RAFT seams then back off as for a late frame: `strain` counts strained
    ticks per one-second window and steps once in a window whose strained ticks reach a tenth of the clip's rate (3 at
    29.97 fps); a step doubles RAFT's interval, 64 frames on time undo one, and after about 5 such seconds it goes off
    for the session ("RAFT seam: the GPU can't keep up while playing"). A burst (going live, a catch-up, a loop's seek)
    costs one step. Tests on Linux: live's `late` and `pw_late`, the app's `strained` (each
    output alone under a GPU load) and `strain_steps`; `raft_outputs` (ignored) measures RAFT against the OBS sources
    with and without the back-off.
  - Tests: live's `--lib obs_mach` (the transport: rights freed after a timed-out send, a dead destination, a full S,
    a client dead before its accept, a connection to itself, odd lengths, bad messages, a long name), `--lib iosurf`
    (`ring`, `done_wakes`, `done_order`), `tests/obs.rs` and `obs_stall.rs` on both OSes (here IOSurface and plain
    ports, send-uref leak checks), `tests/obs_mac.rs` (a separately spawned copy of the test binary receives 60 frames
    by port and checks every pixel; the surfaces not global); the app's `live::tests` `obs` (its frames read through the
    surfaces: one sent before its GPU work reads stale, a slot the client keeps never drawn into, the tone's sound, the
    timestamps on `mono`), `obs_bg`, `both` (the plugin and Syphon on one scratch), `slots`, `obs_card`, `obs_sock`,
    `live::plugin::tests` (`found`, `dest`, `states`, `installs`, `names`, `card`) and `player::tests::strain_steps`;
    crate obs's `layout` (the FFI against obs-studio 33.0.3's libobs headers in `X5_OBS_SRC`, simde's SSE2 header and
    `obsconfig.h` stubbed; without it a note), `effect`, `mac_rx` (the receive thread headless: the release points,
    the queue of two, the rejected frames, no port or surface reference left) and `tests/symbols.rs` (the built dylib
    against OBS.app's libobs).
  - The e2e (`tests/e2e.rs`, README): OBS.app (`X5_OBS_BIN` another binary) once per renderer (`X5_OBS_RENDERER`),
    each on a fresh tree in `X5_OBS` (marked `.x5desk-obs-e2e`; only a marked or empty tree is deleted, never one with
    `.git`) with `global.ini` asking for the renderer, obs-websocket on, the first-run and permission dialogs off, the
    plugin where users install it (made from the test build, ad hoc, or `X5_OBS_BUNDLE` as it is). Guards, each a
    panic, never a skip: `X5_OBS` absolute, not the real home (`getpwuid_r`) or above it, not in its Library or Movies
    (compared by device and inode through symlinks), no OBS running (`pgrep -x OBS`), an Aqua session. The user's 5 OBS
    paths are noted before each launch and compared after (copied once to `<X5_OBS>.user-obs-backup-<pid>` if there
    is anything). OBS runs with `HOME`, `CFFIXED_USER_HOME` and `TMPDIR` in the tree, without `XDG_*`, `X5DESK_*` and
    `DYLD_*`, in a process group of its own: SIGTERM at the end (killed after 10 s; anything but a clean exit fails),
    the group ended before the reap; SIGINT or SIGTERM to the test passes on to that group. `obs` (three BGRA sources
    on a test service, screenshots exact, the properties, a sender restart, audio, the plugin's stats at the sender's
    rate, its startup line naming the release, `released`), `alpha`, `app` (X5Desk on `X5_SAMPLES`' v635.insv,
    `X5_OBS_APP`, `X5_APP`: grabs byte for byte, hidden stops it, at least 27 fps playing; `X5_OBS_NO_APP=1` skips it)
    and `guard`. `obs` ends on OpenGL with a load (`X5_OBS_LOAD`, default 12 then 30 sharpened 4K items): the debug
    plugin's probe (`X5_OBS_PROBE=1`, which the test sets; `probe.rs`, none in a release build) must find no frame
    handed back before its own fence said OBS's GPU was past it, and the heaviest phase must hold half the frames past
    the next tick (else "raise X5_OBS_LOAD"). Metal's release is checked by `mac_rx`'s ticks only.
    By hand with the X5 before a release (the user's own OBS):
    - [ ] X5Desk.app from the disk image (quarantined), opened from Finder: Install in OBS with OBS running, "restart
      OBS to load it"; OBS restarted: the card says "OBS has the plugin"; a newer build: Update in OBS.
    - [ ] OBS source on, Go live; in OBS + → X5 Camera (X5Desk), `view`, then `360`; on OpenGL and on Metal.
    - [ ] The X5's live preview over Wi-Fi, following a person: Transparent and Blur with nothing ticked in OBS.
    - [ ] Fast pans at 30/30 and 60/30: judder, OBS's render lag.
    - [ ] The Player's sound in sync; its offset measured.
    - [ ] Stop: the source empty, not frozen; Go live: back by itself; Cmd-Q, a force quit and a relaunch, the same.
    - [ ] The Mac asleep and awake again while live.
    - [ ] OBS started while X5Desk is live.
    - [ ] A heavy scene (many 4K items, filters) on Metal against OpenGL: torn or stale frames on Metal, the source's
      rate on both.
- Syphon output (`live::syphon`; the card "Syphon", the fourth output, after the OBS source, off by default): OBS's
  built-in Syphon Client source shows X5Desk's `360` and `view` sources, no plugin, on OpenGL only (below); other Syphon
  apps too. Syphon.framework (Syphon-Framework at f476167, BSD, unpatched; built by `packaging/macos/syphon.sh`, below)
  is opened at run time (`dlopen`, `RTLD_LOCAL`, never closed) and called through objc2's `msg_send!`, so nothing links
  it: builds, checks, the Linux and Windows cross-checks and the other tests never need it. `syphon::lib` looks in
  X5Desk.app's Contents/Frameworks, then at `$X5DESK_SYPHON` (a .framework), then in this checkout's `target/syphon`,
  where the script builds it (`syphon::dev`, fixed at build time: dev builds and tests, wherever cargo's target dir is;
  the tests print the one they loaded); a hardened build loads only a framework of its own team, whichever it finds.
  `Live::new` opens it; missing, the card is Needs ("Syphon.framework missing: packaging/macos/syphon.sh builds it") and
  the switch's tip lists the paths tried. Every call runs in an autorelease pool (the app's threads have none).
  - Servers: a `SyphonMetalServer` per source on `Gpu.mtl`, made on the output thread when Go live starts the output
    (`Outs::sy`), named `360` and `view` (the hook's `syname=<suffix>` appends ` <suffix>`), which OBS lists as
    `[X5Desk] 360` and `[X5Desk] view` (CFBundleName; a bare binary's name is X5Desk too). Never translated: OBS finds
    a saved source again by app and name, the UUID being new with every start. A texture of another device remakes
    the server.
  - Watched: `Server::clients` (`hasClients`, read each pass) holds from a client's connection until the last one
    leaves or dies; in OBS while a Syphon Client source on the server exists, shown or hidden (Syphon can't tell), so
    the card says "a client takes the view", not "OBS shows". A source renders only then, while live, into the size's
    scratch (`Outs.scr`, `Rgba8Unorm`), which the OBS plugin's frames of that size are converted from too (one draw for
    both), dropped once neither takes the size or at Stop; its clients all read the one surface.
  - Frames: drawn as on Linux (the view's background, `Bgo`, too), then `Server::publish` on a command buffer of wgpu's
    own MTLCommandQueue, committed right after the submits that drew it, in the same pass (under GATE): the queue runs
    them in that order because wgpu-hal 30's Metal textures are hazard-tracked (live's `syphon` test, whose pattern
    changes every frame, catches a change). Syphon's render pass copies the texture into the server's one global
    32BGRA IOSurface, bytes as they are: straight alpha, sRGB-encoded BT.709 untagged (as the Linux plugin's AB24), and
    bottom row first (`flipped:YES`), as OpenGL servers leave theirs: OBS 33's source shows a top row first surface
    upside down. RGBA in costs nothing against BGRA (3840 × 1920: 340 against 351 µs, p50). The clients hear of the
    frame once the GPU is done. No timestamps and no queue: OBS shows what the surface holds at its tick (at most one of
    its frames plus about 1 ms late); equal nominal rates drift, so the card's tip says to set OBS's rate. Syphon
    overwrites the surface while OBS may sample it: tearing is possible (none seen in 1500 reads).
  - Kept across Stop (the user's call, 2026-12-05): made at Go live with the card on, the servers stay while it is on.
    Stop clears their pictures (`Server::clear`: each that published since its last clear publishes a transparent frame,
    0, 0, 0, 0 of the last one's size, waited for) instead of retiring them: OBS keeps drawing the surface, so it shows
    nothing (black without Allow Transparency) rather than a frozen picture, as the Linux plugin draws nothing after
    Bye, and a client connecting meanwhile reads the cleared one. Nothing renders while stopped (no target, no App Nap
    hold); Go live publishes on the same servers, which an OBS source never left. (Meant for an OBS started while X5Desk
    was live, which the e2e's model of OBS's source keeps on its scene's saved UUID; OBS 33.0.3 itself took the new
    servers at Go live after a Stop that retired them, below.) The card switched off (live or not) and the app's end
    (`Drop for Outs` under GATE; eframe 0.37 drops the app on Cmd-Q too) retire them: each with a client clears first,
    then stops (Syphon posts its Retire); then the lock goes. A stop waits for the server's last command buffer:
    Syphon's completion handler on it messages the connection manager that -stop frees (a use after free on Metal's
    completion thread otherwise; live's `stop_in_flight` crashed 6 of 6 runs without the wait). A crash or a kill
    retires nothing (Syphon's exit destructor doesn't run): OBS keeps the last frame.
  - `REMAKE`: 7 s after the servers start and 7 s after that mark (not 14 s after the start: a first mark late by a busy
    start, 1.3 s once in the e2e, brought the second before the round it began ended), each without a client is made
    again under a new UUID, and at the first `syphon::announce_request` asks every Syphon server to announce itself.
    OBS's source heeds no announce while it holds a server (`active`, false only after a Retire), and a directory posts
    an announce only for a server it doesn't know; after a death every directory retires the dead servers at the end of
    a ping round (6 s) begun after it, and a round already running swallows the next request (the framework's load asks
    for one). So a relaunched X5Desk gets OBS back 7.1 s after its start, about 14 s when its load's request was
    swallowed (soon after the dead one's launch; e2e `kill`). Watched servers are never remade.
  - One X5Desk of the user's publishes the names: an `flock` on `syphon[-<suffix>].lock` (0600, `O_NOFOLLOW`) in
    `x5desk` of the user's own temp dir (`confstr`'s `_CS_DARWIN_USER_TEMP_DIR`, 0700, so no other user can make the
    dir first as one could `/tmp/x5desk-<uid>`; not `$TMPDIR`, so a hook run with a temp dir of its own meets the app;
    `cam::dirs::mine`), taken as the servers start, held while they exist (across Stop), given back as they retire; a
    second gets Failed ("another X5Desk publishes the Syphon sources"), as Linux's socket's AddrInUse: OBS would take
    either of two `[X5Desk] view` (`servers[0]`). The app's lock file stays; a suffixed one's (the hook's `syname`, test
    runs) goes with the lock.
  - Threads: the servers are made, polled, published and retired on the output thread; Syphon messages its clients on
    its own queues. Announce requests of clients that start later (OBS's launch) are answered on the main run loop,
    which eframe's NSApplication runs (GUI and hook runs); a busy main thread or a modal loop only delays them. The
    headless MCP host has no run loop and no live outputs; one that runs them must pump it.
  - Alpha: Transparent needs Allow Transparency on OBS's source (off by default; without it OBS draws the colour kept
    under alpha 0, the whole picture), which the card's Transparent line says; Blur needs nothing.
  - Sound: none over Syphon; the OBS source carries it, in sync, which the card's note says while the Player is the
    source. With Syphon alone, OBS's macOS Audio Capture (OBS 30 and later, ScreenCaptureKit), Application, x5desk: it
    needs X5Desk.app (OBS picks apps by bundle id, `io.github.anlumo.x5desk`), Screen Recording permission for OBS,
    and the Player actually playing (volume up, not muted); no shared clock, so a manual Sync Offset; per-app capture
    is said to stop when the app restarts (pick it again).
  - OBS's Metal renderer (OBS 33) draws a Syphon source in one texel's colour: its `syphon.m` hands pixel UVs to a
    texture sampled in normalised ones, so nearly all of it samples the corner, transparent with Allow Transparency,
    and the source shows nothing. No server can mend that: OpenGL, OBS's default, is the renderer to use. The clear at
    Stop works on both.
  - Settings: Syphon's switch is `syphon=` (written on macOS only; elsewhere the file is as before). A file from
    before the plugin's port holds Syphon's switch as `obs=`, which the OBS source now takes: Syphon starts off
    there. One saved on macOS before Syphon holds `obs=0`: the OBS source stays off until switched on once.
  - OBS 33.0.3, checked 2026-12-04 by a script outside the repository (OBS on a throwaway profile and scene collection
    under a scratch `HOME` and `CFFIXED_USER_HOME`, never the user's settings, driven over obs-websocket): on OpenGL
    the packaged app's `[X5Desk] view` in a Syphon Client source with Allow Transparency is byte for byte what X5Desk
    published, the right way up, the first frame 0.7 s after connecting, 30 fps with none skipped, the person over the
    scene's colour source; after X5Desk's quit the source is all zero, the scene its backdrop. Metal: one texel, above.
    2026-12-06, the same way with the debug build on the synthetic recording and the hook's `lcycle=45/60`: OBS
    started 3 s after X5Desk went live, its scene's source holding a stale UUID; 3 s after Stop the source all zero,
    the servers kept (the same UUID); after Go live the picture back within 0.7 s; after the quit all zero. With Stop
    retiring the servers (before 2026-12-05) OBS took the new ones at Go live too, the saved UUID stale or empty: OBS
    33.0.3 takes a server it found by name as its own (`uuid_changed`), which the e2e's model doesn't. Later that day
    the packaged app again: the person over transparency as on 2026-12-04, and with `lcycle=45/60/75` as above, the
    card switched off at 75 s: the source all zero within 3 s, no server left (OBS's source untouched throughout).
    By hand with the X5 before a release (OBS on OpenGL):
    - [ ] Signed X5Desk.app, Syphon on, Go live; in OBS + → Syphon Client → `[X5Desk] view`, then `[X5Desk] 360`.
    - [ ] The card says "a client takes the view"; the source hidden, still; removed, "waiting for a Syphon client".
    - [ ] The X5's live preview over Wi-Fi, following a person, Transparent: the whole picture until Allow
      Transparency, then the person over a colour source; then Blur.
    - [ ] Fast pans at 30/30 and 60/30: judder, tearing, OBS's render lag.
    - [ ] Stop: OBS transparent (black without Allow Transparency), not frozen; Go live: back by itself; Cmd-Q and a
      relaunch, the same.
    - [ ] Force quit, relaunch, Go live at once: the source back within about 7 s (14 s soon after the dead one's
      start).
    - [ ] The Mac asleep and awake again while live.
    - [ ] macOS Audio Capture → X5Desk with the Player: sound; its offset measured.
    - [ ] OBS started while X5Desk is live, then Stop and Go live: back by itself; then X5Desk's quit and a relaunch.
- Syphon.framework (`packaging/macos/syphon.sh`; idempotent: `target/syphon/stamp` holds the commit, a hash of the
  script, which carries the build's flags, and one of the framework's files and links, so a framework replaced by hand
  or built by another version of the script is built again): Syphon-Framework fetched by its full commit (`f4761677…`,
  `git fetch --depth 1` into `target/syphon/src` unless it holds the commit already; git verifies the content,
  GitHub's archives aren't byte-stable), HEAD and a clean checkout checked, built as it is (`xcodebuild -target Syphon`,
  Release, arm64, macOS 15.0, unsigned: the linker's ad hoc signature, which an unhardened dev build loads), checked
  for `default.metallib` (the servers' render pass loads its shaders from it: without it every `SyphonMetalServer` is
  nil at run time) and an arm64 binary, its License.txt with the Metal files' header diffed against
  `crates/live/LICENSE-syphon` (the text of About's macOS "Bundled libraries" table, `help.rs` `LIBS`, the hook's
  `help=about:syphon`), and copied with `ditto` (symlinks kept) to `target/syphon/Syphon.framework`, in about 11 s.
  It needs Xcode and its Metal Toolchain (`xcodebuild -downloadComponent MetalToolchain`, once per Mac), and stops
  with that command without it.
- Bundle: `cargo packager --release` (cargo-packager 0.11, `[package.metadata.packager]` in `crates/app/Cargo.toml`)
  runs `syphon.sh` and `obs-plugin.sh` and builds the release binary (`before-packaging-command`, run in `crates/app`),
  then makes `target/release/X5Desk.app`, Syphon.framework in its Contents/Frameworks (`macos.frameworks`, copied with
  its symlinks; no load command names it, `otool -L`), the OBS plugin in its Contents/Resources (`resources`, resolved
  after that command; no option fills Contents/PlugIns), and `X5Desk_<version>_aarch64.dmg`. Info.plist:
  cargo-packager's keys (identifier `io.github.anlumo.x5desk`, versions, a UTC time stamp as the build number,
  `LSMinimumSystemVersion` 15.0 for the Core ML package, the video category) with `crates/app/macos/Info.plist` merged
  over them: the usage strings for Bluetooth (without it macOS kills the app at its first scan), the local network (the
  camera's Wi-Fi, RTMP on the LAN), the location (with `crates/app/macos/entitlements.plist`, which the hardened runtime
  wants for it: CoreWLAN leaves the name out of a scanned network without that permission, and `airportd` then refuses
  to join it, -3900 "tmpErr"), removable volumes, Documents, Downloads and Desktop. Signed inside out (every Mach-O in
  the bundle, deepest first: the framework's binary, the plugin's, which codesign takes as its whole bundle, re-signed
  over the script's signature with the app's options, hardened runtime included; then `MacOS/x5desk`, the framework, the
  app, then the disk image) with a timestamp by `macos.signing-identity`, the maintainer's Developer ID Application
  certificate (team G96388C3P5), the app with the hardened runtime: its library validation loads only a framework signed
  by the app's team (an ad hoc one fails, "different Team IDs"), and macOS's privacy grants follow the
  signature, which an ad hoc one (`-`) changes with every build (the move from Apple Development asked for them again).
  cargo-packager 0.11.8 signs the framework without the hardened runtime (CodeDirectory flags 0x0, the app's 0x10000),
  which acts on main executables only; notarisation doesn't ask for it there (below). codesign needs the login keychain
  (a scratch `HOME` finds no identity), so the maintainer packages, from a clean, pushed commit: the plugin's `SOURCE`
  names the commit for the GPL source offer (obs-plugin.sh marks a dirty tree `-dirty` and goes on). As the packager
  leaves them, `spctl -a -vv` accepts the app here ("source=Developer ID", which says nothing of a download on another
  Mac) and `spctl -a -vv -t open --context context:primary-signature` rejects the disk image ("Unnotarized Developer
  ID"; a plain `spctl -a` rejects any image, "does not seem to be an app"). Notarised after packaging with a notarytool
  keychain profile (README, macOS): `notarytool submit` on the disk image, which covers what is in it, then `stapler
  staple` on the image and on the app. 2026-12-07, the 1c3ccac build: accepted, no issues; the ticket (`notarytool log`,
  `ticketContents`) lists the code hashes of the image, the app (its binary's), the framework and the plugin's
  `Contents/MacOS/x5desk-obs`, so Apple takes code in Contents/Resources and the framework without the hardened runtime.
  Stapled: `stapler validate` passes on both; "source=Notarized Developer ID" from `spctl -a -vv` on the app, from `-t
  open --context context:primary-signature` (and `-t install`) on the image and on a quarantined copy of it (spctl
  doesn't look at quarantine), and from `spctl -a -vv` on the app inside the image (mounted with hdiutil, so not
  quarantined) and on a copy taken out of it. That app has no ticket of its own (`syspolicy_check distribution`: "Notary
  Ticket Missing"; it passes the stapled `target/release` app): spctl finds its ticket by its code hash (Apple's online
  lookup or this Mac's ticket store; the image's ticket lists that hash too). No notarised copy has been launched yet
  (from Finder, quarantined, online or offline): only spctl and syspolicy_check judged it. cargo-packager 0.11.8
  notarises and staples the app itself when `APPLE_KEYCHAIN_PROFILE` (or `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`,
  or `APPLE_API_KEY`, `APPLE_API_ISSUER`, `APPLE_API_KEY_PATH`) is set, before it builds the disk image, which it signs
  but doesn't notarise: the image's app would then carry its own ticket, the image still sent and stapled as above (two
  submissions; untried).
  Checks on the output: `codesign -dv --verbose=4` on the framework (Team ID, timestamp), `codesign -dvvv` and
  `codesign --verify --strict` on `Contents/Resources/x5desk-obs.plugin` (TeamIdentifier, timestamp, runtime: the
  signature that ships, also what notarisation judged; the app's `--deep` seals the plugin as resources, hashed, not as
  nested code, so the plugin's own `--verify --strict` is the check on its signature), `codesign --verify --deep
  --strict` on the app and the disk image, and the packaged app launched, as library validation acts at load (the e2e
  with `X5_SYPHON_APP=target/release/X5Desk.app`, relative to the workspace's root), and the OBS e2e on the shipped
  pieces (README's command with `X5_OBS_BUNDLE=$PWD/target/release/X5Desk.app/Contents/Resources/x5desk-obs.plugin` and
  `X5_APP=$PWD/target/release/X5Desk.app/Contents/MacOS/x5desk`; 2026-12-06 4 of 4 on both renderers), and, after
  notarising, `notarytool log` (no issues, the ticket's contents), `stapler validate` and spctl as above. An identity
  without a Team ID, ad hoc `-`, packages and verifies, but the hardened app then refuses the ad hoc framework: the
  Syphon card shows the dyld error (README, macOS). The disk image's window is laid out by Finder through AppleScript,
  which asks for Automation permission once; `CI=true` skips that, as where nobody can answer (a locked screen).
  Launched from Finder its stdout and stderr go nowhere.
- Icon: `crates/app/icon/icon.swift` (CoreGraphics, run by hand; needs Xcode's actool) renders it and writes what is
  checked in beside it: `Assets.car`, the asset catalog Info.plist's `CFBundleIconName` names (macOS 27 shows an icon
  that only comes as an icns small on a grey plate at 16 and 32 px on a 1x screen), `AppIcon.icns` for what reads no
  catalog (the dmg's volume), and `x5desk.png`, the window icon (X11, Windows; winit 0.30 takes none on Wayland, where
  the compositor would go by the app id's desktop file, which the repo has none of) and a bare binary's Dock icon.
  eframe puts egui's logo in the Dock unless given one; inside a bundle (`NSBundle` has an identifier) the app gives it
  the empty default instead, so the catalog's icon stays, rendered as Finder shows it.
- Opening files: Info.plist declares what the Library opens by extension (the system's MP4 and JPEG types also take in
  `.m4v` and `.jpe`): `.insv`/`.lrv` and `.insp` as Editor (the default rank, so the user picks which app opens them),
  `.mp4`, `.jpg` and `.jpeg` as Viewer, Alternate (offered in Open With, never their default). Finder, the Dock and
  `open` send them as `kAEOpenDocuments` Apple events, which winit 0.30 leaves to AppKit, and AppKit has nobody to give
  them to. `finder.rs` replaces that one handler from NSApplicationWillFinishLaunchingNotification, the only point that
  gets the launch's files too (AppKit installs its own handlers just before, and dispatches the launch's event just
  after), queues the paths and wakes the UI, which takes them each frame and opens the first in the Library whatever
  place shows (`main::route`: a drop on the Edit place goes onto its timeline, these never do), un-minimising the
  window.
- Quit (M4 stage 7a, `finder.rs`): a plain Quit asks first, as the close button does (the unsaved project's question,
  then the quit question, below).
  The menu bar's Quit (Cmd-Q; the table's bar, below, or winit's one-menu bar under the hook's `menubar=off`) is built
  as `terminate:`, whose end nothing can stop; `finder::reroute` (from the app creator, once the bar is up) gives that
  item a target and action of ours, which ask the window to close through its inbox. kAEQuitApplication (the Dock's
  Quit, a script's `quit`, the session's end) gets a handler of ours beside `odoc`'s: one whose kAEQuitReason (parameter
  or attribute, a type or an enumerated code) is kAELogOut, kAEReallyLogOut, kAEShowRestartDialog,
  kAEShowShutdownDialog, kAERestart, kAEShutDown or kAEQuitAll (`finder::ends`) goes on to `terminate:` at once with no
  question and no inbox: AppKit's applicationWillTerminate reaches eframe's `on_exit` (bounded, the agents' hand-back
  included), then AppKit exits; any other (none: a plain Quit) becomes the window's close. Before it asks for that
  close, while work a close would end is unfinished, the handler makes the window able to draw, on the main thread
  (`finder::close`, stage S9d, through `finder::front`, which the menus' commands that show something call alone, with
  no gate, menus' stage 3): a hidden app unhidden (the Dock's Quit reaches an app hidden with Cmd-H without unhiding it,
  and `Focus` leaves a hidden app's ordered-out window as it is), minimised windows restored (`deminiaturize:`), the app
  activated (`activateIgnoringOtherApps`). Stage 9's check by
  hand found the Dock's Quit doing nothing on a minimised X5Desk while an agent's export ran, until the user restored
  the window, when the question showed at once (Cmd-Q on a minimised window with X5Desk in front too, `quitmin` without
  the fix): the window's pass took the close and held it up, but egui on macOS hears of a minimise only through its own
  `Minimized` (egui-winit reads AppKit's state at the start alone, emilk/egui#3494), so it never restored a window the
  user had minimised, and winit's `Focus` does nothing for a miniaturised one. The pass now takes AppKit's answer alone
  on macOS (`App::logic`). eframe draws by egui's `ViewportInfo` (egui's own minimised flag, or occlusion), and after
  egui's own `Minimized(true)` (only the test hook's `min=` sends one) egui says minimised still once the user restored
  the window from the Dock, so eframe would draw nothing for good: once a pass saw AppKit say minimised, and AppKit then
  says restored, the pass sends `Minimized(false)` to put egui's flag right (winit's restore of a window not
  miniaturised does nothing). The handler's restore makes the question show at once also when App Nap stretches a
  hidden window's pass (eframe's timer, at least 100 ms; App Nap is held off while long work runs, `cam::awake`, an
  agent's renders included); what it counts is what makes a close ask (`quit::would_ask`): agents' renders and
  recording, read at the quit through the hosting's `Local::unfinished` (an agent may begin or end work while the
  window runs no pass), and the pass's side as the window's pass saw it last (`finder::ASKS`, stored by `App::logic`
  from `quit::pass_would_ask`: the user's exports, which begin in a pass, a running live output, and a project with
  changes neither saved nor dropped, the menus' stage 1; agents are never part of that word, by the function's
  signature and the store, so a pass a moment old never shows the window for agents who finished meanwhile). That
  read takes the hosting's and its host's locks on the main thread, as the pass does, none held into AppKit; a panic
  in it (a lock a host's task poisoned) is caught and counted as work unfinished, so nothing unwinds into AppKit's
  dispatch (objc2's methods are `extern "C-unwind"`). With nothing unfinished and no live output or unsaved project
  (`ASKS` false, agents idle) it leaves the window as it is, and the pass closes it unseen, as before stage S9d; should
  the pass find something to ask about after all, it restores the window itself.
  Under the hook the handler says what it did before it asks for the close (`x5desk: finder: quit: unhidden <bool>,
  restored <n>, the app activated`, or `… nothing unfinished, the window left as it is`); with the hook's `norestore`
  the pass shows nothing of a close it holds up, so a window case (`quithand`) sees what the handler alone does. A
  session's end restores and activates nothing; a test sees only that it does not go by `finder::close`: AppKit's
  restore and activation take effect after the process has ended (a temporary restore in that branch left AppKit
  saying minimised and inactive), and winit closes the windows in applicationWillTerminate, before `on_exit`. An
  event the process sends itself from another
  thread is handled on that thread (seen with the hook below): off the main thread the handler touches nothing of
  AppKit's and asks for the close alone. The hooks' presses (`askquit=`, `hide=`), events (`aequit=`, `aeopen=`) and
  minimise (`minfile=`) are performed on the main thread's run loop (`performSelectorOnMainThread`), between winit's
  callbacks as a key press or another process's event comes: the menu's `terminate:` pressed from inside an egui pass
  re-enters winit's event handler and panics. Checked by hand in stage 9 (2026-12-13), X5Desk hosting with an agent's
  export running: a logout's quit came with reason `rlgo`, quit without asking ("x5desk: quit: the session ends (rlgo):
  X5Desk quits without asking"), handed the endpoint back in 0.2 s and the window's process ended within about a second;
  the user then cancelled the logout, so its end and the time applicationWillTerminate is given were not seen. The
  Dock's Quit on a hidden X5Desk asked by itself.
- Menu bar (the menus' stages 3 and 5, `menu/mac.rs`): the table (`menu::BAR`, below) becomes the whole bar, X5Desk,
  File, Edit, View, Playback, Clip, Camera, Stream, Window and Help, built in the app creator in place of winit's
  one-menu bar (`menu::mac::install`, `setMainMenu` once: a second would add AppKit's Edit extras again), then Quit
  rerouted as before. Window is `NSApp.windowsMenu` and Help `NSApp.helpMenu` (AppKit adds the search field); Services
  takes over the menu AppKit was given first (winit's: `setServicesMenu:` changes nothing after it, and AppKit fills
  only that one). The bar is leaked, as finder.rs leaks its handler: AppKit keeps no hold on an item's target, a menu's
  delegate or a view's next responder, and a thread-local's value would be dropped at `exit`, inside `terminate:`. Our
  items target one `XodeskMenu` object (`run:`, the item's place among the table's as its tag), which asks for the
  command through the window's inbox (`inbox::Ask::Menu`), so it runs in a `ui` pass as the keymap's do; a command that
  shows something (`menu::Kind::Shows`) first makes the window able to draw (`finder::front`: unhidden, restored, the
  app activated; `fronted`, so `logic` focuses it once shown). Its `validateMenuItem:` reads the state the last UI pass
  published (`menu::state`) through `menu::enabled`, and a command on the window's content only while the egui
  window is key (a minimised window, a native panel in front or the app inactive leave it not), sets the titles that
  follow the state (Play or Pause, the shutter's words) and the place's checkmark, and keeps the shutter's state as
  titled for `run:` (`SHUTTER`), so its press is for what the user saw. AppKit disables our items in an app-modal
  session (rfd's panels: neither class implements `worksWhenModal`), so Cmd-1 under File › Open Project… strands no
  pick. Undo, Redo, Cut, Copy, Paste and Select All are nil-target (`undo:` …): a native panel keeps its own, and our
  `XodeskEdit` responder takes them for egui, between winit's view and the window (the view's `nextResponder` ours, ours
  the window; `logic` re-asserts it each pass): NSWindow answers `undo:` from its own undo manager, so a responder after
  the window never gets Undo (spike (a), with a real key window). Its validation puts the items' titles back too: a
  native panel's window, while key, titles Undo and Redo from its own undo manager ("Undo Typing"). The second keys are
  hidden items that AppKit still matches (`allowsKeyEquivalentWhenHidden`: Redo's Cmd-Y, Zoom In's Cmd-=, which also
  keeps AppKit's second key-equivalent pass from giving Cmd-= to Cmd-+). Full screen is ours too (Control-Cmd-F): AppKit
  makes an item of `toggleFullScreen:` show Fn-F, a key not every keyboard has, so one of those stands hidden before
  ours, for Fn-F alone (`menu::mac::fn_f`: AppKit drops Fn from any other item's mask, and after ours that one would be
  blanked for having the same key). Ours calls the window's `toggleFullScreen:` as it is chosen, not through the inbox:
  a press while the window moves to its Space or back finds the item off (the window not key), where egui's command
  would wait and undo the first; a held key's repeats are dropped too. The plain keys (Space, S, K, ⌫, the arrows) only
  show: set on the items of the menu that opens in `menuWillOpen:` and cleared in `menuDidClose:`, the mask always set
  too (an item with no key would take Cmd's), so AppKit never matches them and they stay the screens' (an arrow, which
  goes to the menus first, reaches a text field as before); not in `menuNeedsUpdate:`, which AppKit's key-equivalent
  search calls too. Apple's header asks for no item changed in those callbacks; by hand on macOS 27 the keys showed at
  once, the arrows still moved between menus, Space and Return picked the highlighted item, letters type-selected, and a
  closed menu matched none. A disabled item does not take its key on macOS 27 (real presses, as in-process CGEvent-made
  events; hand-made `NSEvent.keyEvent` ones behave otherwise): winit's view, so egui, gets it, where no table command
  runs (the keymap is off with the bar, `menu::native`; should the bar find no egui window, no AppKit handle, the keymap
  stays on and runs the keys the bar's disabled items leave) and a widget's own reaction is the field's (Cmd-Z in a
  focused field its own undo); Cmd-X, C and V become egui's Cut, Copy and Paste events there, which only a focused field
  or a label's selection takes. Key equivalents are AppKit's, localised by the keyboard layout (a French layout shows
  Cmd-& for Cmd-1 and Cmd-À for Cmd-0 and takes the digit row unshifted): Help's cards write each key of a row as the
  bar holds it where the localisation changed its characters alone (`menu::mac::relabel`, `menu::relabel_keys`; the
  hidden second keys too, an Austrian layout making Zoom In's Cmd-= Cmd-*). Cmd-? (Shift-Cmd-/) is X5Desk Help's, but on
  a US layout the system's own Show Help menu takes it and opens the Help menu's search, and AppKit then blanks the
  item's key; Help's row says so (`menu::HELP_MAC`). Before AppKit starts (`menu::mac::prepare`) the Edit menu's extras
  are switched off in the registration domain only (never stored, X5Desk's alone): Emoji & Symbols and Start Dictation…
  (their text comes through winit's `insertText:`, which takes text only while composing: an Emoji pick never reached
  egui's focused field, by hand), AutoFill (`NSAutoFillSystemInsertMenuEnabled`, undocumented, as found in AppKit) and
  Writing Tools (`NSMenuDoesNotAutomaticallyInsertWritingToolsItems`; not available on the Mac it was built on);
  automatic window tabbing is off (no tab items). A language switched in Settings retitles the bar at the end of the
  next UI pass (`menu::mac::retitle`: `setTitle:` only, from inside the pass); AppKit's own items follow the bundle's
  language. File › Open Recent is built as it opens, in `menuNeedsUpdate:` (`XodeskMenu` is its delegate; AppKit's
  key-equivalent search calls it too, and its items have no key), from the entries the last UI pass published
  (`menu::publish_recents`: a `Mutex<Vec<menu::Recent>>` that `ui` replaces when the Library's recent list, or whether
  one of its files is there, changed; both sides on the main thread, so the lock never waits), again only when they
  changed or the language did: a file's item each (titled by its name, as macOS's apps do, two of one name told apart by
  their folder's, `menu::recent_titles`; off while its file is gone, as the Library greys it), a separator, then Clear
  Menu (alone and off with no file). Their tags lie above the table's (`RECENT_TAG + n`, `CLEAR_TAG`), which `run:` and
  `validateMenuItem:` read first; a file's `run:` carries the mark of the file its item was built for (`Cmd::Recent(n,
  menu::mark(path))`), so the file opened is the one the user saw, wherever the list has it by then (`menu::pick`), or
  none. Help's search and VoiceOver find them as any item. While the project has changes not saved the window is marked
  edited, the dot in its close button (`menu::mac::unsaved`, from `App.modified` at the end of a UI pass). A video plays
  on while a menu is open (by hand: frames kept coming).
- Tests: `video`'s `tests/mac.rs` round-trips synthetic pictures through encode and decode (H.264, H.265, Main 10,
  RTMP's low-latency settings) with key requests, checked with `ffprobe`; `cbr` checks the rate within 10 % at 100 ms
  and 1 s and no filler, `renew` an invalidated session (`Encoder::invalidate`, a hidden hook), `hardware` every
  export preset on the media engine and no software H.264 at 8K. `tests/mac_decode.rs` decodes hand-made H.264
  (`video::check`'s streams in Constrained Baseline, I_PCM, one luma value per picture): a failed picture concealed
  with the one before, never the slot's old content or a pre-restart picture; the gate; scaling lists cut short or out
  of range rejected. Vulkan-only tests are `cfg(target_os = "linux")`. Test tools that read `/proc` (the RTMP
  listeners' readiness) use `lsof` elsewhere; `PR_SET_PDEATHSIG` is Linux only.
- Syphon tests (each fails without the framework, naming `packaging/macos/syphon.sh`): live's `syphon` in process, on
  a test thread with no run loop (Syphon's messaging needs none): a 1920 × 1080 pattern with a frame counter and a
  moving bar, each of 35 frames read back exact, the right way up and the one just published, one frame notice a
  publish (a client connecting to a server with a surface hears of it once first: waited for), a 'BGRA' surface,
  `hasClients` false, true, false, two clients, `clear` zeroing the surface a client kept with server and client kept,
  `retire` clearing it, a stop with a publish in flight; `stop_in_flight`: 300 servers each dropped 0 to 1.2 ms after
  a publish, every core busy. The app's `syphon` (the hook's servers through a client in the process: nothing drawn
  without one, the view's frames in order at the clock's rate, a second X5Desk with the same names refused, Stop
  clearing the kept surface and keeping the servers, Go live on the same ones, the card switched off retiring them
  live or stopped, the lock's file gone), `syphon_bg` (Transparent and Blur as a client reads them), `syphon_card`
  (the card's lines, with the framework or without, its notes only while it is on, the PipeWire camera's naming no
  OBS plugin) and `sylock_dir` (the lock's dir the user's own). `tests/syphon.rs` (`harness = false`: its main
  thread pumps the run loop the framework's directory hears on, `syphon::Dir`; models of OBS 33's source follow what
  it posts; it reads libtest's arguments as one test named `syphon`: a filter it doesn't hold, `--skip syphon` and
  `--ignored` skip it, `--list` lists it): `pattern` (the binary again as a publisher, 20 frames exact in lockstep,
  cleared before the retire), `quit` (the hook app on a synthetic recording, found through its main run loop, the same
  servers past both marks while watched, its quit clearing what the models keep, then retiring, its lock's file
  removed) and `kill` (SIGKILLed: the models keep the frozen frame; relaunched, twice, they take the servers made again
  at a mark, whose frames equal the app's grabs); about a minute, the app's window four times;
  `X5_SYPHON_APP=<binary or .app>` (relative to the workspace's root) runs it on another build, the signed bundle too.
  The synthetic picture is plain grey: channel order and orientation are the pattern's to prove.

## App (`crates/app`)

- One eframe window on `video::Gpu` (`WgpuSetup::Existing`), in the redesign's Darkroom look (`theme.rs`: its tokens as
  egui `Style` / `Visuals`, which every screen picks up, plus colours for what is drawn by hand; selected text on a
  colour of its own, `SELECTED`, while the picked button of a set, which egui fills alike, keeps the lines' (`Buttons`,
  through egui's `experimental` widget styles); Inter 4.001 and JetBrains Mono 2.304 compiled in from
  `crates/app/fonts/`, each weight a family of its own through the variable fonts' `wght`, egui's fonts behind them for
  symbols and emoji). A rail of places (`main.rs` `PLACES`; the design's stroke icons, SVG path data drawn by
  `theme::icon`) switches screens; until the redesign's later stages merge them, a place with two screens has a switch
  at its top, and a place opens the screen it showed last: Library (the browser of the X5Desk folder, the export folder,
  the recent list, the camera's album and a mounted card; the open item in its place, with a way back), Edit (the
  editor, its inspector's tabs Clip, Reframe, Colour, Audio and Effects), Camera (one screen: the header, the live
  preview, the panel's faces shooting, the camera's details and connecting), Stream (the source cards, the preview as
  sent, the output cards RTMP, OBS source, Syphon (macOS) and PipeWire camera, one Go live), Activity (one list,
  `activity.rs`, of the camera worker's queue by item, `Cam::rows`, the exports, `Exp::rows`, and the agents' jobs,
  `activity::Agents` in `activity/host.rs`: the MCP host's files, `mcp-jobs`, `mcp-renders`, `mcp-downloads`, read with
  mcp's loaders whenever they change, one host's jobs of one ms as made (`job::seq`, as `job_list` orders them), its
  `mcp-downloads.lock` telling whether it runs, its `job_list` once a second only while Activity shows an unfinished
  agent job, Cancel as its `job_cancel` once the connection answered (none goes into the backlog of a host that does not
  serve yet), over the window's own connection while the window has a host (`activity::Own`, `mcp::window::Local::way`:
  client `window`, whose job tools no tier turns off and whose `job_list` is not logged), none between the window's bind
  and its host (its socket is read by nobody yet: a Cancel waits), else over a non-electing endpoint connection, changed
  over within a second (the way read before the lock: the window stores its host after its attach took the lock, so a
  Cancel kept for it is not failed as no host's); All, Downloads, Exports, Agents, the Agents filter with the window's
  Agents header above the list while it has a hosting (`activity::head`, stage 7b, below; All shows only that agents are
  paused, with Resume); Running, Waiting, Finished today, Earlier; the side panel: the folders, the disk's bar, the
  camera's downloads, agents; running and waiting jobs of all kinds counted on the rail), Settings
  (language, download folder, default export preset, audio output of the player and the editor's preview, thumbnail
  cache, Graphics with GPU to use (`Prefs::gpu`), client id, AI agents (that agents work through the open window and
  share its camera, and who hosts them now: a line from `Hosting::state`, `settings::hosts`, or why the window hosts
  none, with Take over now while it waits and Retry after a failure; that its Auto-connect also reconnects an agent's
  session; the tiers read as a host reads them, `config::Watch::host`: a tier name this X5Desk does not know, a later
  one's, left off, named on the card, and kept at the line's end when a switch writes the `tiers` line, as `X5Desk
  mcp enable` writes it, through `config::set`; the Player row (M4b), with a warning in amber while it is on that an
  older `x5desk mcp` leaves it off, or from before M4 enables no tier; the Claude Code line from
  `mcp::cli::claude_code`);
  `settings::Prefs` keeps them in `<config>/x5desk/settings`, with the Export sheet's settings as last left,
  `export.<key>` lines, absent until the user exports with one changed there (`Exp::kept`; Cancel, the close button and
  Escape put it back with the settings, range and folder as the sheet opened with them, `Sheet::was`; a timeline's or an
  effect's sheet keeps only what the user changed in it, `sheet::merge`; one table, `settings::vals`, turns a `Set` into
  lines and back; a missing or unreadable key keeps its default, a preset whose format the lines changed reads as
  custom, `Set::settle`), and the editor's wind filter and denoise for new projects, `editor.<key>` (`Editor::last`),
  and the export folder picked last, `export_dest` (`Exp::picked`; taken at start while it is a directory), and the
  text's locale, `lang` (a tag of `l10n::LOCALES`; none: the system's), written at the end of the frame in which one
  changes, once a slider is released and no sheet is open; the range, view, subject and stabilisation come with each
  clip, and a blur the player previews adds to the user's) and Help (by the rail's places: every place's keys from
  `KEYS` and from the menus' table, `menu::help_rows`, which gives the Edit card's Undo and Redo and the Keys page's
  Menu commands card; a page per place of headed paragraphs with its keys beside them, About with the licences of the
  models and the fonts in the design's table). Under 530 points of window height the rail shows icons only, the names as
  tooltips. The logo at its top is a picture on macOS, left out in such a window; on Linux and Windows it is the menus'
  button (the logo's popup, below), smaller there. The camera chip at its foot shows the link and battery on every
  screen, the battery in the danger colour at 20 % or less and not charging (`camera::low`).
- One module per screen: `library.rs` (`browse.rs`: the browser's sources, tiles and details; the album through
  `camera::Cam`: `items`, `have`, `thumb` / `drawn` on a `camera::Shelf`, `download`, `delete`, `fav`, `file`, `source`,
  no copy of its logic; the local folders looked at every 2 s on a thread with the recent list's files and the editor's
  media, each file's trailer read once per size and mtime, grouped by `album::group`, a file without one dated by its
  mtime; local thumbnails from trailers, lens file then proxy, or a decoded photo, on a thread, in the thumbnail cache;
  a plain export has none; Grab still's job, `Library::shot`, confirmed over the player's picture by `viewer::toast`;
  `agent.rs`: the Viewer's player as agents drive it, "Player for agents" in Agents) /
  `player.rs`, `photo.rs`, `movie.rs`, drawn as the Viewer (`viewer.rs`: the side panel, the View section, seek bar,
  transport, overlays and the Darkroom controls they use; `player::Lens` and `Eye` for the lens presets on edit's
  projection axis, `Eye::view` giving the projection that `Spec.view` carries into exports); `editor.rs` (the Edit
  place; `deck.rs`, `sound.rs` with the timeline's waveforms `peaks` / `Waves`, `thumbs.rs` with the Media list's rows
  `Rows`, `doc.rs`); `lab.rs` (the effects on crate effects, drawn as the editor's Effects tab: `Editor::spec` hands it
  the selected clip's recording and source span, its range until changed; main hands it the editor's, else the Viewer's,
  finished tracking and auto framing runs of that recording); `export.rs` (`sheet.rs`: the Export sheet every Export…
  opens, an `egui::Modal` over the screen it came from, which takes no keys meanwhile: `Exp::open`, `open_tl`,
  `open_lab`; its estimate (`size_text`, the audio's part said) the size at a constant bitrate plus the audio as written
  (the source's AAC rate when copied, `ABR` when the wind filter or denoise mix it or it is 360° audio,
  `export::copied`, a timeline's soundtrack through
  `export::plain`) over the length, the folder's disk's free space through `media::part::avail`, a time only from an
  export with the same `Key` finished in the session; a flat export of a clip following a tracked subject can replace
  its background (`Set::bg`, the sheet's Background row): `effects::Matte` per frame, the crop around the subject's box
  (1.25×, 192²) into PP-HumanSeg within the frame (`export::Fx::sub` submits the frame and the crop first), the person
  region joined to the box's middle kept without filling enclosed gaps, a colour guided filter on 384² cells, smoothing
  along the track that lets a newly opened gap clear at once, a colour, still or blur (σ as a share of the height)
  composited in linear light; track gaps up to 1 s bridged, other frames background only; `activity.rs`: the queue in
  Activity's rows, `Exp::ui`; `agent.rs`: the agents' engine); `camera.rs` (the Camera place's one screen, `Cam::ui`:
  the header, the not-connected state and the panel's faces, `Face` Shoot, Info and Link, `Pane::face` for the `camera=`
  hook, drawing `capture.rs`'s `Capture::picture`, `shoot`, `webcam` and `facts`; `Cam::rows`, `act`, `clear`, the
  downloads as Activity's rows; `Cam::cmds`, `queue` (read only), `auto`, `Capture::cmds` for the window's agents'
  host (M4; `Cam::tee`, `Capture::tee` in tests only; `Cam::new`'s `defer`: the takeover defers the worker's connect;
  `Up::Acted` ignored); its worker, `cam::camera`, connects in this order: identity, settings, capture status,
  then the clock's two WRITE_SETTINGS on every USB and Wi-Fi connect, not waited for: polled in its tick; once both were
  answered, a refusal too, the settings are read again, so the Clock row shows the clock as the camera has it (set, even
  when only the zone was refused); not when an answer never came or came garbled (timeout: READ_SETTINGS would hold the
  worker; link lost; undecodable reply); then the connect note and a low-battery note come; a refusal or timeout adds an
  error note and the session stays; then the capture worker's tap and the listing; Sync time takes the same path; at
  quit only the running download's end is collected (`dl::end`), nothing new starts; a link lost says the camera
  disconnected and why (`camera::lost`: it stopped taking data, nothing came for 30 s, it left USB), and a download it
  cut waits queued with that (`dl::GONE`) until it starts again; the running download's rate is an exponential mean
  (3 s) of its 500 ms samples, so the time left Activity shows follows the speed without the samples' swings;
  `cam`'s `album`, `dl`; `disk`: a
  mounted card found through the mount table and the sysfs product string, listed with one trailer per item (its first
  file, an AEB shot's per bracket, whose group joins them; empty files left out), imported as `file://` download
  entries; the bar takes U-disk mode from a mounted disk of the camera's own, else from the scan's `Plug::Disk`
  (`070a:4027`, also the first seconds of app mode); an X6 in app mode (`Plug::X6`) is named as such, not connected;
  `bt.rs`: Connect over Wi-Fi in one click (`Cmd::Go`: what the system wants allowed first (`Wlan::allowed`: macOS's
  Location permission), scan, connect, pair, the access point, this computer's join through `ble::wlan`: NetworkManager
  over D-Bus, a volatile profile without a default route; CoreWLAN on macOS; the end of the camera's session brings the
  network before back) and the same steps one by one; the scan row says when Bluetooth is off or not allowed, macOS:
  System Settings > Privacy & Security > Bluetooth); `capture.rs` (worker `cam::capture` on the camera
  session through `camera::Tap`; its reports carry the session (`Tap::sid`) they belong to, and the screen drops those
  of an earlier one; the shutter sends a photo, or the start or stop its button shows; `cam::conf`: the `/CONF` model
  and its wire values, the lists of what ran on an X5, which the screen marks untested when not in them; `cards`: the
  modes as cards, `pick` and `fits`: which show (two rows at most, one when the shutter and the mode's main settings
  would not stay in view, the current mode always), `rows`: the mode's settings, `MAIN` first, the rest under More
  settings, `words`: the shutter's label and what fits; `feed.rs`: live preview decode thread, pictures handed over
  under one lock and taken as they fall due, paced on the camera clock from the slowest of the last 32 deliveries, IMU
  levelling; after a loss on the link (`camera::Tap::lost`, counted before any later packet is sent), the video queued
  and the rest of its GOP are skipped to the first IDR sent after it (`Gate`), the last good picture held; from 2 s
  without a video packet (`Feed::stale`) the picture says it is the camera's last one and its Live chip loses its green
  dot, until the link gives up; `webcam.rs`: Webcam Mode via `media::uvc` + MJPEG; `replay.rs`: link's simulated camera
  streaming a recorded preview, every loop from its first IDR (leading packets stamped 0 are sent again a frame apart),
  remembering a mode switch and a capture's start and stop; `mute`, the `chold` hook's, answers nothing; `cdrop`, the
  `cdrop=` hook: the camera stalls, leaves the bus and comes back as a disk); `live.rs` (the Stream place, `Live::ui`:
  the header with Go live, `Sh::live`, the source cards, the preview as sent with the source's own `Eye` and the
  player's Follow a subject through `player.rs`'s `hand`, `boxes` and `hint`, the output cards with `states`; the output
  thread starts and stops each output as `outs` asks, switched on and live, in `Outs::apply`; `live/follow.rs`: a
  `Follow` per pick on the live preview or Webcam Mode, its thread drawing each new picture of the source
  (`Source::aim`: its view, picture number and size) as an equirect and stepping the tracker with `ai::MODELS` taken per
  step (`Models::try_with`; held by another job, it waits), the direction smoothed causally (half Gaussian, σ
  `ai::SIGMA`) and set as the source's view; ended by its source (`aim` None) or by the Stream place (another source,
  Stop), never waited for; locks models → GATE (shared, the draw) → source, BURN for the networks; the background behind
  the followed person on OBS's view source (`Bg`, `Bgo`): `Source::subject` (the Player's tracking run's box at the
  frame drawn; a live follower's sample kept by the source, `Source::followed`), a `live background` worker running
  `effects::Matte::split` on a recent output frame under BURN and publishing the mask, each frame's `effects::Fit` on a
  copy of the ring image (transparent: straight alpha in the AB24 frame; macOS on the view's scratch, so in the plugin's
  BGRA frame and in what Syphon copies alike; or blurred) drawn back by `Conv`'s RGBA pass before its release (macOS:
  before the plugin's convert and Syphon's publish), never waited for, frames before the first mask as drawn; while it
  applies, the Stream place's preview shows that frame (`Bgo.pic`: Transparent over a checkerboard through `Conv`'s
  `chk` pass, or blurred) and its chip says which output it shows (`lead`: as sent to OBS, to RTMP, or as sent); a
  follower waiting for the models draws its box and tag dimmed (`follow::DIM`); sources `live::Pick {Player, Preview,
  Webcam}`; `live::Source::tick(at)` takes the tick's scheduled `cam::mono` time: CLOCK_MONOTONIC, on macOS
  CLOCK_UPTIME_RAW, OBS's `os_gettime_ns` on both; `live::Source::audio` hands each AAC packet with the time it started
  playing, and after a jump, `live::Tap`'s seek, loop or stall over 0.5 s, first the packet before, unheard, on which
  the outputs' decoder restarts, `live::hear`, as the player's does; the webcam's microphone an empty one at a new
  encoder or after a second of packets dropped; the outputs' decoder restarts too where another source's packets follow,
  none decoded on another's overlap); `export.rs` (an output name is numbered past one on disk, a dangling
  link too, one whose `.part` a job in any process is writing, and one a queued job will write, `media::part::free`; a
  clip's job built by `span` and `clip_job` and named by `stem_tag`, which the agents' engine `export/agent.rs` shares,
  so both build the same job; `Keep::video` runs it through `export::run_into`, `Task.dest` a reserved `.part`'s place,
  M4) with the `photo.rs` and `movie.rs` viewers (`movie.rs`: plain videos such as our exports or B-frame MP4s, NV12 or
  P010 to RGBA through BT.709 limited range); `ai.rs`; `settings.rs`; `help.rs`; `l10n.rs` (the text people read, by the
  active locale: US English source strings are the keys into compiled-in catalogs, `locales/<tag>.txt`, parsed once on
  the first lookup in another locale; `t` returns the catalog's `&'static str` or the source, nothing allocated; `tr!`
  fills named placeholders after the lookup, `trn!` picks the count's form, `tx` matches a camera note against the
  catalog's templates; the Darkroom parts look their own labels up; `LOCALES` lists tag, name, catalog and `Dates`
  (templates of a day, a time with and without seconds, a short day with its time, with its year, a long day to the
  second; weekday and month names and AM / PM from the catalog; `library::browse`'s `form` and `clock` fill the active
  locale's); `pick` takes the Settings choice, else the system's preferred languages, `system` per OS); `gpu.rs` (the
  process's one GPU setup, the window's and the MCP server's: below). Work runs on the threads in PLAN.md §2; the UI
  thread only reads the newest state and draws.
- GPU choice: `main` takes `--gpu <which>` / `--gpu=<which>` (mcp's `cli::value`; the last one counts) out of the
  arguments, wherever it is, before the MCP dispatch, and sets `video::PICK`, which every `video::Gpu::new` of the
  process then opens: an index in the list, else a case-insensitive part of one adapter's name (none or several: the
  error, with the list; in the window's process before any window). Everything on the GPU follows the one device:
  decode, encode, stitching, burn (`stitch::attach` on its adapter; its cache dir keys on the adapter), egui's surface
  (`WgpuSetup::Existing` with it). An MCP host hands it to its `gpu-check` child as `--gpu=<which>`. `--gpu list` prints
  `video::gpus` (index, name, driver, H.265 / H.264 decode and encode from the queue families, wgpu's high-performance
  adapter marked the default) and exits. Without the flag: wgpu's high-performance adapter (as `request_adapter` picks
  it) while it comes up; when its device doesn't open, or it fails the self-test in a child (a step with an error, or
  the child crashes, hangs or ends without an answer on it; an MCP host's before its first job, the window's at every
  start before its device opens: `export::agent::Check`, none passing: the window starts anyway, Settings' Graphics
  says "GPU check failed"; either way `gpu::CHECK` (`gpu::Failed`) has an alert say it once (`Settings::alert` →
  `settings::alerts`, after a lost GPU's: the GPU passed over and why, Keep using this one or Always use this one;
  none passing or `--gpu`'s, OK)), the next adapter in wgpu's rank, said on the window's
  stderr and in Settings' "Passed over" row, and in an MCP host's GPU-up log line and `status`' `gpu.passed_over`. A
  `--gpu` choice is never replaced; with `--gpu`, a crashed, hung or exited self-test child is retried on the schedule,
  as before. Without the flag the window takes the GPU picked in Settings (`settings::pick`: the settings file's `gpu`
  line, a hook's `prefs=` file, matched by exact name against `video::names` and set as its `--gpu` index; not present:
  said on stderr, Automatic; set with `video::PREFER`: tried first, the others after it in Automatic's order (`place`)
  when its device doesn't open, said on stderr and in Settings' Passed over row, the pick's card and Automatic's; a
  failing `--gpu` still stops the start), after the MCP dispatch: an MCP host's GPU is its `--gpu` alone, since listing
  the adapters loads the drivers. `video::list` gives Settings each adapter's info and codecs without a device;
  `--gpu list` prints it.
- GPU setup (`gpu::open`, once per process): the device (`video::Gpu::first` over the adapters `take` accepts: the
  window's all, an MCP host's only the one its child passed, by name, vendor, device and driver), burn's cache dir
  (`stitch::cache`, before burn attaches: else cubecl keeps it under its Target root, an MCP client's project's
  `target/`), burn attached (`stitch::attach`, first, as cubecl installs its own error handler then), the error policy
  (`gpu::Policy`), then `export::locks(&GATE, &BURN)`. The window's policy is `Panic(marker)` (`errors`, below; a panic
  in the attach ends the app; `errors` installs a device-lost callback, replacing cubecl's, and before a panic polls
  once, `fault`; either writes `gpu::Lost` beside the settings file; at the start `main` reads it without `--gpu`,
  `gpu::ask` decides from the Settings pick or Automatic's adapter, `video::infos`, `gpu::open`'s `take` leaves the lost
  adapter out, and `Settings::alert` / Graphics show it); a headless host's is `Log` (Agents): each uncaptured error
  logged and counted, never a panic (the handler runs on whatever thread made the failing call, a lane's or a tokio
  worker's, in the process that holds the camera), an out-of-memory or internal one making the GPU suspect, a panic in
  the attach an error (RAFT off). wgpu hands a lost device to no handler and cubecl only logs it (its device-lost
  callback stays: replacing it blinds burn), so a headless host also installs a `log` logger (warn and up into its
  `gpu::Watch`'s sink, the newest host's log, 20 lines a minute), and cubecl's line "the wgpu device was lost" makes the
  GPU suspect.
- AI (`ai.rs`): `ai::MODELS` loads one `track::Ai` per run and device on first use (warm-up: the tracker and the
  detector at every batch size, one network call at a time under BURN; re-identification runs no network), shared by
  subject tracking, auto edit and every privacy pass. Subject tracking sets `Tracker::fps` from the clip
  (`effects::Clip::meta.fps`); its directions are in the frame of the track's stabilisation and are turned into any
  other frame with `Track::turn` / `ai::rots`. The player's pick (`ai::pick`, on a thread per search like the privacy
  preview): armed on a paused frame, the detector's people and animals (`track::alive`) over `track::sphere()`, keyed
  by frame and stabilisation and boxed in any projection (`ai::outline` through `export::proj` / `px`, cut where a box
  leaves the projection, on both sides of the equirect's edge). A click's direction (`export::ray`) takes the smallest
  of those boxes that holds it (`track::at`, `Ai::pick`'s rule); off them `Ai::pick` searches crops of 90° and 30°
  around it (a far person the sphere's 100° tiles miss; its 90° crop of a subject low down reaches into the nadir
  zone, where a box over the subject and the camera's carrier can win, which is why a boxed one is taken as shown).
  The detection, class and all, is the subject `Player::track` starts, as a drawn box's is (a known class skips the
  run's class detection). Auto framing (`Track::framing`) is auto edit's pass (`ai::scan`: the
  direction of travel, then the detector over the sphere every 10th frame into `track::Framer`, with the stitch
  rotations as the camera body's frame, which tells the camera's carrier, and where the travel estimates move) over
  the whole clip, its path a `Track` of its own (`auto`, no samples) that the player's follow view, `Spec::follow` and
  the editor's keys take as they take a tracking run's; the agents' lanes run it from `Job::pre` (`Hold::Frame`). The
  same detections, turned into the travel's frame (`Framer::fwd`, from the forward view's poses), give the vehicles
  overtaking close by (`Framer::passes`, linked on their own): the run keeps them (`Track::passes`) for the effect
  Passing Vehicle (the editor's run of the recording, else the player's, as the subject effects take a tracking run),
  auto edit scores them (`Sig::Pass`).
  Auto edit keeps a highlight around each highlight mark (`effects::Clip::marks` into `Scorer::marks`); the player's
  seek bar and the editor's clips tick them in white on a halo (`player::MARK`). The tracking band and boxes, the
  player's and the editor's, take three looks (`ai::look`: followed light grey, missing dimmer and dashed, lost the
  danger red; the finer state in the band's tooltip, `ai::named`).
  The privacy blur also covers editor timelines (one face pass per clip) and Effects passes (before the effect). The
  privacy pass (the export's `Keep::privacy` over `export::privacy_pass`, the player's preview `ai::privacy`) finds
  faces and/or licence plates every 3rd frame, each linked by a `Hide` of its own (with plates, each searched frame
  also searches half of the horizon ring, `track::plate_ring`, the halves alternating; the plates only it finds, none
  wider than 4.5°, link into tracks of their own, `Hide::ring`; a frame grab's or a still's one frame is judged as a
  photo's, without it); with plates it stitches 7680 wide
  and finds faces there too, else 3072. It searches a stitch levelled by the gyro's gravity, as its crops are upright
  in the equirect (`ai::level`): the export's own poses when they are level (horizon, direction, forward), else
  (stabilisation off or free, whose horizon tilts with the camera's mount, about 60° on the scooter rides) the horizon
  lock's with the export's rolling-shutter term, so that the two stitches differ by a turn per frame, which takes the
  regions into the export's frame (`Region::turn`; `Region::up`, which both blurs follow). Without an IMU record,
  stabilisation off searches its own stitch. `Keep::privacy` holds `ai::MODELS` for the whole pass (`Hold::Pass`); the
  agents' lanes run the same pass from `Job::pre` (Agents) and hold the models per searched frame (`Hold::Frame`,
  through `Models::with_stop`, whose wait for them sees the job's stop), so the other lane waits out one detection,
  not a pass. `Models::trim` drops them when nobody holds them (an idle MCP host's trim). The player's Blur faces and
  Blur license plates previews carry into the export (`Spec::faces`, `Spec::plates`).
- New Sky in the Effects tab (`effects::Sky`, its maker in `lab.rs`): EfficientViT-seg B1 (ADE20K, Apache-2.0,
  `effects/models/README`) runs on six 120° tiles fixed to the world (`track::ring(6, 120, 35)` around the world's up),
  each frame's directions turned into the world's by the stitch pose and the gyro (`Clip::world`, the first frame's
  heading taken out). Its sky probability goes into a 1024 × 512 equirect of the world, mixed into the last (half-life
  0.1 s); a guided filter with the frame's colour as its guide fits its edge to the frame (the probability steepened
  about ½ threefold, coefficients over 21 × 21 mask pixels, applied to the frame's own pixels); the panorama (a picked
  JPEG / PNG equirect, or `effects::gradient`) is sampled at the world direction, so it stays put as the camera turns,
  scaled per channel towards the replaced sky's mean colour (`Sky::tone`, smoothed with a half-life of 1 s). The network
  for frame k runs at frame k + 1 (it reads the frame the hook's encoder makes): the maker stitches the range's first
  frame and pushes it once before the job, so the first frame has its sky; afterwards the mask is a frame late, the
  world frame taking the camera's turning out of that.
- Editor projects are edit's JSON plus a top-level `"x5desk"` object (overlays, denoise, wind filter, stabilisation). A
  clip's look (one of fx's looks by name or a `.cube` path) and colour adjustments (per clip `"adjust"`: the
  `fx::Params` fields that differ from the defaults) live in edit's clips; a file from before per-clip adjustments holds
  the timeline's in `"x5desk"."adjust"`, which load onto every clip without its own. The Colour tab's sliders edit the
  selected clip through edit's log without `changed()` (playback goes on). Denoise runs in the export
  (`export::Edit::denoise`) as in the preview: `media::denoise::Stereo` after the time-stretch, its delay dropped. The
  undo history interleaves edit's log with steps for those extras; a drag that ends where it started leaves both as they
  were, the steps undone included. The player and the editor share one RAFT worker for paused frames (`player::still`);
  the player's RAFT seam on played frames has a worker of its own per source (`player::Seam`).
- `clip::Video` (the player's, the editor decks' and the movie viewer's video) numbers frames in presentation order
  (`times` ascending, `Pic::k`). With B-frames the media thread holds a decoded frame back until those shown before
  it are queued, and a frame's release stops below the lowest decoder frame of the frames after it (`Pic::r`): a
  ring's release is one timeline in decode order. A seek starts at the last sync sample at or before the target in
  decode order that is not shown after it (an open GOP's leading frames need the GOP before). A seek that restarts
  decoding there (`Plan::Go`) calls `Decoder::restart` on each decoder: the restart's leading frames (a CRA's RASL
  frames, those before an H.264 non-IDR I picture) show before it, below the target, and their `Error::Skip` is no
  frame, no error. A clip whose first sample has leading pictures the decoder skips (a stream copy cut at an open
  GOP's CRA or non-IDR I picture) leaves those samples out of its frames (`times`); the media thread still hands them
  to the decoder. A clip's decoders get as many ring frames as reordering keeps decoded for a consumer holding one
  frame (2 without B-frames, 4 for libx264 `-bf 1`, 7 for its defaults) plus 2 to decode ahead (`Decoder::with_out`).
- The editor's viewer redraws only from decks bound for the current edit (`schedule` runs before each redraw); while
  the playhead's frame is still decoding (seek, cut) the last picture stays. For a frame it takes the deck holding
  that frame (no seek pending) first, then one a few frames before it (decoding on), then any deck of the file
  (seeking).
- Timeline drags (clip move, trim handle, speed key, volume point, view key) name their target by index: an edit that
  is not the drag's own ends the drag first, with its undo step (`Editor::halt` from `ed`, `begin` and `changed`; the
  drag's own edits go through `Editor::own`). Escape cancels a clip move (a drop is a release). A timeline that gets
  shorter keeps the playhead on it. Inspector slider drags (Hold, In / Out, Speed and its keys, Intensity, the Colour
  adjustments as one, Volume and its points, music Gain and offset: `Editor::slide`) are editor drags too
  (`Drag::Slider`): another edit ends them with their undo step, and the end egui reports for them in that frame
  edits nothing; a slider drag whose widget went away ends a frame after the button's release.
- Audio output: the device picked in Settings is looked up off the UI thread (`settings::output`:
  `media::audio::device` on a thread per pick; a caller waits while the newest pick's lookup runs, so it is never
  called on the UI thread; a lookup that panics still counts as done, through a drop guard). The player opens its
  audio on it with `media::audio::Player::open_on` (a stream that fails to build or start, an `io::Error` holding a
  `cpal::Error`, falls back to the system default; any other error, such as no AAC track, one the decoder refuses (a
  layout in a PCE) or no device, gives the silent clock), and the live outputs follow the player's clock. The editor's
  preview plays on it through cpal directly (`editor/sound.rs`): its stream is looked up, opened and closed on the
  sound's own thread, one stream at a time (`sound::DEV`; a Sound dropped during its mixer's setup opens no more files),
  and its clock holds at the start position until the device plays.
- Disk work stays off the UI thread: the Settings screen measures and trims the thumbnail cache on a thread of its own;
  the Downloads list takes whether an import waits for its card from the camera worker's mounted volumes, and an import
  whose card is mounted without its file fails ("not on the card"). The Library looks for the files of its Recent and
  Downloaded lists and of the editor's media on a thread every 2 s, greys out the ones not there (on a card that is not
  mounted) and keeps them out of the editor's media, until they are back. The download queue file is written only when
  its text changes. The library search (`library/find.rs`, made on the search box's or the tag filter's first use)
  embeds, on a worker of its own, one item at a time, a query before the next: the recordings of the browser's local
  sources (the X5Desk folder, Exports, Recent; a few sync frames each, decoded and stitched level, unchanged), their
  photos (the equirect scaled by a whole factor to at least 2048 px wide, `photo::shrink`; an `.insp` the app can't
  stitch by its trailer's thumbnail) and the album's items with no file here (camera or card) by the 320 × 160 thumbnail
  the camera worker fetched for the browser: from the thumbnail cache, else as `Cam::sink` hands it over, no requests of
  its own; a downloaded item's file takes over once embedded; an AEB shot once, by its first bracket. Through crate
  track's TinyCLIP on the app's models (`ai::MODELS`, `GATE` around the decode, `BURN` around the network), kept per
  file or thumbnail in `<cache>/x5desk/search`, the kind in each name (recordings' unchanged, `… photo 2048`, `… thumb`
  with the serial or `card`, the first URI, size and date; never trimmed: 32 kB a recording); tags and near-duplicates
  are worked out on the UI thread from those embeddings, and `library/browse.rs` ranks the entries (an item listed by
  several sources once, a camera twin with its local file; names holding the words first).
- Config: every save to `<config>/x5desk` makes that dir owner-only (`cam::dirs::private`), also when it exists
  already; the `live` file (stream key) is 0600. A stream key in the RTMP URL (key field empty: the last path
  segment after the app, trailing '/' ignored as `live::rtmp::Rtmp::start` does, whitespace around the URL trimmed by
  the app first: `live::dest`, `live::mask`) is drawn masked and handed to `live::rtmp` as the key, never inside the
  URL. `Rtmp::start`'s errors quote the URL without the key; given no key and no segment after the app, it fails with
  "no stream key", quoting the server only (`<scheme>://<host>[:<port>]`).
- Device policy (`main.rs` `GATE: RwLock`, `BURN: Mutex`, handed to crate export by `gpu::open`): the app's own
  submitting threads hold `GATE` shared around each piece of GPU work (live output thread per pass, RTMP encoder per
  frame, export threads and decoders, photo exports, the MCP engine's lanes and its probe; macOS: `clip::Video`'s and
  the live preview's decoders around their copies, `Decoder::gated`); threads whose work runs through burn (RAFT
  worker, the AI models, effects's person and sky networks) hold `BURN` for a whole job instead. Lock order: GATE is
  dropped before BURN is taken; BURN never nests. A new submitter takes one of them. A headless host has no surface, so
  its GATE never has a writer; its two lanes' RAFT flows take turns at BURN (a RAFT still waits out an export's first
  kernel compile).
- burn's cache: burn keeps its device measurements and autotune results (burn feature `persistence`) in a slot of
  `<cache>/x5desk/cubecl/<vendor>-<device>` (`stitch::cache(Option<&Path>, &Adapter)`, which `gpu::open` calls before
  `stitch::attach`; the first call wins). Apart per GPU model (PCI ids, e.g. `10de-2684`; where both are 0, as Metal
  reports them for every adapter, the name after them, e.g. `0000-0000-Apple-M4`): cubecl 0.11 files autotune
  picks under the device's index in the process (`device-101-0-wgpu<spirv>` on every GPU), so a shared dir ran the
  Radeon's picks on the RTX 4090, where its pick for RAFT's f16 convolutions (`simple_sync_cmma`, 90112 bytes of
  workgroup memory, the 4090 has 49152) panics instead of being tuned away. A real MCP host's in
  `<cache>/x5desk/cubecl-mcp/<vendor>-<device>`, apart from the window's slots (so neither takes the other's warm one)
  and warm across sessions. Test-hook runs (the app's `X5DESK_TEST`, `x5desk mcp` under `--sim` or `X5DESK_TEST`) share
  `$XDG_RUNTIME_DIR/x5desk-cubecl` (the temp dir without it), so they start warm too, if it is a dir of this user's, not
  a symlink, that no other user can write to (`cam::dirs::mine`, made 0700 when missing); any other burn user (tests)
  gets cubecl's own root from `stitch::attach` (`target/environment` of the outermost Cargo workspace above the working
  dir, else the user cache dir), each per GPU model the same way. A slot is the first `<n>` (made 0700) there whose
  `lock` the process can `flock`, never through a symlink another user planted (the lock made with `O_EXCL`, else taken
  only if `lstat` shows a plain file): cubecl-environment 0.11's database (turso 0.8, experimental multi-process WAL)
  loses acknowledged writes, reads corrupt pages and panics when processes share it. The lock goes with the process
  however it ends, so slots are reused and never outnumber the processes that ran at once (nothing trims them). With no
  dir (a hook dir refused, neither `XDG_CACHE_HOME` nor `HOME`) or no slot locked (no locks on that file system, no
  write access), cubecl's root is `/dev/null`, where its database can't be opened, and cubecl keeps it all in memory.
  Build records are off. With a warm slot RAFT's first job only compiles its kernels (≈ 2 s instead of ≈ 10 s on a quiet
  GPU; 4–9 s instead of 22–46 s under other load). A configure retry (below) that lands in a burn job still waits for
  the job's end, the UI frozen meanwhile.
- The window owns the device's uncaptured-error handler (`main.rs` `errors`). A `Surface::configure` that fails with
  `GpuWaitTimeout` (another thread submitted during its idle wait; native Wayland never reports the stale swapchain
  `Outdated`) is retried in the next painted frame: egui is made to reconfigure by flipping
  `desired_maximum_frame_latency` between `Some(2)` and `None`, and the UI thread holds BURN, then GATE, exclusively
  from the end of that frame's UI until egui has configured and acquired. wgpu-core drops the map / work-done
  callbacks a failed configure collected, so a `map_async` user treats a dropped callback as a finished map.
  Everything else panics. burn attaches once per device through `stitch::attach`, which installs cubecl's handler
  (and device-lost callback) on first attach only; `gpu::open` calls it before installing the policy's own, and RAFT,
  effects's segmentation and the one `track::Ai` in `ai::MODELS` reuse that attachment. It submits at most 4 kernels
  a command buffer (cubecl's default 32 held the shared queue up to 30 ms on the Radeon 8060S: a played frame's draw
  waited behind RAFT).
- Test hooks: `X5DESK_SHOT=<file.png>` (plus `X5DESK_SHOT_AFTER=<s>`) saves a screenshot of the window through egui's
  `ViewportCommand::Screenshot` and exits; the Camera place is ready for it once the capture worker reported on the
  camera's session (after its `/CONF` attempt, which may fail). `X5DESK_TEST=<tokens>` drives the app; under it nothing
  of the user's config or cache is read, written or trimmed (app and camera settings, the recent list, the editor's
  media; the download queue is the run's own; no thumbnail cache: `settings::Prefs::thumbs`; burn's cache is the hook's
  shared `x5desk-cubecl` dir, or memory only; macOS: Core ML keeps its Neural Engine cache in `~/Library/Caches/x5desk`
  anyway, named after the process, and the face model's compiled form is the temp dir's shared one), `prefs=<file>`
  gives a hook run a settings file of its own (read and saved as the user's would be, still no thumbnail cache) and
  `xset=<export= tokens>` sets the Export sheet's settings at start as the user would, and `dest=` is also the download
  folder. Tokens:
  - player: `play`, `loop`, `vol=`, `view=` (in the Viewer a preset: perspective Linear with Dewarp, panini Wide with
    Dewarp, equirect the whole sphere, planet Tiny Planet), `lens=planet|wide|linear|narrow`, `dewarp=on|off`,
    `marks=<s>[/<s>…]` (highlight marks shown in place of the file's, display only), `seek=`, `proxy`, `stats=<s>`,
    `novsync`, `full`, `stab=off|free|horizon|direction`, `smooth=<s>`, `aim=<yaw>/<pitch>/<fov>`, `max` (`play`,
    `seek=` and `vol=` also drive the viewer of plain videos, `movie.rs`. `max` maximises the window, asked every 250 ms
    whenever it is not maximised, 12 times in all (about 3 s): an X11 window manager ignores a maximise for a window it
    has not mapped (eframe maps it after its first frame), and COSMIC un-maximises it when another window opens on the
    workspace. Under XWayland on COSMIC's tiling the window is otherwise tiled, 602 × 996 here; with `max` it fills the
    output's work area, 2488 × 1012 on a 2560 × 1080 output. The screenshot is taken in a frame the window is maximised
    in; once the asks are spent the run logs the size it got and goes on);
  - camera: `realcam` (a real camera may be reached; without it `main::reach` keeps the run off the USB bus, connects
    fail, `cam::camera::none`, Wi-Fi is refused, `Cam::wifi`, Bluetooth has no adapter, `bt::off`, Webcam Mode opens no
    UVC device, and `Test::unreal` says on stderr what the tokens asked for; `x5desk mcp` under the hook without `--sim`
    gets `Opts::nocam`), `camera[=album]` (connect: `replay=`'s camera, else with `realcam` the X5 on the USB bus; start
    on the Library's Album), `camera=downloads|settings|wireless` (Activity showing Downloads; the Camera place with its
    details or Bluetooth and Wi-Fi in its panel), `dl=<uri>`, `mount=<dir>` (repeatable fake card, the Library starting
    on its Card source; the mount table is read too only with `realcam`, `main::disks`: else `disk::Watch::hook`),
    `gpu-lose[=<s>]` (destroy the device and poll on the UI thread after s seconds, 3 by default: a simulated loss),
    `lost=keep|always|again` (the alert's choice once it shows; with `lostfile=<file>` once that file exists),
    `check=keep|always` (the GPU check alert's choice once it shows; OK when none passed),
    `import`, `ble=sim`, `battery=<%>` (the `replay=`
    camera's level);
  - library: `lib=folder|exports|recent|album|new|card` (the browser's source at start; follows no USB bus: with
    `replay=` the simulated camera's), `pick=<text>` (select the first tile with a file whose name holds it),
    `find=<words>` (the picture search), `tag=<name>`;
  - capture: `capture` (no camera to come: the shot waits for no preview), `replay=<rec.h264>` (its album:
    `replay::album`, a fake card), `conf=<file>`, `webcam[=1920|<file.mjpg>]`, `cstats=<s>`, `view=`, `lens=`, `dewarp=`
    (the preview's lens preset, as the Viewer's), `yaw=<deg>`, `level=off`, `pace=off` (viewer only),
    `src=preview|webcam`, `cmode=<mode>` (switch to that `/CONF` mode, as a card click would), `crec` (then press its
    shutter; the shot waits for the capture), `cmore` (More settings open), `chold` (the `replay=` camera answers
    nothing: connecting, then the error), `cdrop=<s>[/<off>]` (it stalls s seconds after its session began: answers
    nothing, sends nothing, each packet to it fails after 5 s as an untaken USB OUT transfer; off seconds later, 6 by
    default, it leaves the bus, and 3 s after that it is back as a disk, `070a:4027`), `drate=<MB/s>` (its download rate
    per connection, 50 by default), `dgap=<s>/<ms>` (every s seconds its file server sends nothing for ms milliseconds),
    `snaps=<dir>` (a screenshot a second into dir, `<ms since the start>.png`), `dlrows` (the download rows as Activity
    shows them, every 500 ms on stderr);
  - activity: `activity[=downloads|exports|agents]` (start on Activity with that filter), `agents=<dir>` (the MCP host's
    files in that directory, its agent folder `<dir>/agent`; a hook run without it reads no agents' jobs; its endpoint
    `X5DESK_MCP_ENDPOINT` only), `acancel[=<file>]` (Cancel on each running agent's job, with a file only while it
    exists; the shot waits until they ended), `arows` (the agents' jobs as Activity's worker read them last, on stderr
    each time they change: `x5desk: activity: agents: host <bool> live <bool>: <job> <state> <done>/<total>; …`);
  - agents: a hook run hosts agents only with `X5DESK_MCP_ENDPOINT` (its files and tiers file in `agents=`'s dir, else
    in `$TMPDIR/x5desk-window-<pid>`), `msim=<dir>` (its camera mcp's simulated X5 in `<dir>`, one camera and one fake
    card with the `x5desk mcp --sim` processes given `mcp-sim-dir=<dir>`; `drate=<MB/s>` its rate per connection, 8 by
    default), `close=<file>` (closed once the file exists, with no quit question), `takenow=<file>` (the hosting's
    "Take over now", `Hosting::take_now` through `Local::take_now`, once the file exists and the window waits for a
    busy host, up to 30 s more, as the header's button acts only then);
    at its end a hook run says what the Library lists as downloaded and the camera's download rows, and while
    Settings shows, AI agents' line on the window's hosting each time it changes (`x5desk: settings: agents: <line>`);
  - agents' parts (stage 7b): `press=<file>` (each time the file appears, the buttons it names, a word each, pressed in
    order as clicks on them, one a UI pass, `press.rs`: the Agents header's `take`, `retry`, `pause`, `resume`, `stop`,
    `log`, its Stop confirmation's `stop-yes`, `stop-no`, Settings' AI agents line's `take`, `retry`, the Camera place's
    `connect` (not connected, the camera on USB in app mode; stage 9), `disconnect`, its question's `disc-yes`,
    `disc-no`, the Library's `back`, the quit question's `quit-when-done`, `quit-now`, `quit-cancel` (stage S9d), the
    Edit place's Project popup `project` (it opens), its New `project-new` and its Open… `project-open`, the unsaved
    project's question's `unsaved-save`, `unsaved-dont`, `unsaved-cancel` (the menus' stage 1), the Library's search
    field `search` (it gets the focus) and the Camera place's Sync time… `sync-time` (the menus' stage 2), and where no
    menu bar of the table's is up the logo `logo` (it opens the menus' popup and leaves an open one open; none in a
    modal state), the popup's submenus `menu-<menu id>` and its items `menu-<item id>` (a disabled one says `x5desk:
    menu: <id>: disabled`; the menus' stage 4), File › Open Recent's submenu `menu-file.recent` and its items
    `menu-file.recent.<n>` and `menu-file.recent.clear` (stage 5); `x5desk: press: <name>` once a button drawn in that
    pass took it, `… <name>: not shown` otherwise; the file removed, so written whole, by a rename), `mslow=<code>/<ms>`
    (the window's simulated camera answers that request code of `link::code` so much later: an agent's slow photo,
    delete or stop), `shotgate=<file>` (with `X5DESK_SHOT` the screenshot waits for the file); a hook run says what
    these parts show, as drawn, as it changes (`x5desk: activity: head: <the header's texts and buttons in drawing order
    joined by " | ">` while Activity shows, `head::Head::drew`; `x5desk: camera: wait: <text>` by the not-connected
    Camera place, `x5desk: camera: deleting: <text>` by its header's chip, `x5desk: capture: agent: <text>` by the
    Capture screen's shutter and `x5desk: capture: preview: <n> pictures shown` by its live preview, in steps of 150
    pictures (stage 9: a line every few seconds while it runs) while the Camera place shows, `x5desk: library: note:
    <text>` by the Library's head; `… none` once gone), its questions (`x5desk: activity: stop asked: <text> <lines
    joined by "; ">`, `… stop answered yes|no`, `… stop: agents paused` once its yes paused them, `… stopped agents'
    jobs: <n>; their recording: <what came of it>`; `x5desk: disconnect: asked: <text>`, `… answered yes|no`, `… agents
    paused` once its yes paused them, `… the agent's recording: <what came of it>; disconnecting`, `… withdrawn: <why>`
    when its camera is no longer connected or the recording ended, `… pressed again: the agent's recording is being
    stopped` while its yes stops it), and Show log's path instead of showing it in a file manager (`x5desk: activity:
    show log: <path>`);
  - quit: `askclose=<file>` (each time the file appears, a close as by the close button, through the window's inbox: the
    unsaved project's question or the quit question may come first; with `X5DESK_SHOT` the screenshot waits until the
    quit question has shown for 0.5 s; the file then removed, the menus' stage 1), `pedit=<file>` (each time the file
    appears, the project changed as an edit changes it, its denoise, through the inbox, by the next UI pass as every
    edit is, none while the window is hidden: `x5desk: pedit: the project changed`; the file then removed),
    `askquit=<file>` (macOS: the app menu's Quit pressed as Cmd-Q presses it),
    `hide=<file>` (macOS: the app hidden as by Cmd-H), `aequit=<file>` (macOS:
    each time the file appears, a kAEQuitApplication sent to the process by its pid, its kAEQuitReason the file's four
    characters, e.g. `rlgo`, none when empty; the file then removed, so it is written whole, by a rename),
    `aeopen=<file>` (macOS: likewise a kAEOpenDocuments with the file whose path the file holds; `x5desk: finder: asked
    to open <path>` once the window takes it, `x5desk: finder: <path> shown, the Library idle` once the Library is idle
    with it), `minfile=<file>` (macOS: each time the file appears, the window minimised as by its yellow button,
    AppKit's own minimise, which egui does not hear of; with `away` in the file another app then in front: the app
    hidden, which activates another, and unhidden without being activated, as `deactivate` alone left it active; with
    `restore` instead the minimised windows restored and the app activated as a click on the Dock tile does; a second
    later, from the main thread's run loop, `x5desk: minfile: windows miniaturized: <n>; the app active|inactive`;
    elsewhere, from the menus' stage 2, egui's own `Minimized`, as `min=` minimises, whatever the file holds: `x5desk:
    minfile=<file>: the window iconified through egui`; written whole, by a rename), `norestore` (macOS: the pass that
    holds up a close for the question restores, unhides, activates and focuses nothing, so only a plain Quit's handler
    shows the window), `quitq=<answer>[+<answer>…]` (`when-done`, `now`, `cancel`: the next answer at each showing, Quit
    when done's wait a showing of its own that `when-done` leaves unanswered, as it does a question with only live
    outputs, the last answer again once they are spent); a hook run says on macOS what a plain
    Quit's handler did to show the window before the close (`x5desk: finder: quit: unhidden <bool>, restored <n>, the
    app activated`, or `… nothing unfinished, the window left as it is` when a close would not ask: nothing
    unfinished, no live output, no unsaved project), the
    unsaved project's question when it first shows and once answered (`x5desk: unsaved: asked close|new|open`, `x5desk:
    unsaved: answered save|dont|cancel`), the quit question's lines when it shows (`x5desk: quit: <lines joined by ";
    ">`, while Quit when done waits `x5desk: quit: waiting: <lines>`), its answers once they took effect (`x5desk: quit:
    answered <answer>`), Quit when done's close (`x5desk: quit: the work is done; closing`), the window hidden or shown
    again with the UI passes drawn so far (`x5desk: window: hidden after <n> UI passes`, `… shown again after <n> UI
    passes`, on macOS with AppKit's occlusion then, `(AppKit: all covered|visible)`, as it shows again also how often
    the passes read that while it was hidden, `(AppKit: visible; read <k> times while hidden)`), a window restored to
    ask focused once it shows (`x5desk: window: focused again once restored`) and, on macOS, AppKit's occlusion, the
    app's Cmd-H state and whether another app is in front as they change (`x5desk: window: AppKit says all
    covered|visible`, `x5desk: window: the app hidden|shown`, `x5desk: window: the app inactive|active`); every other
    close of the hook's (`close=`, the screenshot's, the run's end with its queue) skips the question;
  - menus (the menus' stages 2 to 4, `menu.rs`, `menu/popup.rs`, `menu/mac.rs`): `menu=<file>` (each time the file
    appears, the menu items whose ids it names, a word each, in order, clicked in the logo's popup by their press names
    (`menu::popup::names`: `logo`, `menu-<menu id>`, `menu-<item id>`, below), one name a UI pass, so none while the
    window is hidden; of Edit's Cut, Copy and Paste a file names at most one, last, as eframe's event for it comes two
    passes after the pick and closes the popup opened for a next item, as the key typed does, `Popup::typed`; `x5desk:
    menu: ran <id>` once a command runs, `… <id>: disabled` by the popup, which stays open, or as a command would run,
    `… <id>: not in the popup` for macOS's own items (Hide, Minimize), `… <id>: no such item`; File › Open Recent's
    items `file.recent.<n>` (the list's n-th file, newest first) and `file.recent.clear` (Clear Menu) one level deeper,
    after its submenu's name `menu-file.recent` (which `file.recent` names alone), an item saying the file it opens,
    `x5desk: menu: file.recent.<n>: opens <path>`, or `… changed` when the list no longer holds the file it showed, `…
    gone` while the Library's last look finds it not there (stage 5); with macOS's bar up, through the bar instead, from
    the main thread's run loop: the app activated as a click would (2 s for the window to be key, none while it is
    minimised; `x5desk: menu: key yes|no (app active)|no (app inactive)` as the items are then validated), each item's
    menu validated and its state said, `… <id>: enabled|disabled`, then performed as a click performs it,
    `performActionForItemAtIndex:`, its `run:` action with `finder::front` and `fronted` or AppKit's, none when
    disabled; `… <id>: window shown first` when `front` restored or unhid something, `… <id>: refocus [fronted] [min]`
    as the inbox takes one that shows something and the window is to be focused once shown, for `run:`'s restore
    (`fronted`) or as it is minimised now (`min`), `… <id>: window hidden` for one on the window's content taken while
    it is hidden; Open Recent's items found once its submenu was built as AppKit builds it as it opens, through its
    delegate's `menuNeedsUpdate:`, and `file.recent` itself refused, `… <id>: a submenu`, as Services is),
    `menudump=<file>` (each time the file appears, the table as it wants the menus in the state the last UI pass
    published, its side alone while no menu bar of ours is up: a line per menu, `x5desk: menu: <menu id> | want
    "<title>" menu`, and one per item and second key, `x5desk: menu: <id> | want "<title>" <action> "<key>" <mask>
    <on|off|appkit> <✓|-> <shown|hidden>`, titles (through l10n) and key characters quoted, the action `run:` for ours,
    AppKit's selector, `terminate:` for Quit, the key and mask as AppKit's key equivalent, `"-"` for a plain key the
    menus only show, `-` for none, `appkit` for an item with no command of ours; Open Recent's own line, `… | want "Open
    Recent" recent …`, followed by a line per file of the list as published, titled as the menus title it, then Clear
    Menu's; off macOS without macOS's own items; with macOS's bar up, activated as `menu=` is, Open Recent built first
    as opening it would, the file's steps taken first, one a line (`open <menu id>` and `close <menu id>`: its delegate
    told the menu opens or closed, as AppKit tells it; `title <identifier> <title>`: the item retitled as a native
    panel's window retitles Undo; `validate <identifier>`: the item validated by ours, the target's or the Edit
    responder's, said `on`, `off` or `not ours`; `unchain`: winit's view's next responder the window again, as winit may
    leave it, then a UI pass asked for, whose `logic` puts the Edit responder back, `menu::mac::rechain`; each said,
    `x5desk: menu: dump: <step>: done` or what it found), each menu validated, each line gaining ` | got "<title>"
    <action> "<key>" <mask> <on|off|appkit-on|appkit-off> <✓|-> <shown|hidden|hidden when-hidden>` as AppKit holds the
    item (AppKit's own items as AppKit validated them, not counted; `when-hidden`: a hidden item whose key AppKit still
    matches, as each second key's must be), ` MISMATCH` where they differ (the keys' case exact; the window key counted,
    as the dump finds it on the main thread (its `x5desk: menu: key …` line): an item on the window's content is off
    without it; Quit's `quit:` at finder's handler and our items' target checked), AppKit's own rewrite said and not
    counted (X5Desk Help's key blanked), a plain key wanted shown while its menu is open, then Open Recent's items in
    order as AppKit holds them, `x5desk: menu: dump: file.recent items: <ids, separator>` (` | want <…> MISMATCH`,
    counted, where it holds anything else: an item of an older list, a separator with no file), `x5desk: menu: dump: <n>
    mismatches`, `… dump: fn-f on|off` (Fn-F on AppKit's hidden full-screen item), `… dump: edit extras: <titles>|none`,
    `… view extras: …`, `… window extras: …` (AppKit's additions to Edit, View and Window, Window's list of windows left
    out), `… dump: window tabbing on|off`, `… dump: responder ours|not ours` (the Edit responder between winit's view
    and the window) and `… dump: services ours|not ours, windows …, help …`, the whole dump in one write), `keys=<file>`
    (each time the file appears, its lines, not trimmed, empty lines skipped, a key spec each, or several keys typed in
    one pass, a space between them, `text:` typing the rest of its line with its spaces: `cmd+shift+z`, `space`, `left`,
    `f10`, `cmd+1 cmd+e`, `text:a b`; `cmd` is egui's COMMAND, Cmd on macOS and Ctrl elsewhere, `ctrl` Control on macOS
    and Ctrl elsewhere, `alt`, `shift`, with macOS's bar up `fn` too, and `repeat:<spec>` a held key's repeat; each a
    press and its release as egui-winit sends them, `text:` a character's key and its text, given to egui through
    `menu::INJECT` and `App::raw_input_hook`, the keymap's layer, one line a UI pass, `x5desk: keys: <line>` once
    delivered, `… <line>: no such key`, the input saying from the first on that the window has the focus, as it has when
    a real key comes, whatever app is in front (egui's menus ask); the popup's own ↓ after F10 in a pass of its own,
    `x5desk: keys: down (f10)`; with macOS's bar up a key spec is a real press instead, one after another: the app
    activated as `menu=` is (`x5desk: keys: key yes|no (…)` as the key is sent), a CGEvent made in the process (never
    posted) with the key's US ANSI position and the modifiers, wrapped by NSEvent, so AppKit takes its characters from
    the layout as from a real press, down and up through `NSApp.sendEvent:` (the bar's key-equivalent search with its
    validation, then winit's view), said once sent, two UI passes waited for; `text:` still egui's events, typing being
    no menu's), `menubar=off` (no menu bar of the table's, on macOS winit's one-menu bar kept: the keymap takes its
    keys, the logo opens the menus' popup, `menu=` goes through it and `keys=` gives egui's events, as off macOS),
    `setlang=<file>` (each time the file appears, the text's locale switched to the tag it holds, e.g. `en-GB`, as
    Settings' Language does: on macOS the end of the next UI pass retitles the bar); a hook run also says macOS's
    keyboard layout once the bar is up (`x5desk: menu: layout <input source id>`, read once) and its close button's dot
    as it changes (`x5desk: window: the unsaved dot on|off`), the keymap's F10 with no modal state (`x5desk: menu:
    f10`), the menus' shutter press dropped (`x5desk: menu: camera.shutter: changed` when this pass's shutter does
    something else, `… not drawn` when none showed), the editor's undo and redo depths as they change (`x5desk: editor:
    history <undo>/<redo>`, the steps not synced yet counted), the Library's search words once used (`x5desk: library:
    search: <words>`), and as they change the interface's size (`x5desk: window: zoom <factor>`), full screen (`x5desk:
    window: full screen on|off`), Help's page (`x5desk: help: page <name>`, `help=`'s names), and while the Viewer shows
    a player or a movie whether it plays (`x5desk: viewer: playing|paused`) and, paused, its frame (`x5desk: viewer:
    frame <n>`), and while the Library shows, the file its Viewer shows (`x5desk: library: shows: <path>`, `… none` once
    the browser shows again) and, once its search field or tag filter made the picture search, whether that has done
    its work (`x5desk: library: picture search: running|done`: a window closed while it works waits for it);
  - live: `live` (the Stream place), `end` (its columns scrolled to their ends), `rtmp=<url>`, `res=`, `fps=`, `kbps=`,
    `obs` (the OBS source; macOS: served as `io.github.anlumo.x5desk.test.hook.<pid>` unless `obsaddr=`), `syphon`
    (macOS: the Syphon servers), `obsaddr=<socket path|service name>` (where the OBS source is served: a plugin under
    test connects there), `pwcam` (switched on and live), `notlive` (they wait for Go live), `syname=<sfx>` (macOS:
    the Syphon servers' names and their lock end in it, so runs side by side don't meet), `lcycle=<s>/<s>[/<s>]`
    (Stop, Go live again, then the OBS and Syphon cards switched off, these many seconds after the start),
    `lfollow=arm|first|lost|wait` (Pick someone on the live source; the most confident person clicked; until lost; a
    real AI job holding the models), `lstats` (statistics shown), `lbg=clear|blur[/<%>]` (OBS's background while
    following; with `lfollow=first` the shot waits for a frame sent with it), `grab=` (waits for `lfollow`'s state;
    saves the view as OBS gets it, alpha included), `min=`;
  - export: `export=<preset>[:faces][:plates][:mbps=<n>][:name=<text>]` (`name=`, last: its Save as name), `frame=`,
    `exportfile=<file>` (those queued only once the file exists; said once they wait for it alone, and once they are
    queued, `x5desk: exportfile: queued, <n> running or waiting`), `dest=`, `xsheet[=custom|end]` (the Export sheet over
    the first file, or over the editor's timeline with its tokens; Custom… open, or scrolled to its end;
    `xsheet=cancel|export:<export= tokens>` over a file: those set, then Cancel or Export, the sheet opened again; the
    shot waits for it faded in), `lang=en-GB|en-US` (the text's locale; a hook run never takes the system's), `xgrab`
    (the Viewer's Grab still once the shot is otherwise ready; it waits for the confirmation), `xover=<n>` (the run is
    ready once n jobs are over, not the whole queue);
  - editor: `editor`, `project=<file>`, `clip=<file>` (repeatable), `undo=<n>`, `redo=<n>`, `at=<s>`, `sel=<k>`,
    `etab=clip|reframe|colour|audio|effects|overlays` (or a tab's label, e.g. `color`; overlays: the Effects tab's),
    `e360`, `epreset=<preset>`, `esave=<file>`, `tlexport=<preset>[:noraft][:qp=<n>]` (queued at once, no sheet),
    `eplay`; once set up the editor says `x5desk editor: settled` when its frame first shows with its RAFT stitch (a
    case that closes the window waits for it: a close during the first stitch, burn tuning its kernels, can outlast the
    exit's bound in the teardown);
  - AI and Effects: `box=<x0>/<y0>/<x1>/<y1>`, `restab=off|free|horizon|direction[/<σ>]`, `ebox=<x0>/<y0>/<x1>/<y1>`,
    `blur`, `plates` (the player's plate blur preview), `autoedit[=<preset>[:faces][:plates]]`, `lab=<effect>` (the
    Effects tab; the first file the timeline's clip unless `clip=` or `project=` set it up), `lrange=<a>/<b>` (instead
    of the clip's span), `lpre`, `lexp=<preset>[:faces][:plates]`, `lsheet` (the Export sheet for the effect) (`box=`
    is 0..1 of the player's view at 16:9, as a flat 1080p export frames it, whatever the window's size or layout; the
    hook prints its subject, `x5desk: box: subject at yaw …, pitch …, <w>° × <h>°`, so runs can be compared; `ebox=`
    is 0..1 of the `epreset=` export preset's flat frame, whatever the window: a flat preset's own, as the viewer
    letterboxes it, 16:9 for a 360 one as for `box=`; it prints its subject as `x5desk editor: box: …`);
  - other screens: `settings[=general|audio|cache|camera|graphics|gpu|agents|add]` (scrolled to that section),
    `passed=<adapter name>` (Graphics shows it passed over, display only), `help[=<page>]` (a place's page; the old
    names mapped, `editor` and `lab` to Edit, `capture` to Camera, `live` to Stream, `export` to the Viewer;
    `about:<name>` opens a model's or font's row with its licence text, scrolled to); `agents=<dir>` also points
    Settings' AI agents at `<dir>/mcp`;
  - window: `zoom=<factor>` (the interface's size, as Ctrl+Plus and Ctrl+Minus set it; a window lower than the rail's
    full height, as on a host without a monitor, shows the rail's names at 0.75).

  Real-camera tests that change the camera's state and restore it: `X5_CAMERA_WRITE=<dir>`
  (`capture::tests::real_writes`), `X5_CAMERA_ILOG=<dir>` with `X5_ILOG_EXPO=<iso>,<shutter>`
  (`capture::tests::real_ilog`). `x5desk mcp` takes `X5DESK_TEST` too (Agents, below). With the display off (DPMS),
  Wayland sends no frame callbacks and windows stall: run tests under XWayland (`env -u WAYLAND_DISPLAY`).
- OBS plugin (`crates/obs`; Linux `libx5desk_obs.so`, installed as `x5desk-obs.so`; macOS `x5desk-obs.plugin`, macOS
  above; Windows `x5desk_obs.dll`, installed as `x5desk-obs.dll`; GPL-2.0-or-later, as OBS asks of its plugins, its only
  code from elsewhere crate live's `obs.rs`, `obs_unix.rs`, `obs_mach.rs` and `obs_win.rs`, dual-licensed for it): source `x5desk_source`, reads the app's socket
  (`$XDG_RUNTIME_DIR/x5desk/obs.sock`; macOS the Mach service `io.github.anlumo.x5desk.obs`) with `live::obs::Client`;
  on Linux it announces the modifiers OBS imports and sends `done` only after OBS's GPU fence for that buffer, on macOS
  once OBS's GL fence signalled, on Metal two OBS ticks on (macOS, above).
- The same on Windows (2026-12-28; type-checked, and its tests run under Wine, never on Windows; TODO, Windows port):
  - Transport (`obs_win.rs`; std and windows-sys): a message-mode named pipe, `\\.\pipe\x5desk-obs-<user SID>`, for this
    user only and no remote client; the client checks that the server runs as this user, as pipe names go to whoever
    takes them first. Overlapped I/O, no send waits: one that doesn't fit is taken back whole (`WouldBlock`). `QS` (16)
    listening instances are the backlog. A second server gets `AddrInUse` from the first-instance flag, nobody serving is
    `NotFound`.
  - Frames (`live::d3d11`, app only, PolyForm): a `Ring` as `iosurf`'s, of BGRA D3D11 textures on the adapter whose LUID
    is the Vulkan device's, imported with `VK_KHR_external_memory_win32`. They travel as global (KMT) share handles,
    numbers valid in every process: an NT handle would have to be duplicated into each client. No fence crosses (libobs
    opens none), so a frame goes out once a timeline semaphore behind its writes and its release to the external queue
    family signalled (`Done`, a waiting thread wakes the output thread). `off[0..2]` hold the LUID, `off[2]` the
    texture's number, as the system may use a handle's value again. `check` says why a GPU can't; the card shows it.
  - Clock: `cam::mono` is QueryPerformanceCounter in ns, OBS's `os_gettime_ns`.
  - The plugin (`lib.rs`, `win.rs`): obs.dll by `raw-dylib`, `gs_texture_open_shared`, the default effect. A replaced
    frame goes back once a D3D11 event query behind its draws signalled, read in `video_tick` without a flush, on the
    path of macOS's GL fences; without a query after `LAG` ticks. On another GPU, or with OBS not on Direct3D 11, each
    frame goes back at once and the source's properties and the log say why.
  - Install (`live/plugin/win.rs`): into `%ProgramData%\obs-studio\plugins\x5desk-obs\bin\64bit`, which OBS 32.0.4 and
    33.0.3 load (33 as a legacy path); the build told by the DLL's hash. A DLL that OBS has loaded is renamed aside and
    removed by a later install.

## Agents (`x5desk mcp`, crate `mcp`)

- CLI, dispatched in the app's `main` before `finder::watch`, `gpu::open` and anything that prints, the app's engine
  its GPU tools' backend (`export::agent::Agent::headless()`, which only allocates) (`x5desk <file>` and macOS's
  `-psn_` stay as they were; a file named `mcp` opens as `./mcp`):
  - `x5desk mcp [--sim] [--tiers a,b] [--allow-dir DIR]… [--gpu <which>]` serves MCP on stdio. `--tiers` only narrows
    the enabled set (twice: both narrow); `--allow-dir` adds a read root (canonicalised; a missing one exits 1).
    `--sim`: cam's simulated X5, a fake card, agent folder, log, queue and jobs in a temp dir that goes with the host.
    `--gpu` (and `x5desk mcp --gpu list`) the app's `main` takes out before `cli` parses (GPU choice, above): the
    host's GPU, its `gpu-check` child's too. A `<which>` that names no adapter is not checked at the start (that
    would load the drivers in the host, which the child keeps out of it): the first GPU call's start fails at step 1
    with the list, and `gpu-check` exits 1 with it.
  - `x5desk mcp enable --tiers read,local[,camera][,delete][,untested][,player]` writes `<config>/x5desk/mcp` (the set
    replaced; the dir owner-only, the file 0600; under an `flock` on `mcp.lock`, so a host storing its Wi-Fi id
    meanwhile loses neither) and prints what is enabled; `disable` turns every tier off. Hosts follow within 2 s.
  - `x5desk mcp --print-config` (through `cli::exe_path` and `cli::claude_code`, which Settings shows too) prints
    `claude mcp add --transport stdio x5desk -- <exe> mcp` and Claude Desktop's `mcpServers` entry for `current_exe()`,
    to be added while Claude Desktop is quit (on Linux it writes the file over while it runs), under an AppImage (that
    inside the runtime's `$APPDIR`) for the AppImage file (`$APPIMAGE`); exit 1 from a disk image (`/Volumes/…`), a
    translocated copy (`/AppTranslocation/`) or an AppImage's mount (`/.mount_…`, `/appimage_extracted_…`), paths that
    are gone later.
  - `x5desk mcp gpu-check [--skip=<adapter JSON>]…` (not in the usage): the GPU self-test child (The GPU, below). Its
    stdout guarded as a server's: a `{"v":1,"trying":{"name","vendor","device","driver"}}` line before it touches each
    adapter (those in `--skip` passed over untouched, matched by name, vendor, device and driver, as Metal reports
    vendor 0, device 0 and no driver for every adapter; `testing <name>` on stderr too), then one JSON line,
    `{"v":1,"ok":true,"info":…}` or `{"v":1,"ok":false,"step":…,"why":…}` (`cli::gpu_check`, read back by
    `gpu_checked`; a panic in the test a failure without a step); it `_exit`s once the line is out, at stdin's EOF (its
    parent gone) or after 25 s.
  - `x5desk mcp render-worker` (not in the usage): the helper child a host of X5Desk's window renders in (Render worker,
    below). Its stdout guarded, then `worker::serve` over the app's engine: JSON lines both ways, its own `gpu-check`
    child; it `_exit`s at stdin's EOF (its runs cancelled, 0.5 s for them) and after 5 min without a run or a request.
  - Wrong arguments: the usage on stderr, exit 2. A server exits 0 when its client goes (stdin's end; SIGTERM,
    SIGINT and SIGHUP unless it started with them ignored, as under `nohup`, which stays so; Windows: Ctrl-C,
    Ctrl-Break, its console closed, logoff, shutdown) and 1 when it could not start. Started with SIGCHLD ignored, a
    server sets it back to its default (Linux would reap the `gpu-check` child itself, and waiting for it fail).
- stdout is the protocol's. First thing when serving, `out::guard` keeps a copy of stdout for the protocol and points
  stdout at stderr (unix: `F_DUPFD_CLOEXEC` of fd 1, then `dup2(2, 1)`, `/dev/null` without a stderr; Windows: a
  duplicated handle, then `SetStdHandle(STD_OUTPUT_HANDLE, <stderr>)`, which std's `println!` follows as it looks the
  handle up per write; the C runtime's fd 1 does not). stdin is read and stdout written on threads of their own, a
  line at a time.
- Hosts. One per user owns the camera; the first `x5desk mcp` binds the endpoint and hosts, later ones proxy to it; the
  window connects without electing (`endpoint::client`, unix: the socket file and the peer this user's) to read and
  cancel agents' jobs. Each process is a front (`front`) on its own stdio that passes whole JSON-RPC lines (16 MiB at
  most, as rmcp) to a host: its own over a duplex (served as `stdio`) or another's over the endpoint (`endpoint <n>`;
  one rmcp service per connection over the shared host). The front keeps the client's `initialize` and
  `notifications/initialized` (2025-11-25 handshakes once) and replays them to every later host under an id of its own,
  the answer swallowed, then tells the client `notifications/tools/list_changed` when the new host says it tells of
  changes (another host's tools may differ: after every re-election, not only a takeover); 2026-07-28 clients send
  none. X5Desk's own methods (`x5desk/*`) from its client it answers itself (-32601; a notification dropped), so no
  agent sends a host the window's yield through it. When the host goes, each request it had not answered gets -32603
  "host ended; try again", and the front elects again (bind and host, or connect to whoever did; after its own host
  yielded to X5Desk's window with a GPU device held, its process starts again first: Takeover), the switch on stderr;
  a host that drops a front before a word is tried again after 50 ms, doubling to 2 s. At stdin's end (a leading BOM of
  a line is cut off, as rmcp does) a front sends nothing more, so its host sees the end too (a host of its own process
  first stops its renders, `Host::closing`, so a call waiting for one answers "the host is shutting down" before the
  drain), and passes on the answers to the requests still open until each has one, the link ends or 5 s pass (as rmcp's
  drain); then it ends without electing again. A request the client cancelled (`notifications/cancelled`, passed on) is
  open no more: rmcp drops an answer not sent yet (one that comes is passed on; with `--tiers` every tool list is
  narrowed). A host's stdin end (its client gone) ends its process that way: the listener closed and its socket removed
  first (so a proxy's election finds no host), then `Host::shutdown` (its renders cancelled and settled, a proxied
  client's too: The host's end, below; connections ended, a recording this host started stopped, the camera released, a
  running download back in the queue with its `.part`, the queue, the jobs and the render records saved for the next
  host), exit 0; a signal ends it at once, without the drain. An endpoint that fails (no home, a socket file of another
  user's, a path too long) is said on stderr and the process hosts without one. `--tiers` narrows only its own process's
  client, whichever host it has: the front answers calls of tools outside them itself, and sends the others with its
  `--tiers` in their `_meta` (`x5desk/tiers`, `front::NARROW`), which the host narrows that call by (so `untested`,
  which has no tools, too; a client can only narrow itself so) (also a call of a name it does not know or of none,
  -32602; under `--tiers` a line that is no JSON object never reaches the host, a batch's requests answered -32600) and
  leaves those tools out of `tools/list`. A hosting process serves the endpoint's connections with the tiers enabled and
  only its own `stdio` narrowed (`Host::serve`'s `narrow`: its `status`, instructions and errors name the narrowed set,
  and a call left out names `--tiers`, not `enable`); through a proxy `status` names the host's tiers. `--allow-dir` is
  the host's: a proxy's counts only once it hosts, and then for every client of the host (a path refused outside the
  read roots says so).
- Kept queue and jobs. In `<config>/x5desk` (under `--sim` and `X5DESK_TEST` their temp dirs): `mcp-downloads`, cam's
  queue file format (the app's own queue, `downloads`, stays apart), `mcp-jobs`, a JSON object per job and line (handle,
  keys, files with the state a later job took them over in and, once a file's download finished, the bytes the camera
  sent; creation time, cancelled), and `mcp-renders`, the render jobs' (Renders, below); lines that do not parse (no
  UTF-8, no job, a time the system cannot hold) are left out and logged. A host holds `mcp-downloads.lock` (0600,
  `flock` / `LockFileEx`) from its start until its worker is gone and the files are saved the last time; a worker a
  camera call holds up (30 s at most) is waited for 5 s (`ENDING`), then the queue and the jobs are saved without it,
  its queued downloads paused in memory so it starts none, and the lock let go. The next host, elected while the last
  one still ends, waits for the lock up to 15 s (`HANDOVER`: the end's 5 s for its recording, `STOPPING`, and 5 s for
  its worker; its renders' 8 s, `RENDERS`, run alongside them from its start); one whose wait runs out (another
  endpoint's host, a hung process) keeps its queue in memory and logs it (and says so in `status`, `jobs_note`, and
  `Host::memory`), as one does whose files are there but cannot be read (a queue file that is no UTF-8 is moved to
  `mcp-downloads.bad` instead). What it takes is checked, a forged or hand-edited file in mind: only downloads and
  jobs into the agent folder (lexically, or its canonical path; no `..`, a safe name) from a camera URI or a card's
  `DCIM` (no `..`); a download whose file is there without its `.part` loads as done (it finished uncollected, or the
  file came meanwhile: never fetched over it). Every change is saved (the queue first, so a kept job has its files in
  it), and the worker saves at the end of each run. At the worker's end every
  running download, a card import too, goes back to the queue stopped (`dl::Queue::quit`; nothing writes its `.part`
  after), so the next host resumes it: queued camera downloads once the camera is connected, a card import at once, a
  cancelled one when its item is downloaded again (`place` finds its entry). It keeps every unfinished job, those with a
  stopped file whose `.part` is there (their finished files stay in the queue, so the item resumes at its number) and
  the newest 100 (`job::KEEP`), and of the queue what waits, what a kept job has and a stopped download whose `.part` is
  there; a finished file's size is read for the jobs that show it, and its host id is one no kept handle of either kind
  uses.
- Endpoint. Linux `$XDG_RUNTIME_DIR/x5desk/mcp.sock`, without it `<cache>/x5desk/mcp.sock`; macOS
  `<config>/x5desk/mcp.sock`; the dir owner-only (`cam::dirs::private`); a path that does not fit `sun_path` (104
  bytes on macOS, 108 on Linux, NUL included) moves to `/tmp/x5desk-<uid>/mcp.sock` in a dir of the user's alone
  (`cam::dirs::mine`). The election runs under an `flock` on `<socket>.lock`: connect if a socket of this user's
  answers, else remove the stale one and bind (socket 0600). A client checks the socket file's owner before
  connecting and the peer's uid after; a host closes connections of other users (`peer_cred`). A host removes its
  socket at its end under the lock, only while it is still its own (device and inode) and without waiting for the
  lock. Windows (type-checked only): `\\.\pipe\x5desk-mcp-<user SID>`, the first instance made with
  `first_pipe_instance` (of two starters one hosts, the other connects), `reject_remote_clients`, a DACL of the
  current user alone (`D:P(A;;GA;;;<SID>)`), the next instance made before a connection is handed off; a client
  checks that the server process (`GetNamedPipeServerProcessId`) runs as its user.
- Tiers: `read`, `local`, `camera`, `delete`, `untested`, `player`, enabled once, no per-call approvals; `delete`,
  `untested` and `player` only by name (in no default set: `--sim`'s is `read,local,camera`); nothing enabled: no tools
  and instructions saying how. A host skips a tier name it does not know (a later X5Desk's) in the tiers file or a
  call's `_meta`, logging it (`Tiers::lax`; once per connection for `_meta`), so a later binary's tier cannot switch an
  older host's tools off; the command line and `X5DESK_MCP_TIERS` refuse it, and the strict reading
  (`config::Watch::new`, `load`) still takes such a line as none. `player` (M4b, last in `Tier::ALL`) is the first
  such tier: an `x5desk mcp` of M4a leaves it off, one from before M4 (the strict reading only) enables no tier for a
  line naming it; the Settings card says so while it is on. `untested` has no tools:
  it lets the camera tier use modes, settings and shutters X5Desk has not run on an X5 (`cam::conf`'s lists), and
  favourites (the X5 on fw v1.13.21 refused them). The GPU tools: `catalog` in `read`, `render_still` and `export` in
  `local`, listed and run only with a backend (`server::listed`: the app's engine; none in mcp alone, as in its own
  tests (Windows: later), where calling one says "this X5Desk has no GPU tools"). `--sim` and `X5DESK_TEST` take the
  tiers from `X5DESK_MCP_TIERS` (a comma list), else `read,local,camera`, and read no config file; without
  `--sim` (`Opts::dir`, a real camera) the environment gives at most `read,local`. An accepted risk of `camera`: a Wi-Fi
  connect (`camera_connect`) sends the client id the camera authorized for the app (its `id=`, else the agents' own `id`
  in `<config>/x5desk/mcp`), only to a private or link-local address (`lan()`), but a device on that network answering
  as a camera gets it.
- Capture and the camera's files (`server::capture`). `capture_status` (read) shows the mode, the modes and the current
  mode's settings with their values (and how they read), the values allowed now (one allowed: fixed by what it depends
  on), whether each ran on an X5, whether the camera captures and whether this host started it. The camera tier:
  `capture_mode` (a name or label; not a live mode), `capture_set` (a value as `/CONF` spells it, a number or boolean
  spelt so; answered once the camera reports it), `capture_photo` (the self-timer counted down by the host, at most 30
  s, a cancel before the shutter taking none, also while it waits its turn; it answers the item of the file the camera
  named from a listing begun after the answer: an AEB shot's every bracket's files and their count, as the camera names
  the last), `capture_record` (start; start with `seconds`: the host's timer stops it once the camera recorded that
  long, counted from the camera's capture start as its capture state first shows it, `Rec::until` (the capture worker's
  `since`: the report's time less the camera's whole-second capture time, never before the camera answered the start;
  none before that, so a camera slow to begin cuts nothing short: the X5 answered starts after 3 to 5 s, and a count
  from the call left a 3 s clip 0.868 s of video; `stops_in_s` and the window's busy answer's `until_s` say all the
  seconds until it begins, `Rec::left`), again every 5 s while that fails, also once a lost link is back, up to 45 s the
  call answers the clip (it waits for the seconds, `host::LATE` for the camera's begin and the stop's answer; past that
  it says the stop is tried again, or, for a start the camera never showed capturing as its link was lost, that its
  seconds have not begun: no stop is due), refused while this host renders or a run of it was settled stuck in its
  process, Renders below; stop; wait), `capture_mark`, `camera_favourite` (needs `untested`);
  the delete tier:
  `camera_delete`. What each checks goes first, nothing sent when it fails: the camera connected and its capture state
  read (waited for up to 15 s after a connect; writes and the shutter with the mode's values), the `/CONF` lists and the
  values allowed now, not while the camera captures (capture tools, favourites, deletes), not while a recording this
  host started or its start is on the camera (another start, a mode or setting change, a delete, the release), and what
  ran on an X5: 360, a sub-mode the protocol knows, listed in `/CONF`, in `CHECKED` / `SWITCHED` / `SHOT` (highlight
  marks: VIDEO_NORMAL), else only with `untested`. The camera-writing tools take turns (`Shared::act`), and once the
  host's end began (`Shared::ending`) they send nothing, also those whose turn came after it ("the host is shutting
  down: nothing sent to the camera"; an asked command checks it under the state's lock, so the end's stop sees a
  recording begun before it); a capture command goes as asked (numbered, with the camera as it was checked, `Seen`), its
  own outcome waited for, and a tool finding an earlier one unanswered says so. A recording this host started
  (`host::Rec`, from the moment its start is asked, kept across that camera's sessions: a link lost while it records)
  ends with its stop's outcome, a refused start, the camera saying it stopped or shutting down, its capture state back
  to idle in a session that showed it capturing, the end's stop (`stop_own`: once it stopped it or saw it end, also when
  the session closes before the camera's report comes), a new session's first whole read showing it idle (a load that
  failed says nothing), or a capture state read more than `host::LATE` (10 s) after its start went out (a timeout counts
  as gone out) still showing none; a stop meanwhile that finds nothing keeps it and is tried again once it shows (the
  timer, every 5 s; `Rec::due`, which makes no untimed recording timed: renders go on). A capture found running after a
  lost link is taken as this host's (the camera's capture time cannot tell: a recording the user started while the link
  was gone is stopped with it). The host's end stops it on the session directly, reading the capture state until the
  camera captures (then stopped), the recording is known to have ended, or `STOPPING` (5 s) passed (the log says when it
  may still run); while it is on the camera, the camera is not released for idleness. A recording another process's
  client of this host started also stops when the host ends. `camera_delete` and `camera_favourite` go to the camera
  worker as asked (`Shared::ask_cam`: `Cmd::Ask`, a delete in passes of up to 200 URIs a request, 10 beside the window's
  queue; waited for 60 s + 0.25 s a file, attached 0.5 s), their outcome by number (`Up::Acted`), never from the notes;
  the pump notes it (`camera_status`) and logs it as it comes, in the words the worker's note has for the command
  unasked (`host::said`), also once no call waits for it, and the answer's note says the same. The numbers of asked
  commands are counted per process (`host::ASKS`): a host attached after another never takes that one's outcome, which
  the window's workers keep, for one of its own. `camera_delete`: the camera's album only (a card's: refused), every key
  listed (else nothing deleted), none being downloaded; while it runs no other camera write, `card_open` or `card_close`
  goes (its outcome ends it), nor the idle release; a lost link, the camera's shutdown, a recording begun or the host's
  end ends it after a pass; its answer is judged on the camera's listing after its outcome (after a stop by a recording
  begun, which counts its last round's answered files done unread: the one the worker makes once the recording ended,
  within 10 s, else what is gone is not known): per item deleted, partly (files gone and left) or not, how each was kept
  here (`verified`: a finished download of that very URI whose file has the size the camera sent, as the jobs keep it,
  so in later hosts too; `by_name`: files of those names in the agent folder or, on a real host, the app's download
  folders; `none`), the never downloaded named; `downloaded_only` keeps those not verified; a key this host deleted
  answers as already deleted.
- Hosted by the window (M4; the window hosts since stage 5: `Host::attach(Opts, Attach)`, `Kind::Window`). The window
  gives its camera worker's and capture worker's commands, their session (`Tap`), its own download queue read only
  (`dl::Ro`), its auto-connect, whether its camera is the simulated one (its secrets added, as `--sim`'s) and a callback
  saying whether it uses the session itself (preview, a live output on the Preview, its Capture screen). In this order:
  the kept files taken (K; still another's after `HANDOVER`: in memory, said in `status` and `Host::memory`), copies of
  both workers' reports asked for by the host itself (`Cmd::Tee`, so nothing piles up while K is waited for), the
  agents' queue handed to the camera worker as its lane (`Cmd::Lane`, acked within `LANE`, 3 s), then serving. The pump
  and the capture thread read those copies; on a session change the capture thread sends `capture::Cmd::Follow` (the
  window's worker reloads nothing it has; a hidden window's ticks don't run) and never touches `tap.notes`. No Sim or
  connect selection, no worker of its own, no bus or card watch, no clock, never released when idle. Only the lane's
  finished files are agents' downloads (logged, sizes kept); the window's own reports' Done and its camera notes stay
  out of `mcp.log`, a capture note goes in only beside an outcome of the host's own ask, and the outcomes of agents'
  commands go in (connect and release by their tools, deletes and favourites by the pump). The tools as headless, over
  the window's workers, but: `camera_delete` refuses items queued, running or paused in the window's queue ("X5Desk's
  window is downloading these"; cam refuses an asked delete beside a lane once more when it starts, so one that waited
  behind the window's own delete keeps off what the window's user queued meanwhile), and counts the window's downloads
  finished in this run at the camera's size as verified; `camera_release` leaves the session while the window downloads
  from the camera, its callback says it uses it, or its camera worker says something of the window's own runs there
  (`Info::acting`: its connect until the clock sync is answered, its delete, Sync time; a Disconnect would cut them off)
  (ok, "X5Desk's window still uses the camera; it stays connected"; while the window's connect opens, "X5Desk's window
  is connecting the camera; its connect goes on"); `camera_connect` never switches the album (a card the window shows
  stays, said in a note), and the session an agent's connect opened is followed by the camera's serial across the
  window's auto-connect after a lost link (`State::agent`, `Lineage`; a Disconnect, the camera's shutdown, another
  camera or the window's own connect, which sets the clock, ends it; an agent's connect the worker left for the window's
  own, begun just before, opens none), `camera_status` and `status` saying whose session it is; `status` says
  `kind: window`, whether the window's auto-connect reconnects an agent's session after a lost link (on) or a lost link
  ends it (off), and whether the window is shown (`window: {shown}`: `Attach::shown`, which `App::logic` sets at each
  pass; false while minimised, hidden or covered by others as eframe knows it: AppKit's occlusion, which includes
  another Space, and X11's fully obscured; on macOS minimised as AppKit says). Not connected while an agent's recording
  may run, the
  capture tools say it may still run in the camera. For the window: `pause` (new calls refused but `status` and the job
  tools; nothing written to the config), `quitting` (likewise while the window's quit question's Quit when done waits,
  the refusal saying the window quits once its running work ends and an agent's x5desk mcp takes over then, not Pause's
  way back), `unfinished` (renders, those of them held back while the window encodes, a recording this host started,
  agents' unfinished downloads), `recording` and `stop_own` (its Disconnect question), `stop_jobs` (every agents'
  download and render cancelled), `calls` (the log's ring), and `serve_window`, its own connection as client `window`,
  whose `job_list` and `job_cancel` work whatever the tiers say (its `job_list` calls not logged one by one; no other
  connection can claim it). Every call holds App Nap off (`cam::awake::hold`, both kinds).
  The end (`Host::shutdown`, the pump's tail): the renders swept with "X5Desk's window closed" (`host::CLOSED`), the
  recording stopped (3 s in all, its answer too), the capture copy let go of, `Lane(None)` sent and its ack waited for
  up to 3 s while the camera copy is still read (a file the detach finished is the host's), then that copy let go of;
  not acked, or the worker gone (its end stopped and saved the queue, said so): the queue's running downloads stopped
  and the queued paused here, as for a worker that does not end; then, as headless, the renders settled, the files saved
  and closed, K let go of last. No Disconnect, no worker quit: the window's session and workers live on. At most about
  6.1 s (stop, capture thread, lane); the window's render worker is ended beside them, from the sweep on (`Render::end`
  within `host::WORKER`, 1 s), so a render running there adds nothing: measured 0.12–0.15 s with an export running in
  the test's child (the real worker's own end mid-export 0.09–0.13 s), 1.1 s with the child stopped (SIGSTOP: killed
  after the second); a killed child not reaped 2 s later (a teardown hanging in the driver) has its runs read
  cancelled without it, so even then the renders settle within about 3 s. The window's
  camera worker ending first ends the host likewise (serving stops, so the fronts elect again); an attach to a gone
  worker fails at once. An attach that does not come to serving (its future dropped, a thread not started) lets go of
  the lane, the queue's running download stopped and the queue closed, and of K once the worker acked that (`LANE` at
  most, on a thread of its own).
- Takeover (M4 stage 3; the window starts it since stage 5). `mcp::window::Hosting` (unix) runs on a 2-worker runtime
  of its own: `endpoint::take` on a blocking thread, then `Host::attach` and the accept loop (`front::accept`). `take`,
  under the election's lock: nobody there (a stale socket removed), it binds as an election does; a host of this user's
  (the peer checked) gets `x5desk/yield`, a 2026-07-28 request (`_meta` as Activity sends it; `force`, `want_camera`,
  the window's token), its answer read within 20 s (`ANSWER`), the lock let go once held for 5 s (`HOLD`, counted from
  when it was taken, whichever host it asks; fronts and new `x5desk mcp` starts elect meanwhile) and taken again for
  what follows, no sooner than 50 ms after; once a host's connection ended without an answer (a stale host) the socket
  is polled under the lock as after a yield (below) and bound once it refuses connections; one that still takes them is
  asked in turn, three hosts at most, then the window is a client (`Take::Dropped`: hosts that drop the yield). The host
  (`server::takeover`) answers: `refused` ("X5Desk's window already hosts" when it is a window's; "another window is
  taking over" while another token's wait lasts); `busy` while it has unfinished renders, its own recording, a timed
  start or a delete (each listed; `camera` lent or kept; `retry_s` 5): the window's wait (`host::Lease`, 15 s counted
  from each answer to its token) refuses new `render_still`, `export` and `capture_record start` ("X5Desk's window is
  taking over once the running jobs end; try again shortly"; at the call, and again where a render reserves or a
  recording starts), and the camera is lent once when the window wants it (its auto-connect on, the camera plugged in
  for the app) and the host neither records, starts a timed recording nor deletes: a camera write in flight waited for
  (10 s, `ACT`), its session closed before the answer (a Disconnect, 5 s at most; a running download back in its queue
  with its `.part`), camera calls refused ("X5Desk's window is taking the camera over"); a wait no ask renews lapses
  (the timer), the camera then the host's again, connected again without the clock if it had a session; `yielding` (with
  what stops: downloads, the camera's session) when idle or asked with `force`: decided under the jobs' and the state's
  locks, so no render, recording or delete begins after it; every call refused from then on, before the tier gate
  ("X5Desk moves into its window; call again in a few seconds"; camera writes waiting for their turn too); `force`
  cancels its renders with "X5Desk's window took over" (`host::TOOK`) and stops its recording; the answer goes first,
  then a camera write in flight is waited for (10 s) and its serving ends: the accept loop ends (its listener leaves the
  socket: the window holds the lock), the fronts answer open requests -32603 and elect again, blocking on the lock, its
  own front shuts it down (K let go of last), elects and becomes the window's proxy, its client told
  `tools/list_changed` after the replayed handshake, and then frees the GPU's idle memory once (`Render::trim` on a
  blocking thread, not waited for, as the idle trim: a trim waits for burn calls in flight, and one stuck in a driver
  would hold the front). A front whose backend holds a GPU device in its process (`Render::held`: the app's engine
  keeps its device, burn's runtime and kernels until the process ends; R1's issue 17, measured in stage 6: after a
  1920-wide still a yielded proxy kept its Metal device, 94 MB RSS and a 158 MB footprint, 64 MB after the trim; after
  a RAFT still 260 MB RSS, 583 MB and 449 MB) starts its process again instead of electing (`Elect::restarts`, set by
  `x5desk mcp` on unix, where poll(2) waits on stdin: not macOS's devices such as `/dev/tty`). A GPU start under way,
  halted by the host's end, is waited for first (up to 5 s); self-test crashes alone hold no device; nor does an engine
  with a thread that may stay in the driver for good (a lane wedged, or a probe or trim still running after those 5 s:
  an exec waits for every other thread to end, on Linux one in an uninterruptible driver wait too), whose front answers
  on through the window as before stage 6 (`Agent::stays`). `cli` writes out everything the client was sent (however
  long that takes, unless a signal comes: a SIGTERM, SIGINT or SIGHUP while the host shuts down ends the process
  instead; one listener for the process's signals, also across a failed exec), stops stdin's reader (it waits for input
  in poll(2) outside its lock and reads under it, so nothing more is taken off stdin; every headless `x5desk mcp` with
  a stdin poll(2) waits on: a non-blocking one is read on at EAGAIN, where until stage 6 its first EAGAIN ended the
  session) and `exec`s the same executable with the same arguments (pid and stdio kept; fd 1 stays stderr's, so nothing
  another thread prints meanwhile reaches the client), only while the executable is still the file the process started
  from (macOS names it by its path: one replaced since, an update in place, is not run; Linux's `/proc/self/exe` is the
  running one). Every descriptor the process opened is closed at the exec (a driver's too, also one opened without
  CLOEXEC); those it inherited, open without CLOEXEC when `serve` began, are kept (an AppImage runtime's keepalive pipe,
  whose FUSE daemon ends and takes the mount with it once the read end closes, and its mount dir). The client's
  handshake, the lines read and not passed on and the line under way go in an unlinked temp file;
  `X5DESK_MCP_AGAIN=<pid>:<file's fd>:<stdout's fd>` names it and the protocol's stdout, and counts only in the process
  with that pid (the image the exec started; a child inherits the variable with another pid), read before the stdout
  guard: the new image writes the protocol to that descriptor (a file that cannot be unlinked fails the hand-over; a
  value of another process's, or naming stdio or a closed descriptor, is said and the process starts afresh; a hand-over
  file it cannot read ends it, exit 1, so its client sees stdout's end rather than a front without its handshake). The
  new front replays the handshake to the window's host as after any re-election (`tools/list_changed` follows) and goes
  on with those lines; a missing `--allow-dir` is only said then. Without a device the yielded host's "X5Desk's window
  took over" follows the front's "electing again", as before stage 6. The device goes with the old image (macOS: its
  IOKit user clients; Linux: its DRM descriptors): measured, the proxy then holds no device, 18 MB RSS and a 7 MB
  footprint, and opens a device of its own again once it hosts after the window. A failed `exec` is said on stderr and
  the process goes on in process as before stage 6: its device kept, its idle memory freed after the election
  (`Elect::trims`), SIGPIPE as it was (std sets it to SIG_DFL for the new image and leaves it so when execvp fails).
  Meanwhile the window, holding the lock, waits for the yield's connection to end (within 20 s,
  `POLL`) and the socket to refuse connections (50 ms polls; one still answering 1 s later, `SETTLE`, is another host,
  asked in turn), then binds; METHOD_NOT_FOUND is an older `x5desk mcp`. A front answers `x5desk/*` from its own client
  itself (-32601), so no agent asks a host to yield through it; without `force` a yield never cancels work.
  `Hosting::state`: `Starting`, `Waiting{busy}` (asked again every `retry_s` with the same token; `take_now` asks with
  `force`), `Hosting{clients}` (agents' connections), `Client{why}` (another window, "An older x5desk mcp hosts; restart
  the agent's session", one that did not answer, dropped the yield, or said it yields but did not end within 20 s,
  `Take::Silent{yielded}`: asked again every 30 s, `AGAIN`), `Failed(why)` (the endpoint, a bind error, the host's
  start: asked again only on `retry`, so no headless host yields again and again to a window that cannot host; not
  at all once the takeover's task ended, after a panic or once its host served: `Hosting::can_retry`), `Ending` (from
  the end's start on); `Hosting::on_change` tells the window each time the state changes (it repaints). Each `Client` or
  `Failed` reason is also a line on stderr (`x5desk: agents: <why>`) and in the agents' log (`X5Desk's window does not
  host: <why>`, the host's file), once until the reason changes or the window serves. Until the outcome the window's
  camera worker connects no camera plugged in on its own (`Tap::defer`, which the window sets: it would race the host it
  takes over from for the USB claim, and a claim another process refused is never retried); every outcome but a wait
  without a lend lets it go, and so does one takeover that lasts longer than `window::DEFER` (`ANSWER` + `POLL`, 40 s: a
  process holding the election's lock for good must not keep the window's camera unconnected while nobody hosts); a
  camera plugged in meanwhile is connected then, as the plug would have, unless a connect of the window's began
  meanwhile (any connect stands for the deferred plug's: never two claims). When a host lends (its state `Waiting` said
  first), and once the window bound and has the kept files (before it serves) unless its camera came on after a lend's
  connect (then the window's Disconnect meanwhile stands), the window's own connect (the clock set) goes to its camera
  worker if it wants the camera and the worker is off; what the window wants is read before each ask from a copy of the
  worker's reports asked for then (its first report, the current `Info`) and let go of at once. Its outcome is read from
  another such copy within `window::CLAIM` (5 s; after a lend within the host's `retry_s` if shorter, so its next ask
  comes before the host's wait lapses). After a lend, a yield or a stale socket (`Take::Bound(_, after)`: a host was
  there) it is `cam::camera::Cmd::Claim`, quiet (no Connecting said for 300 ms, `camera::SHY`, no note of a refusal by
  another process's claim), and one refused as another process's claim (`Info::held`) is tried again every 250 ms
  (`window::TRY`: that host let go of the camera before its answer or the kept files, but its link's I/O thread lets
  go of the USB claim on its own a moment later); a lent camera still refused at the bound gets one plain connect more
  (the Camera pane's note), not retried while the window waits (once bound, the window connects again). With nobody
  there before it is one plain connect, as the plug's would have been: refused, the note comes at once and decides.
  None goes after the bound; one still under way there is waited for up to `window::SETTLE` (1 s from when it went):
  refused as another process's claim it counts as refused; on, failed otherwise, Connecting said 300 ms or more after
  it went (a quiet one says nothing before it got past the claim) or no outcome by then: past the claim. While a
  connect the claim did not send is under way it waits for the worker's reports (it sends nothing then). The window's
  end stops it within 100 ms (`window::LOOK`): no connect more, the deferral kept; a claim or the takeover's task that
  panics still lets the deferral go (a guard in each); the task's guard also clears `bound` (below) however it ends, and
  after a panic says `Failed` ("the takeover's task panicked", nothing asks again) rather than `Starting`. Bound and the
  last connect refused so too: the camera is held by no host of this endpoint, so by a host on another endpoint (another
  XDG_RUNTIME_DIR or XDG_CONFIG_HOME) or another app: a split endpoint. After quiet tries the verdict is one plain
  connect's more (waited for as above): refused, its note is the Camera pane's (as a refused auto-connect was before the
  window hosted); through (the other process let go meanwhile), the window serves. Split, the window does not serve (its
  socket removed, its host ended where the window's end finds it, `Me::shut`, the backend reopened for the next,
  `Render::reopen`), says why (`Client{why}`, `window::SPLIT`) and tries the camera itself no more (as a refused
  auto-connect was never retried before): once its camera is connected (the user's Connect, a replug's auto-connect,
  read from a copy of its worker's reports) it binds and hosts; and every `AGAIN` (sooner on `retry`) it asks its
  endpoint with `x5desk/look` (`endpoint::seen`, no election, nothing yielded; the host answers its kind and whether it
  holds the camera, a session or one opening): a host there that holds the camera, a window's, or one that does not say
  (an older one) is asked as at first (a headless one lets go of the camera as it yields, and the window connects it,
  the clock set; a window refuses: `Client`, no more looks); nobody there, or a headless host without the camera, is
  left alone (no yield for nothing). Not detected: its auto-connect off, the camera not plugged in for the app or on
  Wi-Fi (it hosts; its agents' `camera_connect` gets "in use", as a headless host's); misread: another app holding the
  camera (it reads as a split), a host of its own endpoint stuck past `ENDING` still holding the camera after it handed
  the kept files on and past `CLAIM`, a host that ended on its own and removed its socket just before the window's start
  while its USB claim was still going (no host was there for the window: one refusal decides; it hosts once its camera
  is connected). Its wrappers of the window's host methods (`unfinished`, `pause`, which holds before it hosts too,
  `stop_jobs`, `calls`, `memory`, `recording`, `stop_own`) and `local()`, a socket pair whose other end is served as
  client `window`; `handle()` gives the window's other threads a `Local` (weak: an end past its bound leaves no host
  alive in it while Activity keeps one; its state, `Ending` once gone; `conn()`, that connection, none once the end
  began; `way()`, how to reach its host: `Own` once it has one that is not closed, `Wait` from just before its bind
  until then (`Ask::bound`, set by `take` on its blocking thread before the bind, so no connection begun after a look
  that saw it goes into the backlog of the window's unserved socket; one begun just before can, see TODO; cleared, with
  `Release` after any change to the host, when the bind fails, after a split or a failed attach, and when the takeover's
  task ends; `way()` reads it before the host, so a look that sees the clear sees the host), `Endpoint` otherwise). The
  end (`end_async`, `end_blocking(bound)`, its drop):
  calls refused ("X5Desk's window is closing…"), a takeover under way given up (its lock wait and its reading stop), an
  attach under way dropped (it lets go of the lane and K; one done as the end began is ended by it), the accept loop
  ended (the socket goes: the window holds no lock), a split host's end waited for, `Host::shutdown` (the attached end),
  then the runtime ended with `shutdown_timeout` in what is left of the bound, never a plain drop (it blocks; on a
  runtime's thread, where tokio ends no runtime, the wait and that end run on a thread of their own). `window::END`
  (7 s) lets the attached end finish (stop 3 s, lane 3 s, the render worker's end beside them); a shorter bound leaves
  the rest to the next host.
- Render worker (M4 stage 4; the window's host's backend since stage 5). A host of X5Desk's window never renders on the
  window's device (its policy panics on an uncaptured error, and burn submits from threads of its own): its backend is
  `mcp::remote::Remote` (unix), every `Render` call one request line to a helper child, `x5desk mcp render-worker`,
  which runs M3's engine unchanged (`export::agent`, `Policy::Log`, its own device, its own `gpu-check` child, its
  lanes). The child starts at the first call that needs it (`check`, `start`, `submit`: about 0.3 s with its check and
  start on the M4); the catalog is the one the window built in process (the tools list at once), `gpu` a snapshot of the
  child's last report (`Off` before any child and after one ended), `probe`, `wedge` and `trim` go only to a child that
  runs (a probe with none finds no lost device), a submit to a child whose GPU has not started starts it first with the
  newest start's options. The protocol (`worker`): JSON lines, `"v": 1` in every one (another version is an error both
  ways), requests with an id (`check`, `start`, `halt`, `probe`, `submit`, `wedge`, `trim`, `cancel`) answered `ok` or
  `err`, and lines of the child's own: each run's state when it changes (a `Run` is a mirror of them; its cancel is a
  line), the GPU's state when it changes (a failure's countdown counted on in the parent), its start's log lines, `bye`
  before an idle exit. Each call runs on a thread of the child's own, so a start never holds a cancel up. The child
  opens the `.part` the host reserved again by its path (no link followed, never made or truncated) and takes it only
  while it is the reserved file (its identity: renders never go to FAT or exFAT); the identity's birth crosses as text
  (no i128 in a JSON value), an endless eta as a string, a cache dir that is not UTF-8 as its bytes. Its stderr (driver
  prints, 64 KiB a child), its start's log lines and what the parent says of it (its start, its end, another version)
  go to the host's log as `gpu: …`, scrubbed: the host gives `Remote` its log at its start (`Render::log`, let go of at
  its end), so a worker that never reached a GPU start (one that crashes in its check) is in the log too; lines to the
  child go through a thread of their own, so no caller waits on its pipe. The child gets its stdio only
  (`remote::stdio_only`, M4 stage 8a; crate `child` since 2026-12-21): every other descriptor is marked close-on-exec
  between its fork and its exec
  (Linux `close_range(CLOSE_RANGE_CLOEXEC)`, else `fcntl` up to the highest open one plus 1024, within the soft
  `RLIMIT_NOFILE`), so a socket or pipe another thread of the window makes just then (macOS marks std's close-on-exec
  only after it made them) does not stay with it past its exec: the window's endpoint listener stayed connectable, a
  socket pair's peer never saw its end, for the worker's life; std then forks for the spawn instead of `posix_spawn`.
  From its fork to its exec a child holds a copy of every descriptor, close-on-exec or not, as any spawn's does
  (`posix_spawn`'s too, in the kernel); no cleanup shortens that moment, so mcp's tests start every child through
  `remote::spawn` under a shared hold of `remote::FORKS`, and the stale-socket checks (`endpoint`'s `election`,
  `client_only`, `remote`'s `stdio_alone`) close their descriptors under it alone: without it they failed in 9 of 10
  runs of `remote:: endpoint::`. What the process inherited is kept
  (`remote::inherit`, noted first in the window's `main`, at `x5desk mcp`'s serve after a start again's hand-over and
  at the render worker's start: the descriptors open without close-on-exec then, each kept while it is still the same
  file), so an AppImage runtime's keepalive pipe and mount dir still reach the worker, which keeps the mount when the
  window dies first, as before (`remote::tests::inherited_noted`: the test binary run again with an inheritable pipe
  end notes it and its shell writes to it). Marking rather than closing keeps std's own pipe for an exec's error, so a
  worker that does not start still says so (`exec_fails`). The headless host's `gpu-check` child and the worker's are
  started so too, and mcp's tests start their own children so; so does every other child of the window and of the
  tests (crate `child`). The child ends at stdin's EOF (its runs
  cancelled, the states they reached sent, up to 0.5 s) and after the host's trim period (5 min) without a run or a
  request, counted from its last run's end or its last answer (a trim does not count, though one under way holds the
  exit back): not an error, one log line, nothing fails, and a call it left unread goes to the next child.
  Ended otherwise (killed, crashed, another version), every run it had that was not finished reads failed "X5Desk's
  GPU worker for agents ended (signal 9, SIGKILL)" (one cancelled already reads cancelled), a call waiting for it fails
  likewise, the log says so ("the window's GPU is untouched"), and the next GPU call starts another on M3's schedule
  (`remote::RETRY`): at once after a child that worked (it answered a call, and its GPU's start if one was asked), else
  after 60 s, then every 10 min, the GPU reading failed with the countdown meanwhile; no lane is wedged by a child's end
  (a new child's lanes are its own). Its end is seen at its stdout's end and apart from it (its exit looked for every
  50 ms, its reader then given 0.5 s for the lines it left): another process may hold that pipe open (a fork elsewhere
  in the window inherits it before std marks it close-on-exec). A child whose device was lost (it reports `Dead`, or
  answers a probe with an error) or that reports a wedged lane is retired: no call goes to it any more, the next GPU
  call starts another at once (no step of the schedule; the GPU reads off until then, so GPU tools are not refused),
  and it ends: lost, its runs not cancelled read failed "the GPU device was lost (…)" at once (a run's last state is
  never written over, by a state line read meanwhile either) and its stdin is closed;
  wedged, once its other runs ended (the other lane's render finishes there; the stuck run is the one the host
  settled); either way killed if it still runs `host::WORKER` after its stdin closed. A wedge goes only to the child
  with a cancelled, unended run on that lane (none: nothing, the stuck thread went with its process), and
  `Render::epoch` (the number of children started) lets the host's poller handle each child's loss, not one per host;
  a run's `Run::epoch` is its child's, so a loss stops only that child's runs (a retired one finishing its renders
  beside a stuck lane goes on through a later child's loss). A probe goes to the newest child when it runs, which may
  be newer than the one the poller started it under: its failure is the host's loss only if `Render::epoch`, read once
  the probe ended, still gives the number it started under (a newer child's loss is its own, its retirement fails its
  runs). The runs being in a process of their own
  (`Render::isolated`), a run settled stuck keeps no timed recording off (`Shared::wedged` is not set: a crash in the
  worker never ends the host or its timer); renders and timed recordings still exclude each other while both run.
  The host's end ends it (`Render::end`; the in-process engine does nothing there):
  stdin closed (retired ones still running too), killed after `host::WORKER` (1 s), reaped, its unfinished runs then
  reading cancelled (one whose submit it answered just before it ended too; one not reaped 2 s after the kill without
  waiting for that); no child starts
  after that (a straggler of the ending host gets "…ended with its host") until `Remote::reopen`. On a host of the
  window a submit whose job's cancel came (the end's sweep, which ends the worker so its calls fail, or job_cancel)
  settles cancelled, also when the submit then fails; a headless host's failed submit stays failed. `Remote`'s drop
  kills and reaps one that still runs. The window's
  encoders: `Attach::encoding` says what the window encodes now (a live output, the user's export; read on the host's
  threads like `uses`). While it does, an agent's export waits before its lane (`LiveSt::Waiting`, its `.part`
  reserved): `job_status` shows `state: queued`, `phase: window_encoding` and `waiting_for: "X5Desk's window is
  encoding: <what>"`, the watchdog leaves it (it has no run), `job_cancel` ends it at once, and it counts as an
  unfinished render (`unfinished`, `job_list`); once the window is done the poller submits the waiting exports in the
  order they came (the GPU down meanwhile: parked for the start task). Stills never wait. An export already on its lane
  goes on. The headless host has no flag and renders in process, as before.
- The window hosts (M4 stage 5; Linux and macOS: `main::hosting`; on Windows the window stays a client, as before).
  `App::new` starts `mcp::window::Hosting` whenever `endpoint::path` gives an endpoint (under the hook
  `X5DESK_MCP_ENDPOINT` alone: without it nobody hosts), also with no tier enabled (it then lists no tools): the tiers
  come from the agents' own tiers file only (the user's `<config>/x5desk/mcp`; under the hook `agents=`'s `<dir>/mcp`,
  or `X5DESK_MCP_TIERS` without `agents=`), never from the window's settings. Its `Opts` as a headless host's: the
  user's agent folder, log and kept files (under the hook those in `agents=`'s dir, else `$TMPDIR/x5desk-window-<pid>`),
  no `--allow-dir`, `gpu_child` this executable; its backend a `Remote` over `<this executable> mcp render-worker`
  (`--gpu=<pick>` when the window runs on a GPU of its own pick) with the catalog from the app's tables
  (`export::agent::catalog`, no engine made), so the window's GPU never renders for agents. `Attach` from the window's
  workers: `Cam::cmds`, `Capture::cmds`, `Cam::tap`, `queue`, `auto`, `sim` (`msim=`), `uses` (the live preview runs:
  the tap's frame channel; a running live output shows the Preview, `live::Live::now`; the Camera place shows: a flag
  the UI sets each frame, kept while the window is hidden) and `encoding` (the RTMP stream running, `Live::now`, or the
  user's running video export, `Exp::running`, which its export thread sets: "its live stream (RTMP)", "its user's
  export <name>"), all read without a UI frame. The camera worker starts with its plug-in connect deferred (`Cam::new`'s
  `defer`), which the takeover lets go of (Takeover, above); a runtime that cannot be made lets it go at once.
  `App::on_exit` (Close and a plain Quit once the quit question let them, a logout, restart or shutdown through
  `terminate:`; so do the lost GPU alert's restart, whose new process takes over again, and the test hooks' closes): the
  exit's watch first, bounded by `ENDING` (5 s) plus `window::END` (7 s), then `Hosting::end_blocking(END)` (the socket
  removed, the fronts elect again, the attached end, the render worker ended within `host::WORKER`; said on stderr with
  its time when it hosted), then the editor's and Lab's runs. A lost device can also end the window by egui's renderer
  panicking out of the event loop before the alert shows (seen with `gpu-lose` here): no `on_exit`, no restart; the
  App's drop while the panic unwinds ends the hosting first (`Hosting`'s drop, the same bound: an agent's export is
  settled as the window's close). A window that dies without either (SIGTERM, a crash) leaves a stale socket a front
  replaces, its render worker ending at its stdin's end and its renders settled by the next host. Activity reaches the
  window's host over `Hosting::handle`'s connection (client `window`: its Cancel buttons work whatever the tiers, its
  reading is not logged) once the window has a host (its claim too), waits from the window's bind until then (nothing
  written to a socket nobody reads yet), else uses the endpoint (another process hosts, or the takeover has not bound).
  Settings' AI agents says who hosts from `Hosting::state` (`settings::hosts`: this window with its agents counted, the
  wait for a busy host, another window, an older `x5desk mcp`, the split endpoint in the danger colour with mcp's reason
  as its tooltip, a failure) or why the window hosts none (its endpoint's error, its runtime's: `hosted`, `hosts_line`
  in main.rs). Hooks: `msim=<dir>` (the window's camera is mcp's simulated X5 in `<dir>`, plugged in for the app, its
  own camera and capture workers driving it; `Attach::sim`; one camera and one fake card with the `x5desk mcp --sim`
  processes given `mcp-sim-dir=<dir>`, `sim::ALBUM`), `drate=<MB/s>` (that camera's rate per connection), `close=<file>`
  (closed as by its close button once the file exists, also while hidden), `takenow=<file>` (the hosting's "Take over
  now", `Hosting::take_now` through `Local::take_now`, once the file exists and the window waits), `lostfile=<file>`
  (the lost GPU alert's
  `lost=` choice made once the file exists), `exportfile=<file>` (`export=` and `frame=` queued once the file exists),
  `arows` (the agents' jobs as Activity's worker read them last, on stderr); at its end a hook run says what the Library
  lists as downloaded and the camera's download rows. Tests (`app/tests/window.rs`, `harness = false`: run in plain
  `cargo test -p app` where a display exists, a GUI session on macOS or `DISPLAY` on Linux, else said and passed; the
  real-X5 run's rules, `window/x5.rs`' `checks`, first on every run, displays or not; with `X5_CAMERA_WINDOW` that run
  alone, see mcp's tests below): the
  window hosts (`kind: window` for a 2025-11-25 and a 2026-07-28 client, its connect the only one with the clock,
  `album_download` over the lane, `capture_mode` through its capture worker, `render_still` in its `render-worker` child
  (`mcp render-worker` its command line), its Library and Exports untouched (no media under its home, no job of its
  Exports printed, the agent's download not in the Library's downloaded list nor the download rows), closed by the hook
  while an agent's export runs: exit 0, a front hosts headless within the bound on a new socket, the export settled as
  "X5Desk's window closed", the worker gone), the takeover of a headless `--sim` host on the same dir (one connect of
  the window's, no refusal said), SIGTERM mid-export holding the camera (of two fronts one hosts, the export settled
  cancelled "its host ended before it finished", the worker gone, `usb.lock` free), the split endpoint (one refusal
  noted; again with the kept files shared, as Linux's split with one XDG_CONFIG_HOME: the window waits `HANDOVER` for
  them, keeps its own in memory and refuses, the other host's jobs and kept files untouched), Activity's Cancel reaching
  the window's host, over the window's own connection with every tier off (`actown`: not logged, nothing of its own over
  the endpoint), over the endpoint while a busy headless host runs an agent's export and then over the window's own once
  the window took over (`actswitch`), Settings' line (`card`: hosting, a second window, an older `x5desk mcp` the test
  plays, the split endpoint), a second window (a client that says why, its camera auto-connected), the hook without an
  endpoint (nobody hosts, the camera connected at once), `uses` (the Camera place with the live preview asked for, the
  Camera place alone, an OBS output on the preview alone: each keeps the session at an agent's `camera_release`),
  `encoding` (an agent's export held while the user's export runs, begun by `exportfile=` once the render worker is
  warm; the window and its worker on the window's `--gpu` pick), the tiers from `<agents>/mcp` alone (none: no tools;
  closed with no client, the socket gone), the lost GPU (the alert's restart through `on_exit` and egui's panic through
  the drop each settle an agent's export as the window's close, a new window takes over); `app/tests/mcp.rs` `sim_dir`
  (two `--sim` processes on one `mcp-sim-dir=<dir>`: one camera, one agent folder and kept state); mcp's `window::tests`
  `split`, `split_connect`, `split_at_once`, `split_here`, `split_window`, `split_end`, `claim_again`, `claim_late`,
  `claim_lets_go`, `claim_waits`, `claim_end`, `claim_panics`, `drive_panics`, `lent_again`, `defer_bound`,
  `bind_error`, `bind_error_deferred`, `attach_fails_deferred`, `deferred`, `deferred_client`, `handle`, `bound_first`,
  `worker_gone`, `way_bound_first`, `local_past_end`, `remote::tests::split_reopen`, `sim::tests::usb_lock`; app's
  `tests::host_reads`, `worker_gpu`, `worker_cmd`, `acancel_file`, `agents_line`, `activity::tests::own_or_endpoint`,
  `own_waits`, `own_attaches`, `cancel_after_an_answer`, `read_order`, `settings::tests::hosts_line`, `agents_card`;
  cam's
  `camera::tests::deferred`, `deferred_opening`, `deferred_connect`, `held`, `claim_quiet`.
- The switch tests (M4 stage 6; `app/tests/window.rs`, real processes on the simulated camera, the hooks above):
  `switch` (the design's §8 steps 1-3 and 5: headless A on the dir with a 2025-11-25 client, B proxying with a
  2026-07-28 one, B's export on A's GPU and A's download at a crawl, `mcp-sim-rate`, when the window starts with
  Activity showing agents, `arows`: the window waits, the camera lent, A's session closed and its download back in the
  queue, the window's connect with the clock, A's new renders refused `LEASED` and its camera calls `LENT`; B's export
  ends, A yields at the next ask: both clients reach the window's host, the 2025-11-25 one told `tools/list_changed`,
  A's process started again without its device; the download's handle goes on, on the window's lane, whole in the agent
  folder and not in the window's Library; Activity read over A's endpoint through the wait, its connection open at the
  switch, and over the window's own connection after; an agent's recording through the window, the window closed by
  the hook: a front hosts headless, the jobs as they ended, the recording stopped, its clip on the shared card, nothing
  under its home, config, data or cache dirs), `natural` (the busy host's export runs to its end: published and
  `done`, then A yields at the next ask, not forced), `takenow` ("Take over now" mid-export: the render ends `TOOK`, no
  file left), `records` (A records: not lent, the window does not connect over several asks; after the stop A yields and
  the window connects with the clock, its album listing A's clip), `lease` (the waiting window killed while lent: A's
  wait lapses after `LEASE`, A connects again without the clock, its export goes on, never ended by the lapse, new
  renders taken), `force` (taken over while A records: the recording stopped, its clip listed through the window),
  `kill` (SIGKILL to the hosting window: a front hosts, the worker's export settled `renders::GONE`, the lane's download
  waits for `camera_connect`, then ends whole), `proxygpu`
  (the yielded proxy holds no GPU device and less memory, by `ioreg`'s user clients on macOS, the DRM descriptors on
  Linux, `ps` and `footprint`; a pipe it inherited without CLOEXEC still open; its `--allow-dir` gone meanwhile only
  said; it hosts and renders again after the window; the device checks skipped on Linux without a device file, a
  software Vulkan), `noexec` (that start again failing, `mcp-noexec`: the process goes on in process, its device kept,
  a SIGTERM then said once), `takeover` (no device: the front's lines in their order before stage 6);
  `switch` and `kill` check the download resumed: the next lane's first GET of the file under way (`camera.log`)
  starts where its sidecar said the rest begins (read while nobody writes it: at the lend, after the kill);
  `app/tests/mcp.rs` `sim_album` (a photo and a delete through one `--sim` process listed by the next, and back),
  `again_afresh` (an `X5DESK_MCP_AGAIN` of another process's, naming stdio, closed descriptors or nothing: started
  afresh, stdout the protocol's), `again_refused` (a hand-over the new image cannot read: exit 1, stdout's end);
  mcp's `sim::tests::shared_card`, `unread_kept`, `front::tests::starts_again`, `signal_in_again`,
  `window::tests::restarts`, `cli::tests::reader_stops`, `tty_reader`, `written_all`, `handover_format`,
  `again_value`, `inherited_kept`, `exec_failed` (SIGPIPE as it was after a failed exec), `exec_moved` (no exec of an
  executable replaced since the start); app's `export::agent::tests::held` (a start failed after its device opened
  leaves it held, `Agent::failed`), `held_stays` (not held while a lane is wedged or driver work outlasts the wait).
- The window's quit (M4 stage 7a; `main.rs` `App::logic`, `quit.rs`, `inbox.rs`, `finder.rs`). `App::logic`, eframe's
  hook before each UI frame and alone while the window is hidden after a repaint request (twice in a discarded pass),
  draws nothing: macOS's occlusion (`HIDDEN`, above), whether the window is shown (minimised, hidden or covered by
  others as eframe knows it: AppKit's occlusion, which includes another Space, and X11's fully obscured; on macOS
  minimised as AppKit says; agents' `status` `window.shown`), the window's inbox (`inbox.rs`: what other threads and
  AppKit's callbacks ask, finder.rs's style, each push a repaint, taken with `mem::take`; `Ask::Close`, a close as by
  the close button, from macOS's plain Quit and the hook's `askclose=`; `Ask::Open`, an agent's `open_file` with its
  answer (stage 8b); `Ask::Show`, the hook's `uopen=`: a file opened as the user opens one, the Library shown with it;
  `Ask::Edit`, the hook's `pedit=`: the project changed as an edit changes it, only counted here and made by the next
  UI pass, so no ask touches the project and `finder::ASKS` misses no edit), and the quit trigger. A close requested
  (the close button, Alt-F4 as eframe delivers them, the macOS Quit rerouted) while work would end with it
  (`quit::Work`: agents' renders and a recording an agent started through the window's host, `Hosting::unfinished`, only
  while the window hosts, so none while another process hosts and none on Windows; the user's exports running or
  waiting, `Exp::busy`; a running live output, `Work::live`, Go live on, `Live::is_live`, the menus' stage 1), or while
  the project has changes neither saved nor dropped (`quit::would_ask`, both read fresh at the close:
  `Editor::modified`, `App::work`), is held up with `CancelClose`, a minimised window restored (`Minimized(false)`, and
  `Focus` again once the pass no longer sees it minimised: winit's macOS focus does nothing
  while the window is still miniaturised, and both went out in one batch; on macOS the pass asks AppKit whether it is,
  as egui hears only of its own `Minimized`, stage S9d), on macOS a hidden app unhidden and the app activated
  (`activateIgnoringOtherApps`, as winit's `Focus` does for a window that is not minimised: the Dock's Quit leaves
  another app in front), the window focused, and `ui` shows the unsaved project's question first while the project
  has such changes (below; the trigger's last step chooses, `unsaved::first`), else the quit question (macOS's plain
  Quit has restored the window and activated the app already, above): each agent's render with its share made and its
  file, an agent's recording with its time (and when its timer stops it), "Your export: N running", "Live outputs: they
  stop", and, beside those, "Downloads continue when an agent next uses X5Desk" while agents' downloads are unfinished
  (`Unfinished::downloads`; a quit does not end them, so they alone ask nothing). Live outputs run until they are
  stopped, so Quit when done never waits for them (`Work::done`): with only those running the question offers Quit now
  and Cancel (`Work::waits`), and with agents' work or the user's exports too the outputs stop when the window closes.
  Whether it offers Quit when done is settled as it first shows (`quit::Ask::first`, `Ask::offer`), so its buttons
  stay put under the pointer while the work changes: one that showed for live outputs alone does not gain it when an
  agent's render begins, one whose work ended keeps it ("Nothing is running anymore."). A close while the quit
  question is up leaves it alone, even with changes made under it since: its own close asks about those (below).
  Not asked at all: the session's end, which quits at once (on macOS through `finder.rs`, unsaved changes lost, as the
  user decided; whether Linux's and Windows' session's end reaches the window as an ordinary close, which would then
  ask, is not known yet: their checks by hand), and the lost GPU alert's restart (`MAY_CLOSE`), whose alert shows only
  at a start, over a new project, before anything is edited. An agent's export the window's encoder holds back
  (`Unfinished::held`, the renders' `waits`) says what it waits for: "waits for your export" (waited for: it starts once
  the user's export ended) or, while the RTMP stream runs (`Work::stream`), "waits for your RTMP stream, which ends with
  X5Desk": the stream ends
  only with the window and the question is modal, so nobody could stop it, and Quit when done waits for neither (the
  close's end sweeps the export). While it shows, the screen under it takes no keys, as under the Export sheet (the
  Capture place's Space would press the shutter); Escape and a click outside it are its Cancel; it is drawn again each
  second (`quit::show`), so an export's share and a recording's time stay current
  whatever else repaints. Quit when done refuses agents' new calls (`Hosting::quitting`, `Host::quitting` beside
  `paused`: as under Pause, status and the job tools still answer, but the refusal says the window quits once its
  running work ends and an agent's x5desk mcp takes over then) and closes once no render (but those the RTMP stream
  holds back) and no export is left and an agent's recording, if any, has no timer (`Work::done`; the end stops it) or
  ran past its timer for `quit::GRACE` (10 s: the host's timer stops it then and tries again every 5 s while that fails,
  the link lost; the close's end makes the last try; one the camera has not shown capturing runs out `host::LATE` and
  its seconds after the start's answer at the latest, `Rec::ends_in`, so a camera gone before it began holds the quit up
  no longer), looked at every 250 ms meanwhile, hidden too; its wait shows Quit now and Cancel. Quit now closes at once.
  Both closes (`App::quit_close`) first read the project again: changes made under the question that are neither saved
  nor dropped (`unsaved::pending`: a tracking, auto framing or auto edit run that ended meanwhile, an editor dialog's
  pick on Linux or Windows) end the question (Quit when done's wait too, agents let on again) and make it a close as
  any other, without `MAY_CLOSE`: the trigger holds it up, the window shown, for the unsaved project's question, whose
  Save or Don't Save asks for the close again (the quit question then follows while work runs). Both go through
  `on_exit` as any close (agents' renders swept "X5Desk's window closed", the agent's recording stopped, the user's
  exports cancelled by `Exp`'s drop); Cancel lets agents on again after Quit when done (agents' Pause untouched), also
  while it waits. Nothing unfinished: no question, the close goes on. Closes that must
  go through set `main::MAY_CLOSE` first: the test hooks' (`close=`, the screenshot's, the run's end with its queue),
  the lost GPU alert's restart, the question's own answers. Nothing new repaints at frame rate (Linux's frames as
  before: the pass draws nothing and asks for nothing unless a close is held up; the question's fade-in is egui's
  Modal's, a repaint each
  pass for about 0.2 s, unpaced by vsync on a locked screen). macOS's Quit reroute is in macOS, above. Tests
  (`app/tests/window.rs`, answers by `quitq=`): `quit` (an agent's export of synth1800, the close asked by `askclose=`:
  `cancel` leaves the window, the export and agents' calls (`camera_status` answered), a hook's close after it asks
  nothing; `now`, an agent's slow download beside, asks with both lines (the export's, the downloads' note), closes, the
  export settled as the window's close, the download left unfinished for the next host, a front hosts; `when-done`
  waits, a new `render_still` refused with the quit's text and `job_status` answered, and closes by itself once the
  export ended (the agent's `job_cancel`), then hands back; `when-done+cancel` lets agents on again and leaves the
  window and the export; `when-done+now` closes), `quitrec` (an agent's recording on the simulated camera listed with
  its time: stopped by `now`, or by the close `when-done` makes at once; a timed one listed with its timer, `when-done`
  waiting for the timer's own stop; one clip more on the shared card each time), `quitexp` (the user's `export=` listed,
  cancelled by `now`: nothing left in its folder; with `when-done` one of synth72 ends done, its file whole, then the
  window closes by itself; waiting for the hook's "queued" line, not a fixed time), `quitshot` (the question's
  screenshot over the user's export, nobody answering; the screenshot's close then goes through), `noquit` (nothing
  unfinished, or only an agent's download, which goes on later: no question), `quitcl` (the window waiting as a headless
  host's client while it runs an agent's export: no question, the export goes on there; with the user's export running
  in the window the question lists that alone), `quitrtmp` (the window streams to RTMP, `rtmp=` to a port nothing
  listens on, so its publisher keeps trying and the stream runs: an agent's export held back by it is listed as waiting
  for the stream, then the live outputs' line, Go live being on, and `when-done` closes at once, waiting for neither,
  the export settled as the window's close), `hidden` (minimised by
  `min=`: `status` (`window.shown` false), `camera_status`, `job_list` and an `album_download` answered with no UI pass
  drawn; a close asked then restores it and asks, the UI passes unchanged until it showed again, on macOS AppKit's
  occlusion read by the passes run while it was hidden (counted under the hook, whatever AppKit reports, so a locked
  screen does not skip it), fewer than ten a second (no logic-only spin), the window focused again once it shows,
  `window.shown` true after), `hiddenwd` (Quit when done answered, then the window minimised by `min=`: once the agent
  cancelled its export the window closes by itself still minimised, then hands back), `reroute` (macOS: the menu's Quit
  asks, a plain quit event asks, the window's own by `aequit=` and the test's where sending it needs no consent prompt,
  else said and left out: here it would,
  `AEDeterminePermissionToAutomateTarget` -1744; a plain quit while the app is hidden by `hide=` unhides it and asks; an
  `odoc` by `aeopen=` still reaches the window; once the Library is idle with that file, a logout's quit, `rlgo`, quits
  without asking and `on_exit` hands back; the handler's line at each plain quit, `unhidden true` for the hidden app's;
  the logout with the window minimised and another app in front goes by no handler: no handler's line), `quitmin`
  (macOS, stage S9d: the window minimised as by its yellow button, `minfile=`, an agent's export running; the Dock's
  Quit with another app in front and Cmd-Q have their handler restore it and activate the app at once, `restored 1`,
  its line before the question's, and the hook's `askclose=`, which no handler sees, is restored by the pass, which
  focuses it once it shows; each question drawn and answered by its buttons through `press=`, Cancel, Cancel, then
  Quit now; it fails without the handler's half, its line missing, without agents' work read at the quit, `nothing
  unfinished`, and without the pass's half, on a locked screen at the first round's `status` not shown, where no
  occlusion event comes and only AppKit's read says minimised), `minidle` (macOS, stage S9d: minimised by `min=`,
  egui's own `Minimized`, and restored as from the Dock, `minfile=`'s `restore`: shown again, `status` too, and drawn
  again, a rail place pressed, which fails without the pass putting egui's flag right; then, nothing unfinished, the
  Dock's Quit on the minimised window leaves it as it is, `nothing unfinished`, and it closes unseen with no question,
  which fails with the handler restoring whatever is unfinished), `quithand` (macOS, stage S9d: the handler's effects
  alone, the pass showing nothing under the hook's `norestore`, only the user's own export running; the Dock's Quit on
  the window minimised with another app in front: `restored 1`, which fails with `finder::ASKS` never stored (the
  pass's word, which counts the user's exports), the question, `status` shown again, which fails without the handler's
  `deminiaturize:`, the app active again; then on the app hidden by `hide=`: `unhidden true`, the pass saying the app
  shown, which fails with neither the handler's unhide nor its activation, as activating a hidden app unhides it too;
  Quit now cancels the export), `unsaved` (the menus' stage 1, below: the unsaved project's question and live outputs as
  work). A locked screen or a sleeping display keeps the app from becoming active, so `quitmin`'s two checks of that and
  `quithand`'s one then say "not reached" (`window: <case>: NOT REACHED …`, and the run's last line `window: done in …
  s; NOT REACHED: …` instead of `window: passed …`; the run still passes) while their rounds go on; `quithand`'s also
  where macOS's cooperative activation refuses the app's own quit event (`aequit=`) on an unlocked screen (`reached_or`;
  the Dock's real Quit activated X5Desk, by hand on 2026-12-14); all else there is a plain check, as AppKit minimises
  and restores and the window draws on a locked screen too; app's `quit::tests::work`, `held`, `live` (a live output is
  work, listed, never waited for), `asks` (`would_ask` and `pass_would_ask`), `buttons` (the question's buttons, Escape
  and a click outside it answer as they say, by AccessKit's nodes; no Quit when done in the wait, nor with only live
  outputs; drawn again within a second), `pressed` (the hook's presses of them by name), `offer` (Quit when done's offer
  settled as it first shows: kept once the user's export ended, not gained by a live-only question when an agent's
  render begins), `answers`, `inbox::tests::asks`, `finder::tests::quit_reasons`, `finder::tests::poisoned_read` (the
  handler's read of agents' work through a poisoned lock caught, counted as unfinished), `l10n::tests::gb` (the source's
  "anymore", en-GB's "any more"); mcp's `tests/attached.rs` `unfinished_downloads`, `quitting`, `tools`
  (`window.shown`), `remote::tests::encoder` (`Unfinished::held`).
- The unsaved project's question (the menus' stage 1, `unsaved.rs`; the user's decision "ask everywhere"): Save, Don't
  Save or Cancel, the window's own question in the quit question's look (`quit::frame`, `quit::BACKDROP`), drawn by
  `App::ui` after the CentralPanel over whatever place shows, before the editor's New and Open… (its Project popup's
  `Editor::want`: with changes not saved it only asks, `Editor::replace`, the window answers and goes on) and before
  every close while the project has changes neither saved nor dropped (the trigger above; its last step chooses this
  question over the quit question). Save switches to the Edit place and saves to the project's file, a failed save's
  error shown there and the close (or New, Open…) cancelled; an untitled project goes through Save As: the question
  waits hidden (`Ask::saving`) for the editor's pick, which it takes whatever place shows (`Editor::save_as`,
  `Editor::saved_as`; the editor's other picks wait for the Edit place), and goes on once saved, cancelled with the
  dialog. Save As, and Open… after the question, are refused while another of the editor's dialogs is up (Linux,
  Windows: their dialogs leave the window usable): "Close the other file dialog first." on the Edit place, the question
  cancelled; so are the Project popup's Open… and the menus' Open Project…, Add Recording… and Save Project As… (and
  Save Project on an untitled project) when they would open their dialog at once (`Editor::open_dialog`,
  `Editor::add_dialog`, `Editor::save_dialog`). While the question is up, Save As's wait included, the Project popup's
  New and Open… are disabled (`Editor::asking`). Open…'s pick asks too when the project got changes not saved since its
  dialog opened (Linux and Windows leave the window usable under it; macOS's panel is modal): `Editor::pick` holds the
  file (`Editor::opening`) and asks for the question, whose Save or Don't Save then loads it on the Edit place and whose
  Cancel drops it (as a new project does); changes it had when the dialog opened (the question's Don't Save let them go)
  and changes saved since ask nothing. Don't Save goes on: before New or Open… just to them (a new project edited
  afterwards asks again; Open…'s dialog cancelled leaves the changes, and a close asks); on a close it marks the changes
  dropped (`Editor::dropped`, the project's, so `Editor::take`, which New and every load go through, clears it) and asks
  for the close again, which then goes on to the quit question while work runs, else closes. Every cancelled close (this
  question's Cancel, its Save As's, the quit question's after Don't Save) clears `dropped`, so the next close asks
  again. A close while the question is up for New or Open… takes it over (`unsaved::ask`, `Ask::close`: Don't Save then
  drops the changes and closes; a pending Save As goes on to the close). Escape or a click outside is Cancel. While it
  shows, the screen under it takes no keys (the key swallowing's `asks`, beside the quit question's), so the editor's S,
  K or Delete cannot change the project under it; the camera's and Bluetooth's questions draw inside the CentralPanel
  and keep their own. `App.modified` (`Editor::modified`, a serialisation of the whole project compared with the saved
  text) is read once a UI pass, at its end after every edit of the pass, and fresh where a project could be dropped (the
  trigger, New, Open…); `logic` takes it for `finder::ASKS` (macOS): no edit is made between a UI pass and the next
  `logic`, whose asks touch no project (the hook's `pedit=` is only counted there and made by the next UI pass). Its
  cost in a debug build: about 0.2 ms for 20 clips, 0.9 ms for 100 and 2.6 ms for 300 (156 KB of JSON; a release build
  about a fifth of that), measured once with a synthetic project. The test hook says `x5desk: unsaved: asked
  close|new|open` when it first shows (again after a close took it over) and `x5desk: unsaved: answered
  save|dont|cancel`, and presses its buttons by name (`unsaved-save`, `unsaved-dont`, `unsaved-cancel`) and the Project
  popup's (`project` opens it, `project-new`, `project-open`). Tests: app's `unsaved::tests::decisions` (a close for
  each of changes not saved, agents' work, a live output and each answer: which question comes next or whether the
  window closes; a failed save keeps the window), `under_quit` (what the quit question's close reads: changes made under
  it pending, none after Don't Save, again after its Cancel), `save_as`, `dropped` (its scope: Open…'s Don't Save sets
  nothing, its dialog cancelled leaving a close to ask, nor New's; a load clears it, a cancelled close clears it),
  `close_over_new` (`unsaved::ask`), `buttons` and `pressed` (as the quit question's); `editor::tests::save_as` (Save
  As's pick, stood in for by a channel, on the Edit place and off it: saved, cancelled, failed, said once; Save As and
  Open… refused while another dialog is up), `editor::tests::open_held` (Open…'s pick, stood in for likewise, held after
  changes made under its dialog and loaded once the question goes on, dropped by its Cancel; loaded at once without such
  changes), `editor::tests::want` (the Project popup's New and Open… with changes not saved only ask, the project kept
  and no dialog opened; New without them at once); `app/tests/window.rs` `unsaved` (`clip=` leaves the project modified:
  a close by the repeatable `askclose=` asks, the Project popup opened under the question takes no press of its New or
  Open…, Cancel keeps the window, the Project popup's New and then its Open… ask, Cancel keeps the clips, New asks again
  and a close takes its question over, whose Don't Save closes with no quit question; Save on a titled project
  (`esave=`, then `project=` with a second clip) asked from the Library shows the Edit place again, writes both clips
  and closes; with an agent's export, Don't Save then the quit question, whose Cancel keeps the window and the next
  close asks again; a saved project (`esave=`) with an agent's export, the quit question up and the project changed
  under it (`pedit=`): a close meanwhile raises no second question, Quit now asks about the change first and keeps the
  window, its Don't Save brings the quit question back, whose Quit now closes; likewise Quit when done's wait ended by
  the agent's cancel asks first, and Don't Save closes; with only `rtmp=` live the quit question with the outputs' line
  and no Quit when done (its press not shown); macOS, under `norestore`, the Dock's Quit on the window minimised with
  another app in front shows it for the live output alone and for the unsaved project alone, `restored 1`, Cmd-Q on the
  hidden app `unhidden true`, a logout's quit, `rlgo`, quits without asking, by no handler, the process ending cleanly,
  and the hook's change (`pedit=`) on a saved project waits while the window is minimised, is made once it is restored,
  and the Dock's Quit on the window minimised again shows it for the change, `restored 1`). Each failed with its code
  taken out: the trigger without the unsaved project, `ASKS` without the live output or without the unsaved project,
  `Work::live` never set, a one-shot `askclose=`, the Project popup's press, the quit question's Cancel leaving
  `dropped` set, a close leaving New's question as it was (in `unsaved::ask` and in `App::ask_unsaved`), Save not
  showing the Edit place or not asking for the close again, Save As's pick taken only on the Edit place or not said, the
  dialogs not refused, Quit when done's offer following the work pass by pass, Open…'s Don't Save setting `dropped`,
  either of `App::quit_close`'s closes going through without reading the project, the trigger raising this question
  under a quit question that is up, New or Open… taking its press under the question, Open… going to its dialog with
  changes not saved (`Editor::want`) or its press not taken, the hook's change made by `logic` (a logic-only pass while
  minimised), the session's end not told apart (`rlgo` asked like the Dock's Quit), and Open…'s pick not held, or held
  by the wrong measure (no note of the project as the dialog found it, or changes saved since counted), or its held file
  not loaded or not dropped.
- Menus and shortcuts (the menus' stages 2 to 5, `menu.rs`, `menu/run.rs`, the logo's popup `menu/popup.rs`, macOS's bar
  `menu/mac.rs` above; the user's request: every shortcut works on Linux and Windows with Ctrl in place of Cmd, from one
  command table, none firing twice). `menu::BAR` is that table, built on every OS: X5Desk, File, Edit, View, Playback,
  Clip, Camera, Stream, Window and Help, each item an id (`file.save`, the hooks' and tests' name), a US English title
  (a l10n source: "Minimise" is en-GB's one entry), what runs it (`Do`: a `Cmd` of ours, AppKit's nil-target selector
  with or without one, macOS's Quit, which stays `finder.rs`'s, File › Open Recent's submenu, built from the Library's
  recent list), its key on each OS (`Keys`, `Key`: `cmd` is egui's COMMAND, Cmd on macOS and Ctrl elsewhere, `ctrl`
  macOS's Control) and its second keys (`also`: Redo's Cmd/Ctrl+Y, Zoom In's Cmd/Ctrl+=, Refresh's F5 off macOS); off
  macOS Full Screen is F11 and X5Desk Help F1. `menu::enabled` decides over `menu::State`, which each `ui` pass
  publishes at its end (`App::menu_state`, `menu::publish`: an `AtomicU64` for the hooks' threads; `App.menu` keeps it
  for the next pass's keymap and popup): the place; a modal state (the Export sheet, the quit question, the unsaved
  project's, Stop agents' jobs, Disconnect, the camera's and Bluetooth's questions as the last pass drew them,
  `Cam::asking` over `Cam::drew_ask`, so one asked and not drawn, on another place or behind another face, holds no key,
  a start's alerts while one asks, the lost GPU's and the GPU check's, `Settings::alerting`, not `lost` or `check`,
  which stay for Graphics after the choice); a text field focused and text to copy (a label's selection too); full
  screen; what the Viewer shows and whether it exports; the editor's clips, selection, undo and redo (`Editor::depths`:
  with the steps not in its history yet, so an edit of the last pass is undoable at once) and changes not saved
  (`App.modified`, from the same end of the pass); the camera; the shutter as drawn in the last pass
  (`Capture::drew_shutter`) and recording in a mode that marks (`Capture::marking`); whether the Library's recent list
  has a file; live, and an output ready for Go live (`Live::is_live`, `Live::can_go`: the Stream place's button's
  condition). Under a modal state only Quit, zoom, full screen and text editing stay on. `menu::kind` sorts the commands
  for macOS's bar, which acts without a window too: Shows (they show something, so a minimised window comes back first:
  Find…, Open Recent's items, Clear Menu, Go Live and Stop Streaming among them), Content, Device (Mark Highlight, which
  needs no window) and Always (Quit).
  - Each key has one owner. The keymap (`menu::keymap`, a pure function of a pass's input, the state, `menu::native` and
    the OS's keys) runs at the start of each `ui` pass, before anything reads the events, on every OS while no menu bar
    of ours is up: on Linux and Windows always; on macOS the bar takes the Cmd keys and the keymap takes none, and only
    before the bar is up or under the hook's `menubar=off` does it run there, besides winit's menu, which keeps Cmd-Q,
    Cmd-H and Option-Cmd-H (the keymap leaves those, Quit going on through `finder::reroute`). It matches the table's
    keys as AppKit matches key equivalents (`Key::matches`: Cmd or Ctrl, and on macOS Control, as the key's; Alt exact,
    so AltGr's Ctrl+Alt runs nothing; Shift exact but for an extra Shift on Plus, Equals, Minus, Comma and Questionmark,
    which some layouts type with it), in one order: the place digits and Actual Size by the key's position first
    (`By::Physical`: French AZERTY's Ctrl+4, Czech QWERTZ's Ctrl+1; not a key whose logical key is an arrow, Home, End,
    PageUp, PageDown, Insert, Delete or Clear, as the keypad's digits are with Num Lock off, so Ctrl+keypad-4 stays a
    text field's word back), then every key by its logical key (`By::Logical`: Swiss Ctrl+Shift+1 and German
    Ctrl+Shift+0 zoom in, French Ctrl+"-" zooms out). A key it matches is taken whether its command is enabled or not: a
    disabled one runs nothing, and nothing else acts on it (Ctrl+Shift+Z with nothing to redo is no Undo). macOS's bar,
    with which the keymap is off, differs there: a disabled item leaves its key to the view (the Menu bar bullet). Where
    the keymap runs, a focused text field keeps its own keys (`Key.field`: Undo's and Redo's, and off macOS Ctrl+W,
    which deletes the word before the cursor there; Cmd-W closes the window on macOS as everywhere on the Mac) and Cut,
    Copy, Paste and Select All are egui's (`Key.egui`: egui-winit makes events of Cmd/Ctrl+X, C and V, TextEdit selects
    all on Cmd/Ctrl+A; taken, Select All's injected key would come back to the keymap). With macOS's bar up the Edit
    menu's items take those keys while enabled and hand them to egui (a field's Undo, Redo and Select All injected, Cut,
    Copy and Paste as egui's `Request…` commands); egui-winit gets the key itself only while the item is off (the Menu
    bar bullet). F10 alone (no modifier) is taken and opens or closes the logo's popup; under a modal state it is only
    taken. egui's own keyboard zoom and its Cmd/Ctrl+Q are off (`Options::zoom_with_keyboard`, `quit_shortcuts`): the
    table has those keys. The editor's own Cmd-Z and Cmd-Y code is gone: Undo and Redo are the table's. The plain keys
    (Space, S, K, Delete or ⌫, ← and →, Shift with them) stay the screens', which the menus only show: the editor's, the
    player's and the movie's (`editor::keys`, `player::keys`, `movie::keys`, pure functions of a pass's input) and the
    shutter's Space act only with no widget focused, no popup open and no question up (`menu::busy`: a menu's or a combo
    box's arrows and Space are its own; a question is any `egui::Modal` of the last pass, so the camera's and
    Bluetooth's, drawn in the screen, hold them too), and never with Cmd held (Ctrl off macOS; `menu::bare`: macOS's
    Control alone leaves them the screens', as before the table, whose only key with Control has Cmd too; the shutter
    refuses it, as before) nor, off macOS, with Alt (Alt+Space opens the window's own menu there). The Export sheet, the
    window's own questions (quit, the unsaved project, Stop agents' jobs, Disconnect) and a start's alert on the GPU
    also take the pass's keys from the screen under them (`App::ui`). The keymap takes no plain key, so each key reaches
    one owner.
  - Commands run in a `ui` pass. The keymap's and the popup's picks go onto `App.due`; macOS's bar asks through the
    inbox (`inbox::Ask::Menu { cmd, fronted }`: its `run:` action, `fronted` when `finder::front` restored or unhid
    something first; its Edit responder's, with `fronted` false), which `logic` takes (`App::menu_ask`, by the pure
    `menu::taken`): Mark Highlight runs there at once, against the state published last, also while the window is
    minimised; a Content command is dropped while the window is hidden; a Shows command brings a minimised window back
    (`Minimized(false)`, focused once it shows) and waits; the rest waits on `due`. `ui` runs `due` right after the
    editor's tick (`App::run_due`, `App::run`), each command checked against the state as it is then (the place, the
    editor and the camera this pass's; the shutter and `modified` the last pass's; the text focus a popup's pick found,
    `menu::Due::state`), before Auto Edit, Add to Timeline and both Exports are taken and before the screens draw: what
    a command sets for a screen is taken in that pass, never left by a `logic` pass that draws nothing (a minimised
    window, a compositor withholding frames). The shutter's press (`Cmd::Shutter(want)`: the state its item showed,
    `menu::Shutter`) presses only if this pass's shutter is drawn, usable and still does that (`capture::menu_press`,
    which the shutter applies as it draws, `Capture::menu_hit`), else it is dropped at the pass's end
    (`Capture::drop_press`): a Stop Recording seen before the recording ended by itself starts no new one. Undo, Redo
    and Select All for a focused text field hand it their key (`menu::inject`: a press and its release, `menu::INJECT`),
    which `App::raw_input_hook` gives egui in the next pass, logic-only passes too, and which that pass's keymap leaves
    (`menu::fresh`), so an Undo for a field that lost the focus meanwhile is never the editor's; Cut, Copy and Paste ask
    egui through `ViewportCommand::RequestCut`, `RequestCopy`, `RequestPaste`; once a command shows another place, a
    text field left there gives the focus up at once, as egui notices a pass later that it is gone and a next Ctrl+Z
    would be left to it; Close Window and Quit close as the close button does, so the questions come first. Find… shows
    the Library's browser, its search field focused as it draws in that same pass (`Library::find`, the pass's number
    kept: a command after it in the pass that shows another place leaves nothing for a later visit), so after a popup's
    pick has given the focus back to what the popup found; the focus is no use of the field, so the picture search
    starts at the first word typed, not at Cmd/Ctrl+F. An Open Recent item opens the file it showed
    (`Cmd::Recent(n, mark)`, `Library::open_recent`, `menu::pick` over the list as it is then: never another file, none
    once the list has lost it, none while the Library's last look finds it gone, as the browser's greyed tile takes no
    click: no stat on the UI thread of a file on a pulled card) as the user's open does (the Library shown, the recents
    get it); Clear Menu empties the list, its file too (`Library::clear_recents`), and so the browser's Recent source,
    but not the Edit place's media: the user's opens go into a list of their own for those too (`Library::opened`,
    `Library::videos`; `<config>/x5desk/media` beside `recent`, whose files it lacks it takes over at each start,
    `Recent::load`: all of them on the first start with it, later an older X5Desk's opens). Go Live and Stop Streaming
    are the Stream place's buttons' (`Live::go_live`, `Live::stop`), handed to the output thread at once, as no pass of
    the Stream place may follow. Disconnect while the window hosts agents leaves its agent question to
    `App::agents_acts`, which reads `Hosting::recording` as that pass ends, so it asks on any place (`Cam::agent_rec` is
    the Camera place's reading, as old as its last pass). Help's keys cards come from the table too (`menu::help_rows`):
    the Edit card's Undo and Redo, and on the Keys page a Menu commands card with every other key (Find…'s Cmd/Ctrl+F
    too) with Cmd or Ctrl, Option or Alt, or Control, and the function keys, off macOS F10 too, "Open the menu"
    (`menu::F10`).
  - The logo's popup (stage 4, `menu/popup.rs`; the user's request: on Linux and Windows a click on the icon at the top
    left opens the menus). Drawn only while no menu bar of the table's is up (`menu::native`: on Linux and Windows, on
    macOS under the hook's `menubar=off`), from the same table, so no title, key or rule is written twice: File, Edit,
    View, Playback, Clip, Camera, Stream and Help as egui submenus (`SubMenuButton`), File › Open Recent a submenu of
    File's (the entries published with the state, `App.recent`, a gone file's off, then Clear Menu), then About X5Desk,
    Settings… and Quit X5Desk; neither macOS's own items nor its Window menu. A row is the item's title, its first key
    as Help writes it (`Key::text`) and, for a place, the rail's checkmark, enabled by `menu::enabled` over the state
    the last pass published; a menu higher than the window scrolls. The logo is then a button and the rail's first Tab
    stop; a click opens the popup beside the rail or closes it, F10 too (the keymap's `Keymap.f10`, once a press, not at
    its repeats): opened so, the logo gets the focus and ↓ is injected for the next pass (`menu::down`, egui's way into
    a menu from its button), so the first entry is highlighted, arrows move, → opens a submenu and Enter or Space picks,
    Escape closes. Opened by Enter, Space or a screen reader the logo has the focus too, and the arrows enter the menu
    from there; an arrow typed in the opening pass already moves the focus nowhere. A screen reader's Expand and
    Collapse on the logo or a submenu count as clicks (`popup::unfold`): AccessKit offers Windows' ones those two and no
    click on a widget that is expanded or not, and egui acts on neither. It opens in no modal state, and one that begins
    closes it; a click on a disabled item or between two does nothing. The focus gone to a widget outside while it is
    open (a drag in a text field, which is no click outside; Tab past its last entry) closes it, as its items follow the
    widget found. Opening it takes the focus from a text field, so it keeps what it found as it opened (`menu::Found`:
    the widget with the focus, whether it is a text field, whether there is text to copy, as they are then, not as
    published; and what was selected in the field, which egui drops with its focus), shows Edit's items by that, and
    gives the focus and the selection back (`Popup::give_back`, at the start of the pass after it closed, before the
    keymap, which then has the field's text state again): not in the closing pass, whose click elsewhere or Enter would
    take it from the field once more and whose Space would be typed. It goes back only while nothing, the logo or the
    popup's own entry has the focus: a text field the closing click went into keeps it (egui gives it that at the press,
    the popup closing at the release). With nothing found, or a widget the last pass no longer drew (the closing click
    was on another place of the rail), nothing has it afterwards. A pick waits on `App.due` with what was found and runs
    in that next pass, so the key or clipboard request it hands the field (`run::hand`) comes a pass after the focus
    did. The shutter's carries the state its title had when the mouse button went down on it, for a key the last pass's
    (`popup::seen`): its title turning under the click never makes a Stop Recording a Start. A key with Ctrl, or a
    function key of the table's, typed while the popup is open closes it and acts as without it, the focus given back
    first (`Popup::typed`): Ctrl+Z is the field's. Ctrl alone closes nothing: Windows sends it as a key with Ctrl set,
    and it stops a screen reader's speech. A key injected for the field closes nothing (the hook's `menu=` has the popup
    open again for its next item by then). An arrow in the closing pass, F10's ↓ when the next key came a pass after it,
    moves the focus nowhere, unless a widget outside the popup has it (`Popup::closed`). While nothing has the focus
    then (Escape took it) the logo has it for the rest of that pass, so a letter typed in the same pass, for the popup
    or the field, is no screen's key: an S meant for the field never splits the clip. For screen readers (AccessKit,
    after each widget's own node): the logo a button "Menu" with a popup menu, expanded while open; the entries menu
    items, the places radio items with the current one checked, the key in the node's shortcut property and not in its
    name.
  - Tests: app's `menu::tests` `table` (ids, `ALL` against the variants `Cmd` declares, read from the source, every
    command in one item, the app menu's order, one Quit, title case, ellipses, each Cmd/Ctrl key once per OS as
    `Key::matches` tells them apart there), `screen_keys` (the plain keys shown are the screens'; no table key one that
    egui's widgets act on but those handed to them), `plain_keys` (the screens' key functions: alone and with macOS's
    Control or Option they act, with Cmd (Ctrl, Alt off macOS), a focus, a popup or a question not), `appkit_keys`,
    `key_text` (Ctrl before Alt off macOS), `matcher` (both modes), `rules`, `kinds`, `state_bits`,
    `keymap` (on Linux's keys and
    macOS's: exact modifiers, second keys, a disabled command's key taken, AltGr and F10 with any modifier left, the
    digits' order with French, Czech, Swiss, German and US events as egui-winit builds them, winit's menu's keys left on
    macOS, Ctrl+W a field's off macOS, egui's keys and an injected Select All left, plain keys left, the keypad's digits
    with Num Lock off left, keys injected for a field left whatever the state, F10 under a modal state, nothing with a
    menu bar of ours), `field_keys` (a focused TextEdit undoes its typing, deletes a word, moves a word back on the
    keypad's ← with Num Lock off and selects all through the keymap's pass), `key_specs`, `injected` (the hook's lines
    one a UI pass, the window said to have the focus; what was injected handed to the next UI pass's keymap; the popup's
    ↓ alone in its pass), `due` (a pick's state: the text state found over the fresh one), `asks` (what `logic` does
    with the bar's asks, `menu::taken`), `ids` (Open Recent's formatted, the rest static), `recent` (Open Recent's
    titles, two files of one name by their folders; a pick against a list that changed opens the file shown or none; the
    published copy), `recent_dump` (Open Recent's lines: a file's each, a gone one off, then Clear Menu, alone and off
    with no file); `menu::popup::tests`, passes as `App::ui` runs them with real and injected events over two text
    fields and the screens' keys: `content` (each submenu and the foot against the table, on each OS's keys in four
    states, a line an entry), `low` (either logo's tooltip says F10; the small one opens it; a submenu higher than the
    window scrolls to the entry the keys reach), `presses` (the hook's names, the submenu staying open with no pointer
    over it, the shutter's state, none in a modal state), `shutter` (its title turning under the click or before the
    key: the pick as the user saw it), `f10` (held too, and with an arrow in its pass, or in that of an Enter on the
    logo), `gives_back` (Escape, F10, the logo; the key that closes it, Ctrl+Z too, a pass after F10; a screen reader's
    click, Expand and Collapse; the text state as it is, not as published), `picks` (Select All by a click, Undo by
    Enter and by Space, Redo, Cut, Copy and Paste with a text field's focus found: the field has it again, with its
    selection, before the key comes, nothing typed, nothing the editor's; two of Edit's items in one `menu=` file),
    `outside` (a click into another field keeps it there, one on nothing gives it back, one on another place gives it to
    no field that is gone, one on a disabled item or between two closes nothing), `away` (a drag in a field and Tab past
    the last entry close it, a second Tab a pass later going on from there), `label` (text selected in a label copied by
    F10 and the keys; a click on the logo takes the selection away, as egui does, so Copy is off), `typed` (Ctrl alone
    and AltGr close nothing), `still` (no key of the popup's reaches a screen, nor one typed in the pass that closes
    it), `recent` (File › Open Recent: its files and Clear Menu, a gone file's off, by press name, pointer and keys, the
    file shown carried in the pick; Clear Menu alone and off with no file, no separator above it); `tests::logo_keys`
    (main.rs: the logo the first Tab stop, Enter, ↓, Escape, the AccessKit nodes, no stop with the bar up);
    `capture::tests::menu_press` (the rule, and the shutter drawn applying it, `Capture::menu_hit`),
    `camera::tests::asking_drawn` (a question counts as drawn), `editor::tests::depths` (the menus' undo and redo
    depths, steps not synced yet included), `help::tests::menu_card` (the rows as a multiset of titles and keys),
    `help::tests::modifier` (no Ctrl+ in macOS's rows, no Cmd+ in Linux's and Windows'), `editor::tests::save_as` (the
    menus' Save Project As…, Open Project… and Add Recording… refused while another of the editor's dialogs is up),
    `settings::tests::alerting`, `inbox::tests::asks`, `live::tests::menus_go` (the menus' Go Live enabled exactly as
    the Stream place's button is; it and Stop Streaming handed to the output thread at once, with no pass of the Stream
    place; the button the same), `library::tests::recent` (Clear Menu's empty list kept), `media` (the editor's, which
    take over the recents they lack at each start and keep them), `clear_keeps_media` (they stay after Clear Menu, not
    while a file is gone), `library::tests::open_recent` (an Open Recent item opens the file it showed wherever the list
    has it now, nothing once it left the list or the last look found it gone), `library::tests::head_still` (Find…'s
    focus moves nothing in the header and makes no picture search; a Find… whose pass leaves the browser undrawn focuses
    nothing later), `menu::tests::appkit_text` (AppKit's keys as Help writes macOS's: the table's as `Key::text` does, a
    French layout's Cmd-&), `menu::tests::relabel` (Help's keys as the bar holds them, key by key: a localised first
    key, the second kept; a localised hidden second key, Austrian's and Swedish's for Zoom In's Cmd-=, the first kept;
    the table's where AppKit blanked the key or gave it a mask of its own), `menu::mac::tests::cg_keys` (the hook's
    specs as a US ANSI keyboard sends them); `app/tests/window.rs` on macOS's bar (stage 3; the hooks activate the app,
    so these take the focus, and a step that needs the window key is not reached when the screen shows nothing or the
    app was not activated, another app staying in front, and fails when the app is active without the window key; the
    keys are a US layout's, so with another keyboard layout, said by the window, the cases are not reached either):
    `menubar` (the dump: no mismatch, the keys' case exact, Quit last and rerouted, the only `terminate:` or `quit:`,
    the hidden second keys, matched while hidden, the plain keys' items keyless, shown with their masks while their menu
    is open and keyless again once it closed, the full-screen item ours, Fn-F on AppKit's hidden one, Services, Windows
    and Help ours, no Edit extras, no tab items in View or Window, the Edit responder in its slot and, taken out by the
    dump's `unchain`, back there after the next pass, the logo no button and nothing of its popup there, no defaults
    file written), `menuplaces` (Cmd-1 to Cmd-5 and Cmd-, by real presses and their items, X5Desk Help's, About's and
    Keyboard Shortcuts' pages, each once; the sizes' keys with the hidden Cmd-=, each once; a US Shift-Cmd-0 matching no
    item and running nothing, then Cmd-0 Actual Size's, once (German's "=" as egui gets it is `menu::tests::keymap`'s);
    with `X5_MENU_FULLSCREEN=1` full screen on and off by Control-Cmd-F and by Fn-F, the item's title following),
    `menutext` (a disabled Undo's Cmd-Z on the Library runs nothing and leaves the editor's step, its action never
    performed; in the search field Cmd-Z is the field's undo; Undo's and Redo's titles ours again after a native panel's
    window retitled them; ← moves its cursor; Cmd-A is the bar's Select All; `X5_MENU_CLIPBOARD=1` cuts and pastes; the
    commands run counted once all settled, none late of a key that runs none), `menuedit` (Clip and Playback opened and
    closed first; S splits, Cmd-Z, Shift-Cmd-Z, Cmd-Z and the hidden Cmd-Y undo and redo, Shift-Cmd-Z with nothing to
    redo runs nothing, Redo's action never performed, Split Clip's item, Cmd-S writes the project and the close button's
    dot goes, ⌫ deletes and it is back; the commands run counted once all settled, six, none late of → or the disabled
    Redo's key), `menumin` (minimised as by its yellow button, a content item off, Settings' item shows the window first
    and focuses it for that, `refocus fronted`, Cmd-M minimises again), `menumodal` (under the quit question the places,
    file and content items off, Quit and AppKit's Hide on, with the window key Minimize and full screen on, Cmd-1 runs
    nothing and performs no item, on again after Cancel), `menugb` (Minimise in a British start and after `setlang=`),
    `menuextras` (stage 5; on macOS through the bar, then with `menubar=off` through the popup, as everywhere else: two
    recordings of one name opened as the user opens them; the older file's item, picked on the Edit place before any
    dump built the bar's Open Recent, opens it with the Library shown, through the bar on the window minimised, shown
    first and focused for that; Open Recent's items told apart by their folders, Clear Menu, as the dump has them, on
    the bar in that order; Go Live with RTMP waiting for it, to a local port nothing listens on, puts the stream live
    and the output thread runs it, Stop Streaming stops it; a file renamed away has its item off, the bar's too, which
    runs nothing; Clear Menu leaves Clear Menu alone, off, nothing else on the bar, no first file's item to pick, the
    recents none, while the editor's media keep the recording opened; Cmd/Ctrl+F on the Stream place shows the Library's
    browser with its search field focused and makes no picture search, through the popup too, where the popup gives the
    focus back to the logo first), `menushutterbar` (`menushutter` through the bar's items: the shutter elsewhere
    disabled on the bar's side, never performed; Mark Highlight within 2 s on the window minimised, which stays
    minimised; Undo's item disabled then; the Library's shows the window first and focuses it for that), `unsavedbar`
    (`unsaved`'s New Project's, Open Project…'s and Close Window's items, Cmd-N and Cmd-W ask first about the unsaved
    project, Cancel keeping it) and `reroute`'s Quit performed through the bar; `menukeys` (through `keys=` on the
    keymap, `menubar=off`: Cmd/Ctrl+Shift+Z with nothing to redo runs nothing and leaves the history, Cmd/Ctrl+Z and
    Cmd/Ctrl+Y undo and redo the editor's step, Cmd/Ctrl+1 and +2 run their places once each, the Export sheet holds
    Cmd/Ctrl+1 until Escape closes it, Cmd/Ctrl+1 and Cmd/Ctrl+E typed in one pass each checked against the state as it
    runs, in the Library's search field Cmd/Ctrl+Z undoes the typing, on Linux Ctrl+W deletes a word), `popup` (the
    logo's popup, `menubar=off`: in a window that shows the small logo, over the Viewer, F10, the arrows, Space and
    Escape in it neither step nor play, its Next Frame and Play do; View's Edit, a disabled item, macOS's own items not
    in it; F10, →, Enter run New Project once; Cmd/Ctrl+2 typed while it is open closes it; with a clip its Undo and
    Redo are the editor's, in the Library's search field the field's, Cmd/Ctrl+Z typed while it is open too, typing
    going on there after Escape, over what was selected, and after a pick; Undo and Redo in one `menu=` file; Cmd/Ctrl+Z
    in the pass after Cmd/Ctrl+2 left that field is the editor's; on Linux Ctrl+W deletes a word), `menushutter` (the
    simulated camera, through the popup: the shutter takes one photo on the Camera place, is dropped when the rail's
    Library is pressed in the pass it waits in and takes none later, and is disabled elsewhere; Space in the popup over
    it takes none; Mark Highlight runs once; minimised it is `menushutterbar`'s), `discmenu` (the menus' Disconnect on
    the Library asks while an agent records, the Camera place never having read that recording; on macOS through the
    bar's item), `unsaved`'s key steps (S, F10 and the logo under the question do nothing; once it is cancelled F10
    opens the popup, under which S does nothing, and closes it, and S splits; Cmd/Ctrl+W asks as a close does, off macOS
    Ctrl+Q too, Cmd/Ctrl+N and the popup's Open Project… ask first and Cancel keeps the project; under the quit question
    F10 and Cmd/Ctrl+1 do nothing) and the place keys held under the Disconnect question and a camera's question
    (`disc`), Stop agents' jobs (`headstop`) and the lost GPU alert (`lost`), and run once each is answered (`menudump=`
    says when); nor does Space play the recording in the Viewer under the camera's question or the alert.
- What the window shows and asks while it hosts agents (M4 stage 7b; `activity/head.rs`, `confirm.rs`, `press.rs`,
  `App::agents_state` and `App::agents_acts` in main.rs). Each UI pass fills in what the shown place says from `Hosting`
  (unix; nothing on Windows, where the window hosts none). Activity's Agents header (the Agents filter, redrawn each
  second there; under All only "Agents are paused while this window is open" with Resume, while they are; filled in
  only for those): the host line (`head::line`: Settings' words, `settings::hosts`, but while it hosts "Agents work
  through this window: its camera session and GPU (n connected)" and while a busy headless host finishes its jobs what
  for, `head::wait` of `endpoint::Busy`: an export or still with its share, so many renders, its recording with its
  time and timer, a delete, a timed recording's start; while another process hosts that host), with Take over now
  while it waits (`Hosting::take_now`, which forces the next ask only while the window waits: set under the state's
  lock, dropped under it as the state leaves `Waiting`, so a press that comes as the state moves on leaves nothing for
  a later ask, and a Retry drops one not yet asked with) and Retry after a failure while it can act (`Hosting::retry`,
  `Hosting::can_retry`: not after the window's host ended with its camera worker); the window acts on either only in
  the state that offers it, as read again after the panel; also why the window has no hosting at all, without a
  button); while the window hosts, Pause agents while this window is
  open (`Hosting::pause`, in memory: the header says the tier switches in Settings are the lasting stop; while paused,
  Resume and "agents' new calls are refused, what runs goes on"), Stop agents' jobs, the recent calls
  (`Hosting::calls`: the newest 20 calls in the host's log, agents' and the window's own Cancel, scrubbed inside
  `Log::put` before the ring keeps them, R6, newest first with their local time, the zone looked up once a minute) with
  Show log (the agents' `mcp.log`, `Hosting::log`, shown in its folder as Show
  in folder does, `export::reveal`); the memory note while the host keeps agents' jobs in memory (`Hosting::memory`:
  Activity lists none of them, they end with it). Stop agents' jobs asks first (`confirm::stop`: each agent's render
  with its share, an agent's recording with its time, agents' downloads counted, their partial files kept; redrawn each
  second), then pauses agents, cancels their renders and downloads (`Hosting::stop_jobs`) and stops an agent's
  recording on a thread of its own (`Local::stop_own`, blocking up to `host::STOPPING` and the stop's answer, 5.5 s;
  one at a time, `Shared::stopping`: a second waits for the first's outcome within its own bound and sends a stop of
  its own only if the first failed, none while the first still runs then; so the end's stop, which waits too, stays
  within `host::WINDOW_STOPPING` and the end within `window::END`).
  The Camera place's Disconnect while an agent's recording runs on the window's camera (`Hosting::recording`, set as
  `Cam::agent_rec`; the menus' Disconnect, on any place, reads it as the pass ends) asks first (`confirm::disconnect`,
  its time); yes pauses agents (`Host::pause`), then a thread stops that recording (`stop_own`) and only then sends
  the camera worker's `Disconnect` (Disconnect pressed again meanwhile asks nothing, `App::discing`); Cancel changes
  nothing; the question goes by itself once its camera is no longer connected (an unplug: the recording runs on in the
  camera, `capture_status` says so) or the recording ended (then the Disconnect goes as without one); with no agent's
  recording Disconnect goes as before. Pause holds for calls already under way too: the host looks at it again where a
  job or recording begins (`server::held_off`: a render's reservation and a download's registration under `jobs`, a
  recording's start under `st` in `Shared::ask_with`, whose closure may refuse), which Stop's `stop_jobs` and the
  Disconnect's `stop_own` read after the pause, so a call past its first look begins nothing they miss (it is refused
  in Pause's words). The questions share the quit question's look (`quit::frame`, `quit::BACKDROP`), take the screen's
  keys as it does, and sit under it. Labels: the Camera place's not-connected text while the window waits
  (`head::camera`: that host has the camera while it finishes what, from `Busy`), the Capture screen's "An agent is
  taking a photo" under the shutter while an agent's `capture_photo` runs past its checks, its self-timer too, until
  the camera answered its shutter (`Hosting::shooting`, `Host::shooting`: `State::photo`, held by a guard in the call,
  or its shutter asked of the capture worker with no outcome yet), the Camera place's chip "An agent is deleting N
  files" while an agent's `camera_delete` runs through the window's host (`Hosting::deleting`, `Host::deleting`:
  `State::dels`, set with `deleting` when it is asked, until its outcome); looked at every 500 ms while the Camera
  place shows an agent's recording, delete or photo, or agents are connected while the camera is, the wait text as
  the hosting's state changes (`Hosting::on_change`); and the Library's "An agent opened card X · Back to the camera"
  while the album shows the card the window's host's `card_open` showed (`Cam::agent_card` from `Hosting::card`,
  `Host::opened`, `State::opened`: set by `card_open`, seen once the camera worker reports it after that, so a pick of
  the window's sent before it does not end it, and gone once the worker reports another source after it, the window's
  pick, `card_close`, the card gone; a card the worker shows by itself, mounted while no camera is connected, is none,
  also with no hosting); Back to the camera shows the camera's album as picking it does; looked up only while the album
  shows a card. The hosting's state is read only where it shows (Activity's header, Settings, the Camera place).
  Settings' AI agents line gets the header's Take over now and Retry (`Settings::hosts_act`). Hooks: `press=`, `mslow=`,
  `shotgate=` and the lines they say (Test hooks, above; the header and the labels said as drawn). Tests
  (`app/tests/window.rs`): `head` (the hosting line with the agents counted, Pause, Stop, the lasting stop, the recent
  calls, Show log, no memory note; a call with the simulated camera's marker password in its arguments shown
  `[redacted]` and the marker nowhere in the window's output; Pause refuses an agent's export in Pause's words while
  `job_list` answers, Resume lets it on, neither writes the tiers file or the window's config; Show log names
  `<agents>/mcp.log`), `headstop` (an agent's export, its slow download and its recording listed; Cancel keeps them;
  Stop pauses agents first, then cancels both jobs and stops the recording, its clip on the card, writing nothing),
  `headtake` and `cardtake` (Take over now from the header and from Settings' line while a headless host runs an agent's
  export: it ends `host::TOOK`, the window hosts), `headretry` and `cardretry` (the endpoint's dir missing: the failure
  with Retry; nothing asks again by itself; the dir made, Retry hosts), `headmem` (the kept files' lock held by the
  test: the memory note), `headshot` and `discshot` (screenshots of the paused header and of the Disconnect question),
  `disc` (asked with an agent's recording; Cancel leaves it recording and connected; yes pauses agents first, stops it,
  its clip on the card, then disconnects) and `disc-none` (no question), `discagain` (the stop answered 3 s late,
  `mslow=5/3000`: Disconnect pressed again while the yes stops the recording asks nothing; one stop, one disconnect),
  `discend` (the agent's own stop ends the recording while the question shows: withdrawn, the Disconnect goes, agents
  not paused), `waittext` (a headless host records: the Camera place's wait text, its time following that host's answers
  with no input, one drawn for each of the window's asks but the latest, until the window took over), `photo` (a shutter
  answered 2.5 s late, `mslow=3/2500`: the label while the agent's photo waits, gone after), `deleting` (a delete
  answered 3 s late, `mslow=12/3000`: the chip while the agent's `camera_delete` waits, gone after), `takeearly` (the
  `takenow=` file there before the window waits: the press waits for the wait), `cardnote` (a card mounted at the start,
  which the camera worker shows by itself, has no note, without hosting or camera and while hosting; an agent's
  `card_open` of the simulated camera's card: the note, Back to the camera); app's `activity::tests::head_lines`,
  `head_shows` (the header as drawn: AccessKit's labels and buttons in tree order, the same as it kept for the hook,
  `Head::drew`; each button by its node, and what pressing one gives), `confirm::tests::asks`, `press::tests::passes`,
  `settings::tests::tiers` (a later X5Desk's tier skipped and kept by a switch), `agents_card` (its note drawn),
  `library::tests::tiles` (no note for the worker's own card; the note for the host's while the album shows it); mcp's
  `config::tests::unknown`, `window::tests::pause_reserve`, `pause_download`, `pause_record` (a call held past its first
  look while Stop or the Disconnect pauses: refused, nothing of it runs), `wraps` (Take over now leaves nothing to force
  outside the wait, Retry drops it), `force_kept` (Take over now dropped as the state leaves `Waiting`, kept across a
  re-ask's; the window told of each change), `can_retry`, `tests/attached.rs` `shooting` (its self-timer counted, a slow
  mode switch not), `opened`, `opened_late` (a `card_open` while the window's pick of another source is still on its
  way: the card the agent's once shown after it), `stop_once` (two `stop_own` at once: one stop), `stop_end` (the end
  while the window's stop waits for a slow answer: within its bound, no second stop), `deleting`.
- Player tools (M4 stage 8a, mcp's side; `server::player`, the seam `mcp::player`). The `player` tier's six tools,
  `Def::gui`: `open_file` (an X5 recording's `.insv`, or its `.lrv` alone, checked as `file_info` checks a path, every
  file the Viewer pairs with it too; no photo, no `.mp4`), `seek` (`time_s`, past the end the last frame), `play`,
  `pause`, `set_view` (`view`: `tiny_planet`, `wide`, `linear`, `narrow` or `equirect`; `dewarp`; `yaw_deg`, wrapped
  into 0–360° before it narrows to `f32`, so any finite one stays finite; `pitch_deg` within ±90°, `fov_deg` 1–360°,
  the app holding it within the preset's range; what is not given stays) and `view_frame` (`subdir`).
  They are listed with the tier on every host, so the lists match across hosts; `call_tool`'s
  gate beside the GPU one refuses them where no window's player is: "needs X5Desk's window: these drive its player;
  the user opens X5Desk, then call again" (every headless host), or, a window's host without one, that it gives none.
  Pause and the quit's hold refuse them as any new call. The window hands its host an `Arc<dyn Player>`
  (`Attach::player`: `agent::Viewer`, below); the host calls it on blocking threads only (`state`, `open` with the files
  it checked, canonical, as a `cam::work::Work`, `seek`, `play`, `pause`, `view`, each naming the file it read from
  `state` so the app refuses a change once another open replaced it, `settle`, `frame`; `Error`: nothing
  open, busy, late, closing, failed), each answered within a bound of the host's whatever the window does (2 s for the
  quick ones, "X5Desk's window's player is busy …; call again", `status` then `{available: true, note}`; an open 25 s;
  a frame's draw 10 s; each step of a wait within the wait, a step still going counting as not settled): past it the
  tool answers and the call ends unseen on its blocking thread, so no call holds the host longer than `WAIT_MAX`
  (50 s; a test sums the bounds). At most `CALLS` (4) player calls are under way at once, those past their bound
  included (`server::player::Seat`, a semaphore beside the player; the permit goes with the blocking call and is freed
  when the app returns): a player stuck for good costs that many threads. A call waits for a free one `SEAT` at most
  (1 s, half its bound at most) and is otherwise answered busy ("4 calls to it still unanswered") without being made;
  the rest of its bound is its own (an open's at least `OPEN` and 4 s), so none waits in the runtime's queue to run
  late or starts at its bound's end. Once seated, a call that changes the player looks again at Pause and the quit's
  hold, and `play` at whether the window is shown (`rechecked`; the app checks streaming and runs under its lock,
  `Error::Busy`). Every refusal is
  mcp's, from `Player::state` (M4's R3): every tool but `view_frame` while a running live output shows the Viewer
  ("X5Desk's window is streaming this player; stop the output first (RTMP)"), `open_file` while the Viewer runs a Deep
  Track, auto framing or a frame grab, `play` while the window is not shown (`Attach::shown`: "X5Desk's window is not on
  screen (minimised, hidden, covered or on another Space): playing would only play sound; view_frame shows any frame";
  stage 9 by hand: AppKit says a window covered by another app's or on another Space is not shown, so `play` is refused
  there too, while `seek`, `set_view` and `view_frame` work; on Linux winit reports a covered window only on X11, fully
  obscured, and on Wayland neither that nor a minimise, so `play`'s description says "while the system reports"
  it). `open_file` waits for the app's open (its inbox, bounded
  by `player::OPEN`, 20 s, the host giving up 5 s later: "…; it may still open: status or view_frame shows what the
  Viewer shows";
  an open the app answers `Late` is withdrawn, never applied afterwards, which the trait asks of 8b: the window's
  taking the ask and the open's giving up claim one flag), then steps the new player (`settle`) for up to 20 s and
  answers what it shows (length, frames, rate, size, frame, time, playing, view, opened by an agent), with a note when
  its first stitch still runs; only if the Viewer then shows the path it opened (`Open::path` is the `Work`'s as
  given), else "opened it, but another open (the user's or another agent's) replaced it meanwhile: the Viewer shows
  <path or no X5 recording>", also in place of a settling error. Once opened it never answers as a call not made: a
  state read that does not come reads "opened it, but X5Desk's window's player has not answered since (<why>): status
  or view_frame shows what the Viewer shows", a settling step that found no seat counts as not settled. `seek`'s note
  on a time past the end takes the length the player has after the seek while it shows the same file. `view_frame`
  steps it for up to 30 s ("still stitching (the first stitch compiles GPU kernels); call again"), has the window draw
  the frame shown at 1568 px on its long side (`frame`, which says what it drew: the file, the view, playing or not,
  read under the draw's lock, so the frame is named from it and not from what the Viewer shows by then), shrinks a
  larger one and encodes it as `render_still`'s preview is (`server::render::fitted`: under 1 MB, quality 85, 70, 55),
  saves `<recording stem>_<t>s_view_<w>x<h>.jpg` in the agent folder or `subdir` through a `.part` published without
  replacing anything (numbered past a file, a `.part` or a link there), and answers its JSON and the image, as a done
  still. Frames are never blurred (the Viewer's privacy preview is the user's; GUI settings never set agents'
  defaults), so their names have no `_blur_`. `status` (read tier, as for the camera tier's texts that point at it;
  the instructions with the player tier say so) adds `player` for a client with the tier: what the Viewer shows, a
  streaming output, a run, whether the window is shown, or why there is no player. Tests: `server::player::tests` on
  `player::tests::Fake` (hosts on simulated cameras, a window's host on a test camera worker; the waits shortened
  under test, their full values checked in `full_waits`): the lists on each host kind, the refusals elsewhere, the
  tier off or narrowed out on a window's host with a player (`consent`), each tool's path, each refusal, the stitch
  wait, every bound (`bounded`), the calls under way (`seats`, `late_seat`), Pause or hiding while a call waits for a
  seat (`rechecked`), open_file's answers once opened (`opened_then`), another open meanwhile (`replaced_meanwhile`,
  and before a change reaches the player, `changed_meanwhile`),
  Pause, the paths (a proxy beside its recording and alone), the player's errors and a panic; `config::tests::player`,
  `older` (what this X5Desk writes with `player`, as a frozen copy of M4a's host reading takes it: the others on).
- Player for agents (M4 stage 8b; the app's `library/agent.rs`, `Library::open_agent`, `player.rs`'s agents' part).
  `agent::Viewer` implements `mcp::player::Player` over the Library's player; `main::hosting` hands it to the window's
  host (unix, `Attach::player`), so `NO_PLAYER` is unreachable there, and a headless host still answers "needs X5Desk's
  window". Its calls come on the host's blocking threads and never wait for the window's frame but for an open: the
  Library publishes what it shows in a slot each time its open item changes (`agent::Shown`: a `Weak` of its player,
  shared with the live outputs; whether an agent opened it; its last Grab still with the player it grabbed from), and a
  call upgrades it and locks the player as the live outputs' thread does: `seek` (`Player::seek_t`: `clip::frame_at`
  from the first frame, as the seek bar), `play`, `pause` and `view` refused under the lock while an output streams the
  Viewer (`Live::streams`, while the source picked is the player, with nothing open too: the outputs `live::running`
  counts, those the Stream place's header names from the settings and Go live as the screen handed them over, so from
  the pass that pressed Go live on, and RTMP, OBS or the camera still stopping, never Syphon's servers kept across Stop;
  `Error::Busy`) or once another open (the user's, another agent's) has replaced the player since the call read the slot
  (read again under the player's lock: `Error::Failed` "shows another file now", `Error::Nothing` when nothing is shown;
  the Library swaps players without that lock, so one replaced just past the check was changed a moment before it went)
  or when that player is not the recording of the file mcp checked (each change carries its `Open::path`: compared
  with the recording's first main file and `.lrv` under the player's lock, so mcp checking one file and the user
  opening another before the change reaches the player refuses it too, `Error::Failed` with `mcp::player::ANOTHER`;
  `server::player::tests::changed_meanwhile`, `library::tests::agent_open`), then the window's next pass asked for
  (`Player::wake`: only a pass ticks the player and draws the
  Viewer; a playing one asks for its own); `settle` (`tick(false)`, then `Player::settled`: a frame shown with its
  stabilisation and, paused, its RAFT stitch; not `idle`, which also waits for tracking runs and the hook's) and `frame`
  (`Player::picture`: `live::Source::draw` into an `Rgba8Unorm` texture, submitted under the player's lock with
  `Player::shows` read there too, the frame drawn, its time, the view, the RAFT stitch or not; never the privacy
  preview's blur; read back once the lock is let go, `player::Drawn`, as the outputs' thread reads its frames after its
  draws: the readback waits for all the GPU's work, which the window and the outputs would otherwise wait for at the
  lock) take GATE shared first, waiting 2 s at most (a surface configure the window retries holds it for a frame; past
  that `settle` answers not settled, so mcp steps on within its own bound, and `frame` fails "call again"), and drop the
  player's `Arc` after it (a last one joins its decoders, which take GATE). A panic in a call is raised again once the
  lock is let go, so it is the call's failure and never poisons the lock for the window. `state`: the recording shown
  (none: nothing, a photo, a plain video; the path the file playing, the `.lrv`'s while it plays the proxy; the equirect
  size the trailer's, else twice its lens pictures'), a streaming output, a run on it that an open would end
  (`Player::runs`: subject tracking, auto framing's analysis; its Grab still not over, not one of a recording shown
  before, which an open does not end). An agent's frame has the Viewer's shape as it drew last, held within 1:1 to 2.4:1
  (16:9 before it drew; the sphere 2:1; `agent::shape`). `view` maps `Aim` onto the Viewer's controls (`agent::aim`):
  the preset or sphere turned to as its buttons turn (`Eye::turn`), then the yaw wrapped, the pitch within ±90°, the
  field of view within the preset's zoom range (the sphere has none, answered 360°); setting where it looks takes over
  from a view that follows a subject (tracking, auto framing) as a drag does (`Player::set_view`), a preset or zoom
  alone keeps it following. `open` pushes an `agent::Opening` to the inbox and waits up to `mcp::player::OPEN` (20 s)
  for the window's `logic` pass (which runs while it is hidden too) to take it, then up to 3 s more for it to be carried
  out; the pass and the open's giving up claim one atomic by compare-exchange, so an open answered `Late` is never
  applied. The pass checks again (no output streaming the Viewer, no run on it, each file under the host's read roots,
  `mcp::window::Local::read_roots`, as `mcp::paths::readable` and `.insv` / `.lrv`), then `Library::open_agent`: refused
  with the open item kept when the trailer or its lens calibration does not open (`Player::check`, no decoder made);
  else exactly the `Work` given (paired by nothing again) in place of the open item (one failing past the check leaves
  the Viewer empty with the error, as the user's own open does), shown in the Viewer as an open shows it (in the
  Library, in place of the browser), the window's place and the window as they are (no tab switch, no raise), not in the
  recents, marked opened by an agent. The Viewer then says "Opened by an agent" (amber, under the file's name) until the
  user opens a file (`Library::open`, which clears the mark; the same file too, which then joins the recents as the
  user's); the window closing answers an open not taken yet `Error::Closing`. Playing while hidden is as before (mcp
  refuses `play` then). Hook lines: `tab: <place>`, `library: agent: <label>`, at the end `library: recent [...]` and
  `library: media [...]` (the editor's, `Library::videos`); `uopen=<file>` opens as the user; `press=` presses the
  rail's places (`rail-library`, …); none of it looked for or formatted without the hook. Tests: `agent::tests::aims`,
  `shapes`, `checks` (the open's checks again), `opening` (taken before or while it waits, given up and never taken
  afterwards, taken but never finished), `refusals` (an output streaming, the read roots, a Grab still of a player no
  longer shown, nothing open); `library::tests::agent_open` (a file without a trailer refused with the user's kept; an
  open given up (`Late`) that the window's pass takes afterwards not carried out; exactly the files given, its `.lrv`
  beside it not paired; its length and rate, the mark, the recents, a change asking for a pass, the frame read back, a
  seek by time and past the end, a zoom or a preset keeping a view that follows a subject and a yaw taking over, the GPU
  lock held past the bound (the Viewer's own in GATE's place, `Viewer::gated`, waited for 100 ms in unit tests: GATE
  held so long would stall the other tests' GPU work), the changes refused under the lock while an output streams, a
  tracking run and auto framing's analysis refusing an open in the window's pass, the user's open of the same file, its
  Grab still running refusing an open and one of another recording not, a change on a player another open replaced
  refused, a `.lrv` alone playing its proxy with its path as given, a photo); `live::tests::running_now`, `picked` (the
  source picked: the Viewer streamed from Go live; `Live::now`, which `main::uses` counts for `camera_release`, still
  the output thread's published state) and `syphon` (Stop with the card on streams nothing); `tests/window.rs` `player`
  (its length and rate; the sphere turned a quarter round is its picture shifted a quarter of its width; on synth's
  patterned recording, `synth::Look::Pattern`, whose views differ: synth's flat lens greys come out one grey once the
  stitch's colour fit evened them), `playermin` (the picture and a turned one while minimised), `playerlib` (on the
  Library's browser; the user's open of the same file; a photo), `playerout`.
- GPU tools (`server::render`). `catalog` (read): what the other two accept, from the app's tables (presets, the video
  sizes: 360 widths without the photos' 11904 and the flat sizes, codecs, rates and ranges, frame rates, looks with
  their names and aliases, the editor's adjustments, stabilisation modes, the flat projections and the Viewer's lens
  presets (`lenses`: id, name, `about`, zoom range, default view, the projection each Dewarp setting comes to;
  `view.lens` + `dewarp` map through `player::Eye`, a contradicting `view.projection` refused), the still's preset-free
  defaults: 360 at 7680, flat 1920 × 1080, quality 92; the blur targets, `faces` and `plates` with their aliases, and
  the pass: one source frame in `blur_every` (3) searched, best effort, what it costs, unavailable with why while the
  GPU is up without burn; what agents can't do yet: follow, photos, LUTs, overlays, timelines, effects), narrowed to
  what the device takes once it is up, and the GPU's state; it never starts the GPU. `render_still` and `export` (local)
  take an X5 recording under the read roots (an `.insv`, paired by `cam::work::pair`: an `.lrv` or `_10_` file finds the
  `.insv` beside it; a proxy alone, a photo or an `.mp4` refused, saying what to give) and write into the agent folder
  or a `subdir` of it, under `name` (a safe file name of 120 bytes at most, the kind's extension stripped, not in a
  camera file's pattern) or `<stem>_<tag>` (the app's `stem_tag`; blurred `<stem>_blur_<tag>`, agents' only, so a
  blurred file is never taken for the sharp one), numbered past a name in use. `blur` (both tools; off unless asked):
  catalog blur ids or aliases, one or a list, or `true` for both. A call is checked in order before the GPU starts: its
  arguments (a feature agents can't use yet, the other tool's field, or a word agents may guess for `blur`, such as
  `faces`, `face_blur` or `redact`, said by name, one set to no told to leave it out; a `blur` of the wrong type), every
  id and range against the catalog (an export's video size from its lists only; a still's free: 360 a multiple of 8, 512
  to 8192 wide, flat 16 to 8192 a side), the host (its jobs file its own, not ending, no timed recording of its own),
  the source, the backend's check of it (`Render::check`: trailer, both lenses, calibration, IMU, rate, length, tracks;
  stabilisation `horizon` by default when it has IMU data, else `off`; with blur: a recording in a file per lens and
  `mcp-noattach` refused, the clip opened as the pass reads it, effects's IMU: an asked stabilisation it has none for
  refused, a defaulted one `off`, and the frames its pass searches counted, `Plan::search`), the device's limits once it
  is up (the texture size, the source's tracks among what it decodes, the codec, size and rate among what it encodes,
  burn there for RAFT and blur), then the destination (made only inside the agent folder, UTF-8, not on FAT or exFAT,
  its free space) and the reservation (Renders, below). An export starts from `pano57` unless it names a preset: none of
  the GUI's settings reach agents. RAFT is the default seam unless the GPU is up without burn (then `raft: true` is
  refused with why); `blur` is then refused with why too (`render::no_blur`: mcp's device check, the backend's check
  under `mcp-noattach` and its submit), with no default to fall back to, so a blurred job parked while the GPU came up
  so fails at its submit: a blur asked for is never dropped. `render_still` waits up to `wait_s` (50 s, also the most:
  `server::WAIT_MAX`) and answers a done still as `album_thumbnail` answers: its JSON in a text block and a preview
  after it (a long edge of 1568, under 1 MB at quality 85, 70 or 55; the newest 8 kept), no structured content; else the
  job, which `job_wait` finishes with the image; once reserved, the call's cancel leaves the still to finish. `export`
  answers its job at once with the length, frames and size and a time guess from the last done export of that size and
  seam (its blur pass taken out: `renders::render_secs`, a record skipped when under 1 s or 10 frames are left), for a
  blurred one the pass first, from the last pass of those targets on this server (else "roughly 2 to 2.5 times the
  span's length on a Radeon 8060S", as measured there; the tool texts say so too). Agent jobs are strict: an export
  fails at the first picture that could not be decoded (after the Mac slept, a damaged GOP), its error naming
  `allow_frozen: true`, which exports it with repeated frames and counts them (`concealed_frames`); a still ends done
  with `concealed`. The job tools take both kinds under one numbering: `job_status` and `job_wait` (50 s a call at most,
  then called again) in frames, with the settings and a phase (`gpu_starting`, `window_encoding`: an export held back
  while X5Desk's window encodes, `waiting_for` says what; `waiting`, `detecting`: the blur pass,
  `setting_up`, `compiling`: the first RAFT flow, `frames`, `finishing`), progress the frames searched and made plus a
  creep while none comes (a quarter of what is left to the next every 5 s) out of the frames to search (the record's
  `search`, so the total holds from the first answer) + the frames + 1, a notification a second at most (while detecting
  the frames searched and the pass's time left, before the first "loading the detectors"). A blurred job's result has a
  `blur` object: its targets, the frames searched and to search, while detecting the pass's frames/s and seconds left
  (the top-level `fps` and `eta_s`, the frames', null then), once done what it found (detections and tracks per target
  asked, the frames blurred of the span's, the pass's seconds; `End::found` in the record; one that ended before done
  keeps the frames it searched, `End::searched`) and a note: detection is best effort (it can miss small, distant,
  turned-away or partly hidden faces and plates), as the schema, the tool texts and the catalog say too; a job whose
  pass kept no track (plate detections `Hide::plates` does not hide count for nothing) ends done, its note saying
  nothing was blurred. A still's pass searches one frame, where no plate track can pass `Hide::plates`, so its plates
  are a photo's (`Ai::plates_still`: the sure ones), as the tool texts say. `job_list` newest first (one host's jobs
  of one time by handle, `job::seq`: a time kept has only ms), `kind` and `limit` (50, at most 500), render rows short;
  `job_cancel` ends a render with no file and no `.part` (waited for 3 s, else "stopping at its next frame"). `status`
  shows the GPU without starting it and counts both kinds; a card's `album_list` items carry their first file's path;
  an AEB shot's, its bracket count.
- The GPU (`export::agent`, the app's engine behind `mcp::render::Render`; mcp has no GPU dependency, and its side is
  tested on a fake). One engine per process (`ENG`, never dropped: dropping an `export::Queue` joins its thread, which
  may be in the driver), its device opened at the first `render_still` or `export` that passed its checks (never by
  `catalog`, `status`, a proxy or a refused call) and kept until the process ends. The host parks such jobs, and one
  task of its own starts the GPU on a blocking thread (`Start`: burn's base, the child's executable, the log sink,
  `halt`; a start under way is waited for), then submits them, or fails them with why. First the self-test in a child,
  `<exe> mcp gpu-check` (Linux `/proc/self/exe`, macOS `current_exe`; run in the temp dir; its stdin a pipe, so a killed
  host takes it along; its stdout's line read back, 16 KiB of its stderr into the log; killed after 20 s or at the
  host's end), so a driver that crashes or hangs at its first init, or decodes wrongly, takes the child down, not the
  host and its camera session. Its steps: (1) the device (Linux, with no adapter at all: no render node, a VM's or
  container's; one the user can't open, the `render` group; else the Vulkan driver), (2) the pipelines
  (`stitch::Ctx::new`), (3) the X5's H.265 Main at 3840 × 3840 and the decode caps per profile (`video::check::h265`,
  `caps`; a DPB mode the decoder takes: distinct, or coinciding with transfer on the decode queue; the NV12 / P010
  output query only logged), (4) the pixels (`check::pcm` at 256 × 256: three H.264 High I_PCM IDRs, luma 16, 128 and
  235, each with a skipped P picture, more frames than the ring has, every luma sample read back exact, none concealed;
  skipped when the decoder refuses High), (5) the encode caps and one picture through each encoder (one that fails is
  left out: with none, stills only); it never attaches burn, so it takes no cubecl slot. Steps 2–5 are `Gpu::first`'s
  check: without `--gpu` an adapter that fails one (or whose device doesn't open) is passed over for the next; all
  failing, the only one's step and error, else step 1 with every one's; its info's `passed_over` goes into the host's
  info and log. A child that crashes, hangs (killed after 20 s) or ends with a code and no answer after the adapter it
  named last puts that adapter on the host's skip list (`Agent::skip`, for the process; not with `--gpu`), and the host
  runs the child again at once with it skipped (`Agent::kid`); the skipped adapters lead `passed_over` (`<name>: the
  GPU check crashed (signal: …)` / `hung (no answer in 20 s)` / `ended without an answer (exit status: …)`) and a failed
  start's why; a child that named none (every adapter skipped) fails the start with their crashes, hangs and exits, no
  step (one adapter, as on Apple silicon: its crash; the child's `no GPU to try` only logged), and empties the list, so
  the schedule's next start tries them all; a crash before any adapter is named fails the start as before. Then in
  process: `gpu::open` with the host's policy (burn attached in it; failed or turned off: RAFT off), the pipelines, the
  caps (the child's when its adapter's name, vendor, device and driver are the host's, else steps 3 and 5 again) and
  the lanes; one log line names the adapter, backend, driver and which of `DRI_PRIME`,
  `__NV_PRIME_RENDER_OFFLOAD`, `VK_ICD_FILENAMES` and `WGPU_*` are set. A start that failed before the process had a
  device is tried again at the next GPU call after 60 s, then 10 min; three crashed, hung or exited children (immediate
  re-runs included) turn GPU tools off for the process at once, as does any failure once it has a device (a second
  device and attach would leak burn's runtime); a halted start counts nothing, a panic in it is a failure. Two lanes,
  each an `export::Queue` on the one device (`x5-still`, `x5-export`), so a still never waits behind an export. A job is
  the one the Export sheet would queue (`set_of` sets what its controls would, the Blur boxes too; `span`, `clip_job`),
  written into the `.part` mcp reserved (`Dest`, strict), its frames checked against the plan's at the submit ("the
  source changed since it was checked"). A blurred job runs the app's exports' privacy pass first, on its lane
  (`Job::pre`: serialised with the lane's GPU work, its stop the job's, the lane `busy`), with the plan's stabilisation
  and targets at the source's rate, in a `scoped` of its own (a wgpu error or panic in it fails the job at once, "the
  blur pass: …"; never exported without it), the models held per searched frame (`ai::MODELS` serves one at a time: a
  still waits out one detection of the export lane, not its pass); then the pass's hook blurs each frame in the job's
  fixed view. Its first use in the process loads the detectors (YuNet on Core ML ≈ 0.6 s, on burn 11-17 s of compiles;
  YOLOX and the plate detector compile per new batch size, also mid-pass), none of it cancellable. Blur is gated on burn
  as RAFT is: `track::Ai::new` would attach burn, and cubecl's panicking handler with it over the host's `Log` policy.
  On the M4 with the earlier plate detector (YOLOv9-t; the user's recording, 2880² lenses; faces and plates, so 7680
  wide) the pass searched 6.25-6.3 frames/s, about 19 source frames/s: a 10 s span detected for about 16 s before its
  first frame, a whole 818 s clip for about 22 min; a blurred 360 still at 3840 took about 1 s once warm (its pass
  0.4 s; the first with every cache cold 28 s), the first searched frame came about 0.5 s after the submit (3 s when the
  server loads the detectors), and blur's `check` adds about 55 ms. On Linux with ours (Radeon 8060S, faces and plates,
  `x5_blur` on 2026-11-13) a 3 s span searches 5.1 frames/s on v635 and 4.1 on v606 (6.1 and 7.5 s, 2 and 2.5 times the
  span); a blurred 360 still at 3840 takes 0.6-1.6 s once warm (its pass 0.2-0.8 s; the first with a cold cache
  10-11 s); over the test (passes, stills, 4K exports) the host's RSS peaks at 356 MiB, the Radeon's VRAM at 1.4 GiB
  above the desktop's and GTT at 0.25 GiB. burn's base: `<cache>/x5desk/cubecl-mcp`, under `--sim` and `X5DESK_TEST` the
  test hook's `x5desk-cubecl` (App).
- GPU faults. The headless policy (`gpu::Policy::Log`, App) never panics on an uncaptured error; each lane polls the
  device after a job (an error there, or its thread gone, makes the GPU suspect too). The poller (one task per host,
  every 200 ms from its first render job until it ends) writes each run's state into its record (readers never ask the
  backend), settles each that ended (a done still once its preview is kept), and probes the GPU at once after a job
  failed as a lost device fails one or a watchdog cancel, and a suspect one at most every 30 s: `poll(Poll)`, then a
  4 × 4 clear read back within 5 s. A failed probe makes it `Dead`: GPU tools off until the server restarts (Claude
  Code: `/mcp`, reconnect), every run of the host cancelled (a submit under way marked: it cancels the run it gets
  back) and settled failed 15 s later at the latest; a parked or waiting job never touched the device and is left (an
  export held back while it was being submitted loses that mark with the hold). On a host of X5Desk's window the render
  worker that lost its device is retired instead (Render worker, above): GPU tools stay on, the next GPU call starts a
  new worker with a new device, the waiting jobs and a submit under way go there (no loss mark on those: the retired
  worker fails what it takes itself), and the poller handles that worker's loss too (`Render::epoch`), stopping only
  that worker's runs (`Run::epoch`; another worker's go on); the texts say so ("…the next GPU call starts another")
  where headless ones say the server must restart. The watchdog
  cancels a run that does not move for 120 s making frames, or 180 s in its blur pass (a searched frame is a move; the
  first loads the detectors), setting up or in the first RAFT compile (never while it finishes its file: the faststart
  shift reads its stop per 4 MiB), whatever the probe says (a decode stuck on its own queue passes one). A run not ended
  15 s after such a cancel or a lost device's (`GRACE`) is settled failed, its lane wedged when the watchdog stopped it
  (the lane's queued jobs failed, new ones refused until the server restarts; the other lane works; on a window's
  host the render worker with that lane is retired: the next GPU call starts another, whose lanes are whole), and from
  then on
  timed recordings are refused (`Shared::wedged`: its thread may still be in the driver, which may take the process
  down; not with a backend whose runs are in a process of its own, `Render::isolated`: the window's render worker,
  whose crash never ends the host). After 5 min without an unfinished render job of the host (once per idle spell) the
  GPU is trimmed: `Gpu::trim`,
  each lane drops its RAFT model (about 150 ms to load again), and the blur's detectors go unless a pass holds them
  (`Models::trim`, under BURN: on the M4 with the earlier plate detector a faces and plates pass left about 160 MB of
  them, faces alone 135 MB, not measured with ours or on Linux; they load again in about 20 ms, burn's kernels kept). A
  blurred job waiting for the models sees its stop (`Models::with_stop`), so a detection wedged on the other lane
  leaves it cancellable, and once that lane is wedged blur is refused while it holds them (`Models::holder`,
  `GpuInfo::blur_stuck`: the backend's check and submit, mcp's device check, the catalog and `status`;
  `render::stuck_blur`), and RAFT too, whose flows would wait for its BURN past their stop: off by default, refused when
  asked (`render::stuck_raft`); a decoder wedged in the pass (effects's frames never look at the stop) goes the way of a
  wedged driver. While one is unfinished the poller holds `cam::awake::keep()` (macOS: no idle sleep; Linux: nothing
  yet).
- Renders: records and files. Render jobs are kept in `mcp-renders` beside `mcp-jobs`, under its lock, a JSON object a
  line (an older X5Desk never reads it), their handles from the jobs' numbering; never resumed by another host. A host
  keeps every unfinished one and the newest 100 finished (`renders::KEEP`, its own pruned as they end; downloads keep
  their own 100). Renders don't hold the camera. The reservation, under `jobs` → `q` → `runs`: the host not ending
  (`closing`, set by the end's sweep under `jobs`), at most 16 unfinished render jobs, the free space
  (`media::part::avail`) after what this host's other jobs on the volume still need (their estimates less what they
  wrote) at least the job's estimate plus 2 GiB (a still: 256 MiB); the record saved before its `.part` exists (a host
  whose records are in memory only, its jobs files another host's or unreadable, refuses GPU tools; a record that can't
  be saved refuses the call); the `.part` made new at the first free name (numbered past a file, a `.part`, a dangling
  link, an unfinished download or render there) and its identity saved. The estimate: a still w × h / 2 bytes; an export
  its rate and 10 % over, or at a QP 1 bit a pixel at QP 24 for a 360 (as if 3840 wide: its bits grow as the square root
  of its pixels) and 1.75 for a flat one, doubling every 6 QP lower; then the AAC and a still's worth. The `.part`
  (`media::part::create`: `O_EXCL`, never through a link) is handed to the job, which writes through it and ends in
  `media::part::finish`: the stop checked after the last write, the `.part` still the open file, a publish that never
  replaces (a file that appeared meanwhile fails the job and stays as it was), every other end removing it by identity
  only. Every cleanup (the poller's, a cancel's, a failed submit's, the end's, a lost device's, the next host's) goes by
  that identity (`media::part::settle`), so a file that took either name meanwhile (a download's, the GUI's, the user's)
  is never removed. An agent folder or subfolder on FAT or exFAT is refused: their file numbers can change across
  mounts, on macOS as a file is written, so a record can't follow its file. The next host settles what a crashed or
  killed one left, by identity, before it prunes: a published file reads done (a `.part` name the link fallback left
  beside it removed), anything else cancelled ("its host ended before it finished"), its `.part` removed if it is still
  that file; a record without an identity (a crash in the µs before it was saved) or on FAT or exFAT unlinks nothing,
  its `.part` left and logged; records not from absolute sources to an `.mp4` or `.jpg` in the agent folder are left
  out. Downloads' `.part` files are never touched. Timed recordings and renders refuse each other, both counted under
  `st` (`rendering`, `timed`; a timed recording also while the camera has yet to begin it, `Rec::secs`): a crash
  mid-render would lose a timed recording's stop, this host's timer; untimed ones coexist (a crash leaves one running,
  which `capture_record stop` in the next host ends).
- The host's end with renders. The pump's exit (`Host::shutdown`, `Drop`, a dead worker) sweeps first, as
  `Host::closing` does earlier at the hosting client's stdin end: no job is reserved any more, a parked or waiting one
  is settled at once, every run told to stop (no lock held), a GPU start halted (its child killed within 50 ms); a
  backend with a process of its own (the window's render worker) ended within `WORKER` (1 s) on a thread of its own, its
  runs then read cancelled. Then the recording's stop and the worker's end, while the renders wind down; then each run
  that ended is settled, every 50 ms until none is left or 8 s after the sweep (`RENDERS`), and the rest as they are, by
  identity (cancelled, logged as "still in <phase> at the host's end"): a writer still in the driver writes into an
  orphan inode and publishes nothing. Nothing joins a GPU thread, so the end stays within `HANDOVER`. Once `mcp::main`
  returns, the app `_exit`s (no atexit, no driver teardown) while a GPU thread may still be in the driver
  (`export::agent::busy`: a lane with a job or a trim, a `Dead` engine's too, a probe or trim running, the engine
  starting; once it has looked, none starts), else it `exit`s.
- Logs: `<cache>/x5desk/mcp.log` (0600, scrubbed, a line per call and per host event, 1 MB then `.1`; the GPU's
  lines as `gpu: …`: its start, the self-test child's stderr and its pass, uncaptured errors, warn-level log lines, 20
  a minute; each render's reservation and end, a blurred one's with what its pass found in the GUI note's words and its
  frames/s without the pass); fronts say what they host or proxy, and every switch, on stderr.
- Test hooks: `X5DESK_MCP_ENDPOINT=<path or pipe name>` overrides the endpoint; without it `--sim` and `X5DESK_TEST` use
  none (they never probe or bind the user's). `X5DESK_TEST` without `--sim` keeps the agent folder and log in
  `$TMPDIR/x5desk-mcp-<pid>` and no thumbnail cache (`Opts::dir`), with its token `mcp-dir=<dir>` (stage 9) in `<dir>`,
  which several processes share (X5Desk's window's `agents=` too), its tiers then from `<dir>/mcp` as a host reads its
  tiers file, which may enable any tier, `delete` and `untested` too, also for a real camera (`cli::hook_dir`; without
  the token `X5DESK_MCP_TIERS` gives a real camera at most `read,local`), and its token
  `mcp-print` prints a line through
  `println!` before serving (which the guard puts on stderr); with `--sim`, its token `mcp-sim-dir` keeps the simulated
  camera's dirs (agent folder, log, records) in `$TMPDIR/x5desk-mcp-<pid>`, for a process test to read after the end
  (`mcp-sim-dir=<dir>`: in `<dir>`, which several processes share, X5Desk's window's `msim=` too: one camera by its
  `usb.lock`, one fake card, `sim::ALBUM`, one kept state), `mcp-sim-rate=<MB/s>` the simulated camera's rate per
  tunnel connection (a download uses 4; 8 by default), `mcp-noexec` makes the start again after a yield fail (its
  `exec` of a path that is not there), and `mcp-noattach` keeps burn off the device, as a failed attach would (RAFT
  off); `gpu-open-fail` (`video::FAIL`: the first adapter's device doesn't open, in the window's process, the host and
  its child) `gpu-check-fail` (the child's first adapter fails step 3; it opens that adapter's device first, so not with
  the 4090 listed), `gpu-check-crash`, `gpu-check-exit` and `gpu-check-hang` (the child aborts, exits with 3, or hangs
  past the host's 20 s, on its first adapter after naming it and before its device opens) test the fallback, the
  window's start check's too. The app's
  `tests/mcp.rs` runs the real binary (`--sim`, endpoint, home, config, cache and temp dirs in a temp dir of its own):
  every stdout line JSON-RPC and the forced print on stderr, stdin's end,
  SIGTERM and SIGHUP ending a host with exit 0 and its socket and temp dir gone (one started with SIGHUP and SIGINT
  ignored surviving them, answering and ending at stdin's end), a client that writes its requests and closes stdin at
  once answered (by its own host and through a proxy), three processes sharing one host (a client of the second on
  2025-11-25, of the third on 2026-07-28) and, its process killed, the other two electing one of them, the 2025-11-25
  handshake replayed, a host started with `--tiers read` narrowing only its own client, and the command line (usage,
  `enable` / `disable`, `--print-config`); a socket path that would not fit `sun_path` (a long `$TMPDIR`) moves to
  `/tmp/x5mcp-<test>-<pid>/`, a Windows pipe is named after its test. The crate's `tests/tools.rs` runs the tools over a
  duplex on cam's simulated X5 (a connection narrowed by its own `--tiers` too; jobs sharing a download, and taking over
  one that stopped, failed or finished and went; a host ending mid-download while the next one waits for the queue,
  which resumes the `.part` once connected, and a third host finding the jobs as they ended; a host whose worker a
  camera call holds up handing them on after `ENDING`; render jobs an earlier host left, settled and listed beside the
  downloads; the GPU tools listed only with a backend); `front`'s unit tests play hosts (the handshake replayed, an open
  request answered, `--tiers` in a proxy against a BOM, batches, unknown names, the answers after stdin's end, a request
  the client cancelled not waited for); `endpoint`'s the election on a temp socket (in `/tmp` for a long `$TMPDIR`).
  Opt-in on a real X5 in Android App mode over USB: `X5_CAMERA=<scratch dir>` (`tests/camera.rs`: a host with its agent
  folder and log there connects without the clock, lists the album, downloads its smallest item and checks its size; a
  second host of the process is refused the camera, "in use by another app"; the camera is released);
  `X5_CAMERA_AGENT=<scratch dir>` (an agent's writes in the tested modes and settings, the camera starting idle in one
  of them: white balance changed and set back, a photo, a timed clip, a clip the host's end stops, a highlight mark,
  then the test's own items deleted; mode, white balance and file list as they began, also when a check fails; not
  `X5_CAMERA_WRITE`, whose app test sets the clock). Beside them the window's own opt-in run (M4 stage 9, app's
  `tests/window/x5.rs`, its rules in the module doc): `X5_CAMERA_WINDOW=<scratch dir>` (absolute; new, empty or an
  earlier run's, cleared, kept after) runs only its cases (`X5_WINDOW_CASES` narrows them), every process's home,
  config, cache, data, runtime and temp dirs and endpoints in that dir, the window with `realcam`, `x5desk mcp` with
  `realcam,mcp-dir=` (the agents' dir and tiers file the window's `agents=`): the USB claim handed from a headless host
  to the window and back, the split (another endpoint's host holds the camera, `Info::held`; the window's Connect,
  `press=connect`, once it let go), agents' connects leaving the clock alone (`clock_offset_s` and the connect's note),
  lending while a host renders, an agent's photo and clip through the window while its preview runs, a download cut
  by the takeover resumed on the window's lane (the same bytes as an uninterrupted one; each file at the size the camera
  served it, the main file no smaller than a fresh listing after the downloads, a listing under it said: the X5 lists a
  clip without its trailer, also later; the probe clip's listed size said 2, 5 and 10 s after its answer), Cmd-Q and
  the Disconnect question and Stop agents' jobs with an agent's recording, the player tools on its own recording (seeks
  inside the clip however short) and its `.lrv`, and its deletes timed; on the X5 a timed clip of the run's holds its
  seconds within 0.5 s (`x5resume`'s, `x5player`'s). It begins only with the X5 in app mode and idle in plain Video or
  Photo, 360 (its mode, white balance and album kept), records and deletes only its own items (named by its capture's
  answer or by a host of the run's stopping the recording it started, the name kept before any listing so a listing
  refused leaves it to the end, or the one new item of its kind right after a photo whose answer named no file; one
  capture pending at a time, and one a failure left pending is settled by its host's stop line, or a stop of a recording
  that began with the run's start by the camera's capture time, never by a later diff of the album; never by a name's
  pattern, a guard refusing any other delete before it is sent and any tool the run does not call), and leaves the mode,
  white balance and the rest of the card as it found them, the camera released by every process it started (a window by
  its `close=` file, also past a bound), also after a failed case or one past its bound (each step of its end on its
  own; the mode and white balance set back before its delete, which waits no longer than the end's bound leaves; a
  delete refused whole tried again an item at a time); anything its end finds otherwise, or an end that did not finish,
  fails the run, new items not its own are said and left alone. The agents' downloads a failed case left kept in the
  run's agents' dir (its queue, jobs and cut files' `.part` and sidecar) are forgotten once none of its processes runs,
  after such a case and at the end: mcp refuses a delete whose items a kept download still wants, the whole request.
  Each phase's bound keeps what may follow it, overruns included, within the 15 minutes; set, `X5_CAMERA_WINDOW` fails
  where no window opens, libtest's arguments leave the test out or `X5_WINDOW_CASES` names anything but its cases.
  Agents' connects set no clock (nor try to: no "time sync" note), the window's own connect sets it, as the user's
  X5Desk does at every connect. Its dry run is the same case functions on the simulated camera (`msim=`, `--sim`; its
  capture time kept on the shared card), named through `X5_WINDOW_CASES` (`x5`: all of them, with `x5guards`: a stray
  photo left alone, a failed, a stuck, a crashed (its recording stopped by its start), a refused-claim and a
  download-cut case (its kept download forgotten, its clip's delete not refused) cleaned up after; `x5resume`'s rate
  probe and retry; an `x5…` name that is none of its cases fails), never in the default run (about 140 s); a case not
  reaching what it was to show fails it. The crate's `tests/capture.rs` runs the capture tools on the simulated X5 with
  capture: the checks before anything goes out, what goes out and comes back, the `untested` tier (and a client's
  `--tiers` leaving it out), the self-timer, an AEB shot as one item (its answer, listing, download and delete), a
  command whose camera call hangs and the next tool's own outcome, a start refused or sent with the capture state
  unreadable, one the camera begins late (the end waits for it and stops it), a timed stop retried after a lost link,
  none sent while a slow start has not begun (`slow_timed`), a timed clip holding its seconds when the camera answers
  its start late or begins after its answer, also past the call's 5 s wait for it (the simulated card's `Card::clips`),
  one whose link is lost after the start's answer, before the camera showed the capture (no stop tried or due; the call
  answers after its 5 s wait for the capture and then its seconds, `host::LATE` and the stop's 45 s, about 61 s in all,
  that its seconds have not begun: `timed_unseen`), a start never begun (cleared after 10 s), a call
  narrowed by a proxy's `--tiers`, a reconnect whose first read fails and one 20 s into a recording, deletes and their
  answers, verified copies in a later host and a changed one, the host's end stopping its recording (also after a lost
  link), a recording keeping the camera from the idle release, the user's own recording left alone; no request ever sets
  the camera's clock or erases its card. - GPU tests. mcp's
  `tests/render.rs` runs the GPU tools over a duplex on a fake backend (no GPU, no samples: every OS):
  `Fake` stands in for the app's engine with a catalog, a check of small text recordings in an `--allow-dir`, a start
  that can fail, take a while or panic, two lanes that write into the handed `.part` and end through
  `media::part::finish` as `export::run_into` does, and runs that can hang ignoring their stop. It covers the refusals
  before the GPU starts, the job limit and free space, timed recordings against renders (and a stop before the camera
  began), names never written over, cancels (running, submitting, parked), submits and every backend call failing or
  panicking, the still's image (also after its call's cancel), the host's end (runs running, queued, submitting, stuck
  in the driver: settled within 11 s, nothing joined), a call held in the check at the end, a record that can't be
  saved, FAT refused (`X5_FAT_DIR`), the next host's cleanup by identity (also after a host killed mid-export in a child
  process of the test), pruning by kind, the job tools by kind (two jobs made in one ms listed as made by the next
  host), a start that fails, rising progress, blur (the Fake's
  pass searches first: the refusals, its status and progress out of the frames to search + the frames + 1, a cancel and
  the host's end mid-pass, one held in its pass, a GPU up without burn; `tests/tools.rs`: a blurred record a later host
  lists) and the scrub's marker through every argument; `server::render`'s unit tests have the checks, the parking, the
  poller's probes and trims, the watchdog (a searched frame a move too), a dead GPU (by a probe and as read; a submit
  under way at the loss; a failed probe that reached a newer device stopping no run of the one before), the end and
  `Host::closing` at
  their `cfg(test)` times (1 s), the blur's result and time guess. `render`'s own `Fake` (a self-test that passes, fails
  or panics) drives `cli`'s `gpu-check` line and `server`'s listing; `cli`'s `reaps` starts a server's SIGCHLD ignored.
  `remote`'s unit tests run the render worker as a child of the test binary (`remote::tests::worker`, `worker::serve`
  over a fake whose runs make frames by themselves) behind hosts on simulated cameras: a still and an export by tool
  calls (the progress mirrored, a cancel, the GPU's state, a wedge, probe and trim, the log lines and stderr), the
  worker SIGKILLed mid-export (the render failed with its end, the host going on, no lost device, the next call's new
  worker rendering), a child that ends at once (`/bin/sh`: started again on the schedule, never in a loop, said in the
  host's log) and one that crashes in its GPU's start, the idle exit (not before the period after a run longer than
  it; a slow trim not holding it off; a request read after it decided goes to the next; a submit after it starts the
  new worker's GPU first), a lost device and a stuck run in the worker through the host (the probe, the lane wedged
  there; the worker retired, ending by itself, a second worker's loss handled too, the next worker whole; an export
  finishing in a worker whose still lane is stuck, also through the next worker's loss; an export waiting meanwhile
  done in the next worker, also one submitted at the loss and then held; a run's device its worker's number; a run's
  last state kept against its later lines; a timed
  recording after a run settled stuck on a window's host), a crash while another process holds the protocol's pipe,
  exports waiting while a
  window's host's encoder flag is set (past the watchdog's periods, a still meanwhile, a cancel at once, the worker
  ending idle meanwhile, then done), the hand-back with a run in the child (its own end at stdin's EOF; the child
  stopped: killed), with an export waiting and with a submit under way, a submit answered just before the worker's end,
  an end behind a pipe a grandchild holds, a job_cancel during a submit on both host kinds, the end's
  stickiness, a stopped child with a full pipe, the drop, a child of another protocol version (also through a host,
  logged), a cache dir that is not UTF-8, a release that finds its waiting export cancelled; `worker`'s the version
  check, the `.part` reopened only as the reserved file, a backend's panic answered, the runs' last states at stdin's
  end. The app's `worker_synth` (every run, on synth's recording) and `x5_samples_worker` (`X5_SAMPLES`) drive the real
  `x5desk mcp render-worker` through `Remote`: a still, an export (a 1 s one from the samples), the worker killed
  mid-export, its run failing with the worker's end and a new worker rendering the next still, and (synth) `Remote::end`
  mid-export: the worker's own end within `host::WORKER`, the run cancelled, nothing published.
  The app's `tests/mcp.rs` runs the GPU tools on this machine's GPU, one server at a time, on `export::synth`'s
  recording (300 frames of 256² a lens): `gpu-check`'s one line, `--gpu` (`gpu_flag`: `x5desk --gpu list`, then
  `gpu-check --gpu=<X5_GPU>`, by default the default's index, on the adapter the list names, and one matching none
  failing at step 1 with the list; the app's `main` and crate video have the flag's and the match's unit tests,
  Settings' `decode_checks` `Decoder::fake`'s redos in the device's count and the Graphics row), `mcp-noattach` (a
  still without RAFT, `raft: true` and blur refused), a 360 still and two exports followed to done, a cancel at 10
  frames or more leaving nothing, a still overtaking a RAFT export (the lanes), blurred a still and an export followed
  to done (`gpu_blur_synth`), one cancelled in its pass and a still done while a whole-clip export still detects
  (`gpu_blur_lanes`, no RAFT: the models held per frame), stdin's end and SIGTERM mid-export, SIGTERM in the first RAFT
  compile (burn's cache cold: the end waits `RENDERS`, settles and `_exit`s), a proxied client's export ending with the
  hosting client's host; their `XDG_RUNTIME_DIR` is a kept `<temp>/x5mcp-gpu-run`, so the hook's cubecl cache stays warm
  across them, and on macOS `CFFIXED_USER_HOME` the test's home. Its `x5_samples` (`X5_SAMPLES`: `v635.insv`, else its
  first `.insv`) is the milestone on real footage: the catalog, RAFT stills 360 at 3840 and flat 1920 × 1080, 2-5 s
  exported flat 1280 × 720 H.264 and as `pano4k` with RAFT, a whole-clip `pano57` cancelled at 30 frames or more,
  stdin's end with an export running (the files copied to `X5_EXPORT_OUT` when set). Its `x5_blur` (`X5_SAMPLES` too)
  asserts nothing of the content: blurred 360 stills across the clip find something and differ from the sharp one past
  its noise floor (rendered twice), a 3 s export's frames between the searched ones keep the blur (`Hide`'s bridge), a
  whole-clip pass with a still overtaking it, cancelled, and at stdin's end. Below them: export's `tests/export.rs` on
  the synthetic recording (the handed `.part` published, nothing replaced, a link at the `.part`, a stop in the last
  frame and in the faststart shift, a queued cancel, panics in a job and as it drops, two lanes at once, `detach`,
  strict and `frozen_ok` on a damaged recording; `Job::pre` first, once, on the lane, and a cancel, an error, a wgpu
  error or a panic in it or its hook failing the job with nothing left), `video::check`'s GPU tests (the streams, the
  pixel check at 256² and 400², the X5's H.265 Main and Main 10, every profile's caps and encode probe), the app's
  `export::agent` unit tests (the catalog's tables, `set_of`, ranges, the settings shown, `busy` while a lane or a probe
  may be in the driver, the size estimates against sizes this Mac's encoders made; blur's check, a blurred run on the
  tests' device, `blur_run`: detecting, then frames, what it found, a cancel in its pass, a still after the trim (which
  dropped the detectors); `blur_stuck`: blur refused at check, submit and in the GPU's info while a wedged lane holds
  the models, RAFT off by default and refused at submit; `agent_grab_parity`: an agent's blurred still the app's Grab
  still byte for byte, `X5_SAMPLES`), `export::tests::parity` (`span` and `clip_job` build the jobs `Keep::video`
  built), `privacy_synth` (the pass's counts and note on synth, recorded before the pass was factored out),
  `privacy_parity` (`Keep::privacy` against that old code, `X5_SAMPLES`, each case finding each kind it asks for: its
  plates-only second from `X5_PLATES_AT` s, 1 by default) and `ai`'s `with_stop` and `trim` (loaded models dropped). The
  app's tests that load Core ML in the test process (a face pass: `export::tests`' `plates`, `faces`, `timeline_faces`,
  `gate`, `privacy_synth` and `privacy_parity`, `export::agent`'s `blur_run` and `agent_grab_parity`, `ai`'s
  `auto_v635`) skip on macOS without `CFFIXED_USER_HOME` (`ai::tests::no_cf_home`), so they never write the real
  `~/Library/Caches`: set it, with the rest of a scratch home, for cargo runs there. Crate track's do too (their own
  `no_cf_home`): `tests::coreml`, and footage's `privacy`, `plates` and `highlights`.

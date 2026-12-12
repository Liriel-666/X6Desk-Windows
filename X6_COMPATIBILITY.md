# Insta360 X6 compatibility work

The Windows backend and camera-format support are separate milestones. The upstream
application identifies itself as an Insta360 X5 editor; compiling it for Windows does
not make its X5 calibration and motion conventions correct for X6 recordings.

## Confirmed source-level blockers

- `crates/stitch/src/calib.rs` recognizes the X6 bare-air lens ID `193` only with
  V6 offsets and checks matching profile IDs and dimensions in both lens records. This is
  structural parser coverage using synthetic coefficients, not a validated X6 footage
  fixture. X6 dive-case IDs `198` and `199` remain unsupported because they need
  dedicated optical conversion.
- The parser's V1/V2/V3/V6 layouts are already represented. The V6 record contains
  five radial, four tangential and four thin-prism coefficients; all 13 are retained by
  the current Omni model. Public reverse-engineering of the Insta360 camera profile
  identifies X6 bare-air lens ID 193 with a 200° full FOV and a 190° blend angle.
  The current renderer still uses the shared X5-oriented blend/mask path, so the
  vendor profile values are not yet fully applied or validated against X6 footage.
- The same profile evidence identifies X6 dive-case IDs 198 and 199 and a dedicated
  radial mask recipe. This branch deliberately rejects them until that accessory-specific
  optical conversion and mask are implemented; they must not be treated as bare-air.
- The current rotation builder and the fixed second-lens rotation are documented in
  the code as X5-specific. X6 calibration needs its own camera-frame conversion; the
  IMU axes and stabilization pose must use the same conversion.
- `crates/export/src/lib.rs::Head::open` chooses the first two video tracks and reverses
  them only for metadata stream value `4`. Verify X6's actual stream value and track
  order against camera footage before relying on this ordering.
- The clip opener currently reads the first two video tracks from the MP4 container.
  X6's two-lens recording layout must be checked against real samples, including H.265
  profile/bit depth, frame timing, audio track and metadata trailer alignment.

## Required validation before enabling X6

1. Add anonymized/sample X6 fixtures that include the actual V6 offset, both video
   tracks, trailer IMU and exposure records. Keep any proprietary footage out of Git.
2. Validate the X6 bare-air V6 calibration against a real recording and compare both
   lens projections against known image coordinates or a verified reference implementation.
3. Confirm front/back track order, crop offsets, image-circle/FOV limits and blend
   geometry for both lenses.
4. Transform the X6 IMU axes into the same body frame used by the stitch shader; verify
   static horizon, yaw direction, pitch direction and rolling-shutter correction.
5. Check 8-bit NV12 and 10-bit P010 paths separately from the stream's actual SPS data.
6. Compare stitched frames and stabilization against Insta360 Studio or another
   trusted reference before marking X6 support as enabled.
7. Only then enable the appropriate lens profiles. Keep unsupported lens/accessory
   profiles explicit and fail with a useful diagnostic rather than silently using X5
   geometry.

## Source notes

The X6 lens-ID/FOV/blend references above are cross-checked against the public
[OpenSpeleo Insta360 camera profile registry](https://github.com/OpenSpeleo/insta360-rs/blob/9a5b89173b48dcc561b64dba91f9eb17520250ed/src-rust/profile.rs).
Its INSV format notes describe V6 as five radial, four tangential and four thin-prism
coefficients. These are useful independent format references, not a substitute for
recording-specific calibration and image comparisons.

The original application describes its calibration, lens geometry and tests as X5
specific in `ARCHITECTURE.md` and `crates/stitch/src/calib.rs`. For X6 format research,
the following public projects are useful implementation references, not official
Insta360 specifications:

- [OpenSpeleo/insta360-rs: INSV format notes](https://github.com/OpenSpeleo/insta360-rs/blob/9a5b89173b48dcc561b64dba91f9eb17520250ed/docs/INSV_FORMAT.md)
- [OpenSpeleo/insta360-rs: X6 lens profiles](https://github.com/OpenSpeleo/insta360-rs/blob/9a5b89173b48dcc561b64dba91f9eb17520250ed/src-rust/profile.rs)
- [CaptRauti/InstaReframeX6: V6 calibration extractor](https://github.com/CaptRauti/InstaReframeX6/blob/main/tools/insv_calib.py)

The Windows CI runs the synthetic calibration parser tests, including the X6 bare-air ID and unsupported dive-case IDs. These tests do not replace the real-footage and projection checks above.

No X6 footage has been validated by this branch yet. X6 playback, stitching and
stabilization must remain marked as unverified until the tests above pass.

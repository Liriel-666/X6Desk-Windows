# Todo

Merged on 2026-11-10 from the comparison with golblick, `worktable:/archive/x5desk/plates-train/PLAN.md`, the open
risks of the desktop app plan (2026-10-22) and the open questions about the camera. Items already done in the code were
left out.

Since 2027-01-01 the raw data of finished measurements is on the machine worktable: what an item names as
`target/<name>-scratch/...` and isn't there any more is in `worktable:/archive/x5desk/measurements/<name>-scratch/...`,
the only copy. Their scripts and notes are still in `target/`.

## Stitch: takeaways from golblick

From comparing our stitch with golblick's notes
(<https://github.com/AkshayRao27/golblick/blob/main/docs/formats/insta360-agent-notes.md#stitching-the-seam>;
comparison page <https://claude.ai/artifact/WzKEEXqGvqmLj1ojXMq9p8>). Their figures are theirs, on their clips.

- [x] **Two bands on the template path.** Without flow (live preview `fs`, exports with flow off) `stitch.wgsl`
  `seam` hands detail over across a narrow fade, min(3°, max(1.5°, 4 rows)), and the lenses' difference blurred
  over about 3° across the 6° ramp (golblick); the blur comes from `low`, a pass over each lens into blocks about 3°
  across (decoded NV12 has no mips), recorded with the stitch and in `Preview::colour`. The flow path (`shade`,
  `main`, `ff`) is untouched: RAFT frames identical before / after. 24 frames each of 635 / 606 / 627 (5.7K, colour
  fit on), against the single ramp: ghosting 1.66 / 1.59 / 0.80 → 0.56 / 0.54 / 0.32 levels and seam error
  (gradient domain) 64 / 52 / 37 → 32 / 26 / 19, lower on every frame; the low band's step 2.20 / 0.92 / 0.30 →
  1.96 / 0.72 / 0.33 (627 worse). Cost on the Radeon: +0.3 ms a 5.7K frame (0.7 → 1.0 ms), +0.2 ms a new
  preview frame. Open: on these clips a lone 1.5° fade scores as well; the low band pays only on a brightness step
  between the lenses (lens 1 × 0.8, colour matching off: step 4.4 lone fade, 3.0 two bands, 3.1 single ramp), and it
  spreads a very near object's edge into a soft 6° haze (635 railing). Scoring: `target/bands-scratch/harness`.
- [ ] **Lens guards.** With guards on, the mask at 200° (`calib.rs` `pack`, q[16]) blends the guard's rim into the
  overlap. golblick reads a stored guard factor of 1.0225 (field of view about 2.25 % narrower) and picks it per
  photo by scoring the overlap at both angles. Find the field, shrink the image circle when set; needs a clip shot
  with guards.
  X6 data from the contributor of issue #1 (2026-12-16, one body, Premium Lens Guards): trailer field 68 is 5 with
  guards and 0 without, calibration strings #111 / #112 unchanged; a correction fitted on one guarded still (both
  focal lengths ×1.018, first radial coefficient +0.056 a lens, a 192° mask) brought the angular disagreement with the
  camera's own panorama from 0.94–1.10° to 0.29–0.30° on four guarded clips (4K30, 8K30, 8K50), and forced on a bare
  clip made it worse (0.28° → 1.00°). Asked for (2026-12-17): field 68 read as metadata first, with tests on
  synthetic trailers; then the correction from a table by model and guard state, checked on a second body or scene.
  Field 68 is read since PR #8 (squash-merged 2026-12-20 as 51516cb): `media::insv::Meta::guard_code`, the raw value,
  not interpreted (the contributor's clips: X6 0 bare and 5 guarded, X5 0 bare on two clips at v1.14.21, X4 6 bare).
  The X6's correction is in since PR #9 (squash-merged 2026-12-21 as f842757; `export::calibration`): chosen by optics
  alone (the camera, guard code 5, lens type 193, calibration version 6, the calibration side and the crop), not by
  firmware, resolution or frame rate. Checked on that tree: effects, stitch, export (all but `segments`, the Radeon's
  rate control, below) and the app's unit tests. Open: the live USB preview stays uncorrected (the camera sends no
  guard code there); the nadir got worse in 49 of the contributor's 60 frames; a second guarded X6 body would test the
  fit.
  Unknown: what the X5 writes with guards. The user has X5 lens guards, stored away (2026-12-17): a pair of X5 clips
  with and without them comes later.
- [ ] **Score colour matching against the Insta360 app's export.** golblick found lens balancing worse than none against
  the vendor player (error 4.0 with, 2.4 without; near content moved 10–13 levels). Ours (`Opts::colour`, on by default:
  `app/src/export.rs` `colour: true`) was never scored that way. Error against an Insta360 app export of the same clip,
  on vs off; turn the default off if off wins. No app export of a clip we hold exists yet. Proxy (stab footage test
  `level`, 2026-11-20), the camera's own stitched thumbnail after alignment, 320 × 160 (low frequencies only), per 15°
  of seam the step lens 1 − lens 0 over 3°–15° either side: ours off within 0.44 levels (median) of the camera's, on
  1.20 (12 handheld clips, on worse on 11); scooter clips, rider and scooter close to the seam, 0.71 / 8.18 (35, day and
  night, on worse on all). Ours off matches the camera's step within 0.2–0.6 levels, i.e. the camera balances nothing in
  its own stitch; that is all this shows, the Insta360 app's export runs its own matching. Weak, so the default stays
  on. Needed: its 360° exports of v635, v606 and 2026-03-04 `_672` (equirect at the largest size, no filter, colour
  preset, enhancement or denoise, horizon levelling off), scored with the same alignment against ours, colour on and
  off.
- [x] **Decline rule for the flow.** golblick keeps the straight seam unless the alternative cuts the disagreement
  by 10 % (and the straight seam disagrees by 2 grey levels or more). Ours (`Flow::decline`, on in `Flow::RAFT`;
  `post.wgsl` `judge`): per 10° stretch of the seam, on the belt RAFT saw (no lens samples, no readback), the mean grey
  |lens 0 − lens 1| over ±3° straight and warped with the new flow, smoothed over time (0.1); a stretch failing either
  test fades its flow to the template through the flow's own smoothing, weights linear between stretch centres.
  Decided per frame the stretches flipped on 3–20 % of frames, and each flip moves the flow by its full size: wobble
  +14 % / +12 % on v635 / v606 H. A per-frame decision over the whole seam never declined on these clips. Scored by
  `tests/stitch.rs` `seam_score` (ignored; the belt dump's seam ±3° and wobble, sampled from the lens pictures on the
  CPU), 40 frames at the start / middle, RAFT always → rule: seam v635 8.17 → 8.19 / 7.76 → 7.79, v606 6.80 → 6.80 /
  5.14 → 5.14, v627 (night) 4.79 → 4.81 / 4.04 → 4.10; wobble 0.410 → 0.372 / 0.388 → 0.388, 0.412 → 0.411 / 0.404 →
  0.398, 0.326 → 0.276 / 0.184 → 0.164. So the wobble drops on all six (−5 % mean) but the seam rises on four (+0.3 to
  +1.4 %, mean +0.4 %): where the 2-level floor declines dark ground the flow still helped, and on flat walls where it
  cut about 10 %. Night bike rides (669, 713): seam −2.2 to +0.4 %, wobble −24 to −36 %; there RAFT mangles close
  bike parts and lights the template leaves whole. Declined: 1–13 % of stretches by day, 32–52 % at night. Export
  speed (v635 5760 Main 10, Radeon) unchanged: 12.74 / 12.80 fps against 12.77 / 13.01. Open: the belt reads 20–30 %
  less disagreement than full resolution, so the floor acts at about 2.5 levels there.
- [x] **Levelling check without a rig.** Correlate the stitch with the camera's own stitched preview (trailer
  thumbnail) to check the IMU axes and the Mahony gains independently. golblick: FFT correlation, global 256 × 128
  then 512 × 256, 47 of 48 X5 stills aligned. Done as stab footage test `level` (2026-11-20): the thumbnail is the
  camera's levelled equirect (NV12 1280 × 640, BT.709, framed on lens 1 like ours) of the frame 2.97 s in where the
  camera marks the trim start (#154) 3 s, 1 s into a dash-cam segment, else frame 0; our horizon-levelled stitch of it is
  aligned by correlation (yaw × tilt ±30° at 160 × 80, then 320 × 160 and 640 × 320; a known turn comes back within
  0.02°). 47 of 48 clips aligned (`X5_LEVEL`). Handheld / stick (12): residual tilt unrelated to the camera's tilt
  (−30…77°), so axes and signs hold. Scooter rides (35 dash-cam clips, 0.3–0.7 g of vibration) were 6.0° rms, up to
  16°: `Track::new` now averages the accelerometer over ±50 ms for the gate and the correction and runs a second
  backward pass (a 0.5 s seed added nothing on top): rides 2.25° rms (median 4.8° → 1.3°, max 6.0°, better on 27),
  handheld 0.98° → 0.91° (better on 7 of 12); image horizon v606 0.78° → 0.96°, v627 1.10° → 1.00°. Left: rides
  still up to 6° (2026-04-13 `_723`, 04-16 `_738`, 03-11 `_720`: 4.8–6.0°); the image now prefers Kp 0.05 / Ki 0.001 by 0.08°, the camera the current gains,
  kept; 692's thumbnail frame is not 1 s in. The live preview's filter (`app/src/feed.rs` `Att`) averages the same way
  (the last 100 ms) and starts from its first window: on seven recordings' IMU at the stream's rate its gravity is
  0.5–4.9° rms off the files' filter's (raw samples: 2.5–16.7°; test `ride`); not tried on the camera's stream.

## Stitch: takeaways from insta360-stitch

From comparing ours with <https://github.com/rgryta/insta360-stitch> (Rust, MIT or Apache-2.0; read 2027-01-01, no
pictures compared). Its figures are its own and serve as a check only: ours are measured on our clips. Counts below are
over our X5 recordings. Its seam flow isn't worth taking over: simpler than RAFT by default, with double edges left on
near objects by its own account.

- [ ] **Each lens its own exposure time.** `stab::poses` times both lenses by sensor 0's exposure record (`EXPOSURE`),
  but the X5 exposes them differently: sensor 1's record (`EXPOSURE1`) differs by 1.2 ms (median) on `_631`, 3.3 ms on
  v635, and by 10 ms on at least 5 % of the frames of `_616`, `_617`, `_619` and `_910`. With the stamps at the end of
  each exposure, lens 1's middle is off by half of that: 5 ms, 0.5° at 100°/s (computed, not seen in a picture yet).
- [ ] **Colour matching near the seam only.** `stitch.wgsl` `tex` applies the fit to the whole lens picture;
  insta360-stitch corrects a band around the seam, varying along it, and leaves the rest of the picture alone. Our proxy
  against the camera's own thumbnail (above, "Score colour matching") has our matching worse than none on 46 of 47
  clips.
- [ ] **Lens guards, a second field.** Trailer field #104 says which guard the camera itself found, by insta360-stitch's
  reading; it is 3, none, on all 46 of our recordings (#68 is 0 on all). By its figures an X5 guard left uncorrected
  moves each lens's picture by about 2.6° at the seam. Our X6 correction agrees with its one within about 0.3° there,
  under an assumption for the bare lens. The work is "Lens guards" above; the user records the pair of clips on
  2027-01-02.
- [ ] **Video denoise over several frames**, after 0.1.0. Turned down before because the camera denoises, but trailer
  field #149 says whether it did, by insta360-stitch's reading: off in 8 of the 26 recordings we have as `.insv`, the
  camera's filter in 8, PureVideo in 10. First show on our clips that those 8 are noisier; then a spike of the gain and
  the cost a frame.
- Not taken up: merging AEB brackets into one HDR photo (the X5 leaves that to software), and the camera's trim marks
  (#154 / #155, read and used by nothing: 21 of 46 recordings carry one, 3 s at one end or both).

## Plate detector (branch `plates-yolox`, worktree `target/plates-wt`)

Training and evaluation tools in `worktable:/archive/x5desk/plates-train` (`PLAN.md` there), the tests' fixtures in
`target/plates-train/eval-fx`. Held out for good: the 2026-03-04 night
ride; held out of the flag training: 2026-04-16 and the sample clips v606 / v627.

- [x] **`Hide`'s timing** (c856743). Most "wrong blur" flags weren't detector mistakes: a plate passed within
  metres sweeps about 4° a searched frame, beyond the linking reach, so each detection became a track of its own,
  held still for 0.25 s on both sides (a row of blurs beside the plate, 722 frame 2829). Fixed in `privacy.rs`
  (`SWEEP` 30°/s for a track's second detection within `SOON` 0.25 s, `CARRY` 0.15 s, `BRIDGE` 0.5 s; plates only).
  Third gallery (`scripts/views3.sh`, changed views only via `views_diff.py`), reviewed 2026-11-11: 18 wrong blurs in
  17 of 78 views, no missed plate; blurs over a plate hidden for a few frames are wanted. Most were detector mistakes
  flagged before at nearly the same spot; the new ones came from `SWEEP` over gaps of 0.3–0.8 s, joining a stray
  detection to an unrelated plate track, hence `SOON`. Rendered again with `SOON` (`views3.sh views4`; the Rust output
  matches `rule_eval.py`'s replica): under the current rule blurs on nothing 23 → 14, on unreadable plates 26 → 19,
  plates covered 239 → 241, marks uncovered 8 → 7; third gallery 14 → 10 flagged, none of 74 lost; `plates_flags`
  89 → 71 of 1,003 still blurred, 265 of 280 kept; `plates_rides` 2 of 85 uncovered (was 4; both unreadable), none
  of 32 readable; `plates` unchanged; models/README updated. Left: a carry past a car that turns its plate away (740 frame 3078),
  a backward carry from a plate that comes out from behind the camera mount onto a headlight (718 frame 2258), and
  detector mistakes the timing only moves (717, 737, 741, 689). Faces still use the old timing.
- [x] **Hard-negative fine-tune** (2026-11-25). The flags of 2026-11-10 judged the blur `Hide` drew, not a detection,
  so they were shelved; the detection review of 2026-11-24 (one detection a card, on the crop the detector saw) gave
  clean labels. Figures in models/README; scripts in `target/neg-scratch`, crops and
  checkpoints in `worktable:/archive/x5desk/measurements/neg-scratch`.
- [x] **`plates_flags` can't measure a new model** (2026-11-29, `target/flags-scratch`). It read the detections frozen
  in its fixture. It now searches as `plates_rides` does (every 3rd frame within half a second of each of the 148
  labelled frames of 41 clips; the clips in `X5_FLAGS`, folders `:`-separated: plates-train's `night/samples`,
  `own/samples` and the samples). Each line of `flags_regions.txt` and `flags_marks.txt` ends in the gallery
  equirect's pose (`plate`): 0018c58's, which are the galleries' (stab, the trailer reader and `clip()` are the same
  from 11-03 to 344ecfa; the galleries' detections carried with them land on today's at a median 0.04°). Today's
  levelling moves the labelled regions by a median 2.0° (p90 6.6°, at most 15.7° on walk clip 604), 894 of 1,313 by
  more than 0.4 of their width. Carried, 203 of the 216 plates of 30 px or more lie on one of today's regions (92
  uncarried); on crops every carried label sits on its object (`sheet-carry.png`, `sheet-marks.png`). Through the old
  test, frozen detections and fixtures both carried give 38 / 205 / 0 as before, and the bc5725e detections carried
  give the README's 38 / 206 / 0 and 34 / 205 / 0. On today's main (RTX 4090 / Radeon): 27 / 28 of 741 still
  blurred, 203 / 203 of 216 kept, 1 / 1 mark uncovered; the pre-fine-tune model 36 / 35, 204 / 203, 1 / 1. A run
  takes 4,193 s on the 4090, 1,097 s on the Radeon (decoding each clip from its start). `plate_views` writes each
  view's pose (`q`) into `views.jsonl` for the next gallery; plates-train's `scripts/flags_fx.py` doesn't append it
  yet. Old fixtures in `eval-fx/flags-without-pose-2026-11-29`.
- [x] **722 frame 2829 uncovered on today's tree, either model** (2026-11-29, `target/sweep-scratch`). Not a loss in
  the export: 8K exports with plate blur (horizon and direction lock, frames 2799–2862, Radeon) blur the plate on every
  frame from 2823, edge-on before that; 0018c58's export too. The search missed it at 2826 and 2829: the van passing
  within metres is 40° wide, its plate 10 px in the van's 53° crop (nothing ≥ 0.01 today; 0.135 on 0018c58's stitch,
  the van rolled 10° there), and `plate_crops` dropped YOLOX's box of the van's rear inside it (IoU 0.67), whose 37°
  crop finds the plate at 0.60. `Hide`'s backward carry already follows the sweep at the track's speed (at 2829 0.36°
  off the plate, covering it); the mark's top fell out because the mark sits 0.68° up-right of the plate with the
  galleries' larger box. Fixed in `plates.rs`: `FINER` 0.75, a box inside a surer one keeps its own crop when that
  crop is under 0.75 of the other's (15.04 → 15.07 crops a frame, estimated). `plates_flags` (RTX 4090 / Radeon):
  27 / 28 of 741 still blurred, 203 / 203 of 216 kept, no mark uncovered (was 1 / 1); `plates_rides` and `plates`
  unchanged (Radeon). 0.75 is set on this one van (its ratio 0.70): no labelled near-vehicle plates to check it on.
- [x] **The 669 false positive** (2026-12-02, `target/p669-scratch`). The gap between a scooter rider's leg and the
  scooter's leg shield, 669 frame 1357 (2026-03-04, held out): region 1 of the first gallery's yaw −90 view, flagged
  wrong, the only region of that view in every later gallery showing the frame (`views2` to `views6o`).
  `junk_held.json`'s entry for the frame is the delivery box's lower panel beside it, flagged too and dropped by
  `Hide`'s later rules. The hard-negative fine-tune dropped the gap without having seen the ride. Searched as the
  export does (every 3rd frame within 2 s, level, 7680, Radeon), the plate model sees it in the 61–76° crop of a tall
  YOLOX truck box (19° × 47–57°, 0.11–0.67) over the rider and the building behind him: the shipped model scores it
  0.012–0.017 on 3 of 80 searched frames (nothing ≥ 0.1, no track, unblurred on all 241 frames), the pre-fine-tune
  model 0.11–0.58 on 71 (6 sure, 131–144 px: one track, hidden by `TWICE`, blurred on all 241). The box panel: one
  detection of 0.10, not hidden. An 8K export with plate blur (horizon lock, frames 1237–1477) blurs the three parked
  cars' plates and nothing within 60° of the scooter.
- [x] **Re-pick `Hide`'s plate rule** (0018c58). A track is now also hidden
  with `MANY` 8 detections of score `VERY` 0.8 or more within one second, at any width (`privacy.rs`); `TWICE` sure
  detections stay. On the reviewed views (`rule_eval.py`): blurs on nothing 14 → 17 (a car seat behind glass 720/803,
  a white wall 690/2490, a car's flank 691/934), on unreadable plates 19 → 22, plates covered 241 → 338, marks
  uncovered 7 → 2 (692/56 and 717/2638, which no rule reaches). Dropping the width gate outright: 34–36 blurs on
  nothing. A single high score adds wrong blurs and no plate (689 frame 807 was covered already). Whole segments
  (28 min): 359 more hidden tracks (2,113), blurred track-time +18.6 %; 19 of 20 sampled additions are car plates of
  13–28 px. `plates_flags` 38 of 741 wrong still blurred (was 32), 205 of 216 kept, no mark uncovered (was 5 of 8);
  `plates_rides` 2 of 85 (both unreadable), 0 of 32 readable; `plates` unchanged. A 60 fps clip gets twice the
  chances at 8 detections; the variant "80 % of the second's searched frames" (not built) scores 13 / 18 / 276 with
  every coverable mark covered. Fourth gallery (`views6d`, software decode; flags in `views6d/flagged`): the rule
  adds 159 regions in 121 views and removes none; the user flagged one of them (the car seat 720/803) and marked
  no missed plate. Three more flags are regions the old rule draws too (720/803 a second one, 689/2141, 689/2999).
  The 80 % variant drops the car seat (15 of its second's 20 searched frames) and with it 86 of the 159, all at
  60 fps; 75 % keeps the seat and still drops 69. So the count rule stands unless the user says otherwise; the
  car seat is the detector's mistake. The user kept the count rule (2026-11-13), and `VERY` 0.8 within one second
  (2026-11-29).
- [x] **`flags_fx.py` and the fixtures.** Regions are labelled by the views that show them whole (wrong in all of
  them: 741; plate in none flagged: 572, of which 216 are 30 px or wider; the rest, 462, left out), with both
  galleries' flags and the 8 marks (`eval-fx/flags_regions.txt`, `flags_marks.txt`; the old set in `eval-fx/flags1`).
- [x] **Plates no vehicle crop holds are never searched.** The van plate of 717 frame 2638 (about 50 px) is one: the
  van's front sits between the rider's legs and the vehicle model never scores it above 0.2, while the plate model
  finds the plate at 0.79–0.91 on any crop of 20° or less centred on it (0.42–0.85 at 24°, nothing from 48°). The
  vehicle detector also misses close-ups (in the downloaded stills: 1080 of 1747 greenpack, 455 of 915 Tgmt) and cars
  passing within metres (692 frame 56). A search that doesn't depend on a vehicle needs a plate detector that knows
  scenes without one first: ours was trained on vehicle crops only.
  - Tried and dropped: a ring of 18 crops of 22° along the horizon at pitch −3° (the sure plates' median; 95 % of
    them lie within its ±11°) next to the vehicle crops, each half on alternate searched frames
    (`target/crop-scratch/ring.patch`). It covers both marks, the regions squarely on the plates, but shown crops
    without a vehicle the plate model fires on lettering, signs and posters, the rider's own legs, bumper corners and
    tail lights. On the reviewed views (a run on the 4090, both searches on the same vehicles): 35 new regions, by eye
    5 on plates, 4 on unreadable plates, 26 on nothing (a rental truck's side lettering became a 15° plate, also in
    `plates`: v606's area holding no labelled plate 0.17 → 75.8 deg² a labelled frame), 5 gone (1 plate, 1
    unreadable, 3 nothing); `rule_eval.py` blurs on nothing 17 → 21, on unreadable plates 22 → 20, plates covered
    338 → 334, marks uncovered 2 → 0, regions on no labelled spot 14 → 40; `plates_rides` 2 → 1 of 85 uncovered (a
    49 px plate nobody can read), readable 0 of 32 either way; `plates` covers the same labelled plates. Cost on the
    Radeon (vehicle detection and plate search a searched frame): a quiet clip 3.0 → 12.0 crops, 29.1 → 37.5 ms
    (34.4 → 26.6 frames/s), a busy one 20.4 → 29.4 crops (41 at most), 42.8 → 51.2 ms (23.4 → 19.5 frames/s); on the
    4090 over all reviewed frames 13.2 → 22.2 crops, 38.3 → 50.0 ms. The whole ring on every frame: 58 regions on no
    labelled spot (61 new regions, 42 on nothing by eye) and 9–10 ms more again. Skipping ring crops a vehicle crop
    already shows saves nothing (1.4 % of them lie 90 % inside one). Next if retried: hard negatives from the ring's
    own hits (their labels are clean, unlike the flags), then measure again. Rechecked on 2026-12-01 with the
    fine-tuned model and the level search (the patch had stayed applied, uncommitted, in `target/plates-wt`; adapted to
    today's tree in `target/platewrap-scratch/ring-today.patch`, not ported; Radeon): `plates` v606's area holding no
    labelled plate 0.11 → 62.08 deg² a labelled frame (guess: the same truck's lettering), plates found v606
    226 → 308, v627 236 → 284, uncovered the same 61 of 100, plate search v635 / v606 / v627 25.1 / 28.0 / 33.1 →
    32.0 / 35.1 / 38.4 ms a searched frame (median); `plates_rides` 2 → 1 of 85 uncovered (718 frame 60 covered),
    readable 0 of 32 either way. The fine-tune's negatives were all vehicle crops and the ring's false hits stay:
    dropped.
  - Tried and dropped (2026-12-03, `target/ring-scratch`; tooling kept as `ring-tools.patch`): hard negatives from the
    ring's own hits. The ring over the 22 clips of the three rides that may train, searched as the export does:
    42,224 ring detections ≥ 0.1, 80 % on a spot a vehicle crop finds too. 350 hits no vehicle crop explains (all 192
    tracks `Hide` hid only because of the ring) and 150 empty ring crops, reviewed by the user: 277 no plate, 28 plate
    (the user rejected night lights, boxes beside a plate and plate-like stickers). Fine-tuned from the shipped model
    with 350 hard-negative and 133 empty crops plus 13 positive ×10 (at most 8 crops an object; plates within 30 s of a
    mark kept out), 40 epochs, AP 49.16 (shipped 49.58). It halves the ring's regions on no labelled spot on the
    reviewed views (53 → 27; 29 without the ring), covers 3 more of the samples' 100 labelled plates and more still
    photos, but loses 604/8401 and 722/2829 in `plates_flags`, a test-ride plate (37 → 36 of 41) and a held-out ride
    plate (672/270); blurs on nothing on the reviewed views 14 → 17. A second try (×5, the vehicle crops' candidate
    boxes blurred in the ring crops) was worse in `plates_flags`. The ring with today's model covers 717/2638 but
    loses 604/8401 and 2 test-ride plates, regions on no labelled spot 29 → 53, +5…+7 ms a searched frame (Radeon).
    Guess: `merge` lets a ring box replace the vehicle crop's box on the same plate, which changes `Hide`'s tracks.
    Next: vehicle-crop boxes win the merge (today's model first), then more ring-context positives (the ring hits a
    vehicle crop explains, reviewed). Photos stay without the ring (its false hits are wide, median 87 px).
  - Rechecked (2026-12-03, `target/ring-scratch`, today's model): the ring's lost plates came from `merge`. A ring box
    replaced the vehicle crop's box on the same plate, by a higher score (2026-04-16 `_743` frame 0: its second sure
    detection 27 px instead of 35) or because the vehicle box touched its crop's edge (604 frame 8401, 17 px:
    0.83–0.87 replaced by 0.78–0.81), and the track fell short of `Hide`'s rule; the second test-ride plate (`_739`
    frame 495) was run-to-run noise. With the vehicle crops' boxes merged first and ring boxes only adding spots
    (`ring-tools-merge.patch`): every mark covered (717/2638 and 692/56), test ride 38 of 41 plates as today,
    `plates_rides` 2 of 85 as today, `plates` 61 of 100 uncovered as today. Still dropped: blurs on nothing 14 → 16 on
    the reviewed views and 28 → 31 in `plates_flags` (plates ≥ 30 px kept 203 → 202), regions on no labelled spot
    29 → 53, v606 0.11 → 62.08 deg² (a truck's side lettering), and 3 reviewed plates lost (670/1934, 738/546,
    690/267) because ring-only detections join `Hide`'s tracks and take links from the plate's track. Cost +7.7 and
    +8.2 ms a searched frame on a quiet and a busy ride clip (Radeon). Next: ring-only detections link only into
    tracks of their own, then the false hits, which need the model (the hard-negative fine-tune measured again with
    both fixes: its lost plates may have been the same `merge` loss).
  - Try 4 (2026-12-03, `target/ring-scratch`): the 3 plates the merged-first ring still lost were the ring's own
    detections taking links from plate tracks. With those linked only among themselves (`Hide::ring`, tracks of their
    own; `ring-tools-link.patch`), today's model plus the ring holds today's figures on the reviewed views (blurs on
    nothing 14, unreadable 13, plates 351 of 572, 203 of 216 ≥ 30 px), in `plates_flags` (28 still blurred, 203 kept,
    no mark uncovered), `plates_rides` (2 of 85), `plates` (61 of 100) and on the test ride (38 of 41), and covers
    717/2638 and 692/56. Still dropped: regions on no labelled spot 29 → 46 and v606's no-plate area
    0.11 → 62.08 deg² (the truck's lettering as a ring-only track). The try-1 fine-tune measured with both fixes:
    23 regions on no labelled spot, but its losses (604/8401, 722/2829, a test-ride plate, 672/270) happen without the
    ring too, so it stays shelved. Cost +7.7 / +8.2 ms a searched frame (quiet / busy clip, Radeon). Next: a
    stricter rule for ring-only tracks (their false hits are wide: median 87 px against 48 px for plates).
  - Try 5 (2026-12-04, `target/ring-scratch`, `ring-tools-width.patch`): ring-only detections wider than 4.5°
    dropped, the cap chosen on the stage-1 review alone (rides that may train): it keeps all 11 of the 28 plates `Hide`
    hid and 60 of the 277 no-plates (117 without it); a score ≥ 0.8 would keep 4 plates and 12 no-plates. With today's
    model it holds today's figures everywhere (reviewed views 14 / 13 / 351 of 572 / 203 of 216 ≥ 30 px,
    `plates_flags` 28 / 203 with no mark uncovered, `plates_rides` 2 of 85, `plates` 61 of 100, test ride 38 of 41),
    covers 717/2638, and v606's no-plate area is back to 0.11 deg². Regions on no labelled spot 29 → 35: by eye the
    717/2638 mark, probably a car's plate between the rider's legs (690/3214), and 4 false (a bus bumper's shadow, a
    parked scooter's rack, a wall plaque, a high-vis vest), none separable by width. Cost +7.3 / +7.1 ms a searched
    frame (quiet / busy clip, Radeon). It missed the gate by those 4 false regions; the user: "Ship it. Tiny false
    blurs are ok."
  - Shipped (2026-12-04): video exports (the app's clip and editor-timeline exports, the MCP's) search half the ring on
    every searched frame beside the vehicle crops (`track::plate_ring`, `export::detect`); the ring's boxes count only
    where no vehicle box is, none wider than 4.5°, in tracks of their own (`Hide::ring`). Photos, frame grabs, stills
    and the player's preview (one frame, judged as a photo's) stay without it, so the preview doesn't show what only the
    ring finds (717/2638) though the export blurs it. An 8K MCP export of 717 at 43–46 s blurs the van's plate and the
    7 plates today's search covers at frame 2638 (`worktable:/archive/x5desk/measurements/ring-scratch/e2e`). `track`'s
    plate tests search the ring by
    default (`X5_RING=off` without it; `plate_dump` mines it with `X5_DUMP_RING`).
  - Done: unlevelled exports (stabilisation off or free; 2026-11-23, `target/level-scratch/unlevel`). With
    stabilisation off the rides' horizon tilts by 47–82° (the median of each clip's labelled frames, 61–66° on most;
    the IMU's, and plain on the stitched frames of the sheets), the walks' by 8–12°, and the search there saw vehicles,
    plates and faces on their side. Measured in the frame of such an export (`footage.rs` `X5_STAB=off`: labels and
    regions turned into it, `Clip::out`; the RTX 4090; the search on its own stitch as main did, a scratch patch):
    `plates_rides` 82 of 85 uncovered, 31 of 32 readable (levelled: 3 and 0); `plates` v606 under 10 and 10–20 px 30
    and 22 of 30 and 26, v627 10–20 and 20–40 px 7 and 8 of 9 and 34; faces (`privacy`'s confident faces of the level
    stitch against the regions found on the unlevelled one, turned) v606 54 of 1100, v627 19 of 1149, v635 0 of 112,
    where a second level stitch (the horizon lock's) leaves 19 of 1100 and 4 of 1149 (the two stitches' own floor), and on
    a ride (690's first 30 s, tilted 57°) 1419 of 1595 (the second level stitch's floor there: running at this writing, `unlevel/logs/ctl-faces690.log`), its searched frames
    giving 407 faces against 1178 level. Now every privacy pass searches a stitch levelled by the gyro's gravity
    whatever the export's stabilisation (`ai::level`: the export's own poses when level, else the horizon lock's with
    the export's rolling-shutter term, so that a turn per frame takes the regions into the export's frame:
    `Region::turn`, `Region::up`, which `track::Blur` and the flat `Blur` follow): the Export screen's jobs, editor
    timelines and grabs, the MCP's `export` and `render_still` (`privacy_pass`) and the player's preview
    (`ai::privacy`). After, stabilisation off: `plates_rides` 3 of 85, 0 of 32 readable (672 frame 270, 718 frame 60,
    693 frame 150; C, 32–49 px); `plates` v606 29 and 14 of 30 and 26, v627 7 and 5 of 9 and 34, plates found 247 → 274
    and 250 → 254, regions on no labelled plate 0.00 → 0.11 and 0.21 → 0.19 deg² a labelled frame; faces v606 2 of
    1098, v627 1 of 1149, v635 0 of 111, the ride 0 of 1595 (all now on one stitch, as the levelled test). Levelled
    exports are unchanged: their search frame is theirs, no turn (the levelled reruns of the new test binary on the 4090: `plates_rides` 3 of 85 uncovered, 0 of 32 readable; `plates` and `privacy` pass; ride 690's face control, two level stitches, 1 of 1595); `privacy_parity` (now all three cases levelled)
    gives the old pass's regions bit for bit; the MCP's levelled exports and still (v635 and v606, 360 and flat, faces
    and plates, on the Radeon) are byte-identical to main's binary's. `privacy_level` (app): a free export's regions are
    the horizon lock's pass turned, exactly (v635 tilts 8.8° free). Cost: one horizon-lock path per pass (`level` in
    the debug build: 100 ms on a minute at 60 fps, the export's own poses about as much), the stitch per searched
    frame the same as before; the upright search finds more vehicles and so searches more crops: plate search per
    searched frame on the 4090 v606 55.5 → 59.4 ms, v627 83.8 → 81.3, v635 54.8 → 58.5; the app's passes over four
    ride seconds (8K, faces and plates, Radeon; a fifth, warming up, left out) 138 → 168 ms a searched frame, plate
    detections over all five 102 → 702. Sheets: `unlevel/sheets` (main's and today's app, 8K exports with
    stabilisation off, the labelled plates ringed): every labelled plate on them blurred after and none before; after
    also blurs lettering on the rider's bag and parts of the rider, before blurred large patches of façade and road.
  - Tried and dropped: a crop where a live plate track is predicted (`target/crop-scratch/item2-track3.patch`). It
    closes 692 frame 56's gap, but on the reviewed views it trades 3 flagged blurs for 8 new ones (a parking sign's
    logo, bumper corners, a tail light) at +0.95 crops and +1.5 ms a searched frame, and 717's plate has no
    detection within 15° to follow.
- [x] **Corrupt frames from the hardware decoder.** The footage tests decoded with `ffmpeg -hwaccel vulkan` on the GPU
  the networks run on; while they ran, a run of frames up to the next key frame now and then came back corrupt (half
  the luma pixels off, 17–19 levels on average), differently in each process, and the stitcher's smoothed colour fit
  carried it to the end of the clip. This was the run-to-run "noise" of every unpaired GPU comparison so far; the
  networks and the NMS are bit-exact on the same input, except in the first four clips a process searches, where
  0.4–8 % of the detections differ in the third decimal from run to run (whichever clips come first; no rule outcome
  changed; burn's kernel autotune at start-up is the suspect, unproven). First fix in `crates/track/tests/footage.rs`
  (software decode on Linux; `plate_views` took 1.8× as long; 1fb1159); hardware decode again since, below. The
  app's own export is clean: 12 exports with plates of two clips (722 at
  60 fps, 604 at 30 fps; `Keep::video`, on the Radeon 8060S) gave the same regions and the same video every time, and
  all 9,600 lens frames hashed match ffmpeg's software decode (`target/dec-scratch`, probe hooks in
  `probe-hooks.patch`). `crates/stab/tests/footage.rs` decoded the same way and got the same fix (bc5725e; its four tests pass on
  fresh tracks, 937 s). The cause (2026-11-21, `target/level-scratch/dec`): NVIDIA's Vulkan Video decode on the RTX
  4090 (620.73.04) now and then stops a picture at some CTU, leaves the rest unwritten (zero in our DPB) and still
  signals the decode done; its result status query then never becomes available, while every right picture reports
  complete (68,620 decodes: 133 unavailable, all of them wrong, every wrong stretch starting with one). FFmpeg's own
  Vulkan decode does it too; NVDEC through CUDA on the same card, streams and time never (`-hwaccel cuda`,
  `hevc_cuvid`: 0 of 176 runs). Not crate video's doing: the same with each decode waited for before the next is
  submitted, with the bitstream in device-local or cached memory, with 1, 2 or 4 decoders, under compute or copy
  load; its sync, DPB slots and coinciding copy read against the spec again, no defect. H.265 of 960 × 540 to
  1920 × 1088: 1.3–9 per 1000 pictures at full speed; H.264 1916 × 1076: 0 of 2,400; H.265 3840 × 2160 and the X5's
  3840²: 0 of 2,140. One picture per 20–30 ms: 0 of 4,800 while the card idles (P8, PCIe gen 1, no replays), 6 of
  4,800 with a copy load holding it at P2 and gen 4 (replays). The link test (2026-11-22, `c1`–`c6` logs there): the
  user held the root port above the card at gen 3 from Linux (`setpci` on 00:03.1, until the next reboot). The link
  stayed at gen 3 under load (gen 1 idle, never 4 in 3,344
  samples) and its errors stopped (5 replays in 28 minutes of jobs, no rollover), the failures didn't: FFmpeg's Vulkan
  decode wrong in 9 of 43 runs (0.97 per 1000 pictures; gen 4: 25 of 33, 4.3), ours alone at full speed 0 of 9,600
  (gen 4: 40 of 12,000), ours at one picture per 20 ms beside a CUDA copy loop 90 of 4,800 (gen 4: 8). They follow
  host-to-device traffic beside the decode: with an upload-only loop 184 of 4,800 paced and 63 of 4,800 at full speed,
  with a download-only loop 5 and 17; with the upload loop NVDEC through CUDA 0 of 30 runs, FFmpeg's Vulkan decode 10
  of 30. So a driver fault of its own, which the link's errors at gen 4 helped trigger. Guess: the Vulkan decode gives
  a picture up when something it reads from system memory arrives late. Crate video recovers from it (2026-11-22,
  `r*` logs there): where the decode family reports a result status (NVIDIA's; RADV's doesn't), a checker thread
  per decoder makes a frame ready only once its decode's status is complete, and redoes an unfinished decode and
  those after it in flight before any of them is handed out, recorded anew and reading the bitstream from device
  memory; spare DPB images keep what unchecked decodes read (`Decoder::phys`, also inside H.265's RPS). On the 4090
  at gen 3 beside one or two CUDA upload loops: 56,400 H.265 decodes (960 × 540 to 1920 × 1088, 3–40 Mbit/s, one and
  two decoders, paced and full speed) with 809 unfinished ones redone, the sample clips' lens pairs (3,880 decodes)
  and v635's proxy (2,595, 7 redone): every picture FFmpeg's, none given up. Three flat 1080p exports of v606 under
  the upload loop, each with a redo, are byte-identical to two without load. Ways that didn't work: submitting the
  kept command buffer again broke NVIDIA's decoder for good (every later P picture wrong, IDRs apart); remapped DPB
  slots without the RPS's slot indices remapped too broke H.265; redos reading the bitstream from host memory gave up
  after 3 tries on 284 of 2,542 under the upload loop (IDR pictures mostly, the largest), none since they read from
  device memory (in other time windows: the failure rate under the same load varies a lot from window to window).
  `Decoder::redone` counts the pictures recovered, `Decoder::failed` the decodes given up after 3 and those a checker
  that ended in an error let go (`decode` then returns the error; crate video's `redo_error`); a test hook
  (`Decoder::fake`) marks chosen decodes unfinished or ends the checker (crate video's `redo`: two decoders, a
  restart, parked bodies). Where decode and encode share a queue (not NVIDIA's), decodes are only counted: a redo
  there could deadlock behind an encode batch. Without Resizable BAR the redo buffers' heap is 256 MiB (32 MiB a
  decoder); later decoders redo from host memory (the first redo's log line says which). Healthy path: decode
  throughput the same within noise on both GPUs (crate video's `throughput` on the 4090 122.7 / 123.2 pairs/s, the
  Radeon 85.2 / 85.2; decode alone on the 4090 1916 × 1076 0.146 / 0.149 s per 240 frames with the decoder made each
  pass, v635's lenses 1.456 / 1.457 s); the Radeon's decode commands are the ones before, its output byte-identical
  to FFmpeg's (crate video's tests, 3,206 decodes of the streams above). Left: NVIDIA's side (report drafted).
  The footage tests of crates track and stab decode on their GPU again (2026-11-23, `target/level-scratch/hw`), through
  a decoder whose frames are the software decoder's (their `hwaccel`): ffmpeg's NVDEC (`-hwaccel cuda`) on NVIDIA, its
  Vulkan decode on the device by name elsewhere, software with a note where ffmpeg can't open either. Every frame they
  read (the sample clips at 1920² and 3840², the 41 ride clips `plates_rides` and `plate_views` read, at 3840²: 279,472
  pictures a pass) hashed as the software decode's: on the 4090 in three passes (alone, beside a CUDA upload loop,
  alone), on the Radeon in one; FFmpeg's Vulkan decode on the 4090 beside the upload loop got 15,772 of 66,758 wrong
  (the first 16 of them, each with wrong runs). The suites' figures are the software decode's on both GPUs (stab's
  tracks and CSVs byte-identical). Time (release, s, software → hardware): Radeon track 520 → 270, stab 689 → 645;
  4090 track 568 → 701 and 537 → 590 (run the other way round), stab 805 → 738, `plates_rides` 1026 → 1485. On the
  4090 every decoded frame crosses its x4 link (held at gen 3) down and back up, and NVDEC's throughput there, alone
  on the card, swung between about 250 and 65 pictures a second from clip to clip (2880² clips; guess: the link).
  Whether the 4090's tests keep NVDEC, decode in software again or on the Radeon is a decision. `plates_rides` failed on
  main with either decode, 66 of 85 plates uncovered, 28 of 32 readable: the labels' frame, not the decode
  ("`plates_rides` 66 of 85" below).
- [x] **No export on the RTX 4090.** NVIDIA's driver offers H.264 and H.265 decode only with DPB and output images
  coinciding. Crate video now decodes that way too (`decode::coincide`): a picture decodes into its DPB slot and the
  same decode submit copies it into the ring texture (the decode family needs transfer; NVIDIA's has it), so DPB
  images never leave the decode queue; distinct images stay preferred. NVIDIA's decoder and encoder each have one
  session memory bind (16 / 8 KiB) that allows only a host-cached type: they fall back to any type a bind allows (the
  probe build's `PROBE alloc` lines). Two encoder faults, found by bisecting the encode command (620.73): NVIDIA
  rejects a rate control layer without the codec's layer struct, which the spec makes optional (`vkEndCommandBuffer`
  returns `ERROR_INVALID_VIDEO_STD_PARAMETERS` for the control command; FFmpeg chains it), so `Encoder::encode` chains
  an empty one (no QP limits); and it writes the encode feedback as 32 bits even when asked for 64 (raw
  `[0x76_0000_0000, 0, 1]` where RADV writes `[0, 0x55, 1]`), so `packet` reads 32-bit results. RAFT's panic on the
  4090 ("Shared memory budget exceeded: 90112 bytes, 49152 allowed") was the Radeon's autotune picks: cubecl 0.11
  files them under the device's index in the process, the same on both GPUs, so a shared cache dir ran the Radeon's
  `simple_sync_cmma` for RAFT's f16 convolutions on the 4090 (a still failed on a copy of that cache and rendered on a
  fresh one); `stitch::cache` keeps burn's slots per GPU model (`<base>/<vendor>-<device>/<n>`; old `<base>/<n>`
  slots stay on disk unused, one tuning per GPU). The Radeon is unchanged: v635's exports (flat H.264, pano4k with
  RAFT, pano4k 10-bit) and stills byte-identical to main with the wip commit (its per-GPU slot seeded with the old
  picks), the same speed (81.9 fps), crate video's encode figures identical, its tests as before (known: `cbr`,
  `h265_lens0`, export `segments`). On the RTX 4090 (NVIDIA 620.73.04, kernel 7.3.5; `target/nv-scratch/nvq3.sh`,
  `nvwide.sh`, `summary3.sh`): the self-test passes with the pixel check and all three encoders; all 21,060 lens
  frames of v606, v627, v635 equal FFmpeg's, idle and under RAFT; exports and stills run (pano4k with RAFT 12.7 fps,
  flat 1280 × 720 H.264 109 fps) and match the Radeon's (PSNR mean / min: flat 50.2 / 42.2 dB, 10-bit pano
  42.4 / 39.5, RAFT pano 41.4 / 34.8, stills 53.8 and 45.0); crates stitch, effects, export, live and the app (the
  player's seam and stabiliser tests, the live outputs' OBS, PipeWire and RTMP tests, the MCP tests) pass but for
  the points below. The app takes the 4090 whenever Vulkan sees it and its device opens, else the Radeon
  (`video::Gpu::first`, 2026-11-29; an MCP host also when the 4090 fails its self-test with an error); `--gpu` or
  `VK_ICD_FILENAMES` pins one card. Quality level, measured per level on both GPUs (`target/nv-scratch/level`,
  ARCHITECTURE.md's encoder notes): NVIDIA's 0 already matches RADV's 0; NVIDIA's default is now H.264 2 and H.265 3
  (`encode`'s `NV`: +0.05 to 0.25 dB for 0.55 to 0.7 of the encoder's speed, the 4090's exports render as fast).
  Export's `queue` passes the common 36 dB there again (frame 7 of a 0.5 s 854 × 480 H.264 export at CBR 20 Mbit/s:
  36.89 dB in 4 runs, 56 kB, the Radeon 38.98 dB, 81 kB; at level 0 35.4 dB, 43 kB: NVIDIA's CBR pays back the IDR over
  the frames after it). The app's `timeline_faces` takes NVIDIA's own bound, under 0.4 there, 0.1 elsewhere (blurred
  against sharp away from the faces at QP 18: 0.290 at level 2 in 3 runs, 0.248 at 0, the Radeon 0.014; the frames
  before the encoder are the same there on both, and the difference shrinks with the QP, 0.184 at 10, 0.062 at 1). Left:
  - This card's Vulkan decode now and then stops a picture partway and signals it done (FFmpeg's Vulkan decode too,
    NVDEC through CUDA never). Crate video redoes such a decode before its frame or any that references it is handed
    out ("Corrupt frames from the hardware decoder": no wrong picture in 62,875 decodes under an upload loop, 816
    redone); one still unfinished after 3 redos counts in `Decoder::failed`. Crate track's and stab's footage tests
    decode there through ffmpeg's NVDEC (CUDA), never its Vulkan decode. The driver's fault, not the link's: held
    at gen 3 the OcuLink link (x4; at gen 4 under load 5–45 replay rollovers a second, and one 256 MiB upload wrong in
    7,968 words of about 900 GiB checked each way) shows no errors and no wrong word in about 670 GiB up and 590 GiB
    down, and the decode still fails, most beside host-to-device traffic. Report for NVIDIA drafted, not sent
    (`target/level-scratch/dec/nvidia-report.txt`; FFmpeg-only `repro.sh`). Unmeasured at gen 4 (the user's cap held
    through every run); whether the app takes the 4090 for decoding again is a decision.
  - Mesa 26.3.1 writes corrupt H.265 at quality level 3 under constant QP too (PSNR 7 to 15 dB in the level sweep);
    `Encoder::levels` still allows it there, nothing asks for it.
  - DMA-BUF: NV12 in NVIDIA's tallest block-linear modifier (`0x300000000606015`) at 1920 × 1080 doesn't survive a
    re-import (crate live's `tiled`: 65 chroma samples wrong in rows 518–539; the export's chroma plane is 640 rows,
    5 blocks of 128, not of the modifier's 256: guess, the driver shrinks that plane's blocks). The driver's own pick
    at that size (`…14`) round-trips, and the outputs fixate the driver's pick among what a consumer takes.
  - Unchecked: a window on the 4090 (the display is on the Radeon), other NVIDIA generations and drivers, Intel (its
    video family may lack transfer: then refused, the copy would have to move to another queue).
- [x] **Blur for the MCP server's agents.** e3e1dfe brought onto main:
  `render_still` and `export` take `blur`, run the Export screen's pass (`export::privacy_pass`: main's `PMIN` 0.1 and
  `Hide::plates`) from `Job::pre` on their lanes, and say what it found. On the Radeon (`x5_blur`, 3 s spans) it
  searches 5.1 frames/s on v635 and 4.1 on v606 (the YOLOv9-t detector: 5.9 / 4.6), 2–2.5 times the span; the host
  peaks at 356 MiB RSS, 1.4 GiB VRAM. A pass over one frame (a frame grab, a still) judges its plates as a photo's
  (`plates_still`): `Hide::plates` never hides a plate seen once, so until then a grab blurred no plate.
  `export::tests::plates` asked for a region on v606's Mercedes, which the detector finds at 0.75 but 20 px wide, under
  the photo rule; it now asserts none. Left: no sample clip holds a plate a still blurs, so that side is untested;
  the clips hold almost no plate an export hides either (a pass over all of v635: 5 detections, none hidden), so
  `privacy_parity` compares plate detections only; the M4 figures (1.6 times the span, 160 MB freed by the trim)
  predate our detector.
- [ ] **The window test fails when other programs hold the CPU.** On 2026-12-26 (42d2f67, COSMIC through XWayland,
  Radeon 8060S, other projects' builds, load 56–82) 63 of the 71 cases passed. `encoding` (5 of 6 runs), `quitexp`
  (4 of 4), `quitshot` (3 of 3), `quitcl` and `quitrtmp` never said "exportfile: the exports wait for" within 60 s;
  `lease`, `popup` and `menuextras` (its window drew 1 frame in some 10 s) failed once each. With nothing changed but
  the test's scope at `systemd-run -p CPUWeight=10000`, all but `quitcl` passed on the first try, `encoding`,
  `quitexp` and `quitshot` at load 53–65. Left: `quitcl` then failed twice because its 60 s export was done in 28 s,
  before the window was ready (it passed at load 16); a longer clip would fix it.
  Probably the same cause: `encoding` failed for a while on 2026-12-20. Four of four runs between 07:55
  and 08:01 never said "exportfile: the exports wait for" within 60 s (the window kept drawing at 60 fps; the Viewer
  never counted as idle); from 08:20 on the same code passed 11 of 11 and a build of 2026-12-16 01:31 5 of 5. In the
  failed runs the window's GPU check took 0.9–1.0 s against 0.16–0.21 s in cold runs by hand, so GPU or host were slow
  just then (a guess). The whole window test passed after that (53 cases, 514 s), and again on 2026-12-21 (fbac1d2,
  545 s). By hand the line comes 12–16 s after a cold start (debug and release), 2.6 s warm. If it comes back:
  `target/window-scratch/why-instrument.patch` prints what the Viewer waits for.
- [ ] **Tests that fail on main.** Fixed 2026-12-16: the app's `live::follow::tests::pick` ("the view 7.9° off the
  subject (0.0° in the window)", full suites under load 12-04, 12-06) took the view's window as the last 23 samples,
  but missing and lost samples weigh nothing in the smoothing and repeat the tracker's last box: with the models held
  elsewhere for over 3 σ right after the last sample with weight and the subject then lost for 22 steps, the view
  stays where the smoothing had it (behind a subject crossing at some 60°/s) while the last 23 samples give a 0° cone.
  The window now ends at the last sample with weight. With a test-only thread holding the models 1.5 s of every 2 s
  and 40 CPU burners it failed 1 of 15 with that very message, 0 of 15 after. `export::agent::tests::kid_crash`
  (once in a full suite 2026-12-13, the SIGABRT child's adapter unnamed; not reproduced since): the host took the
  self-test child's stdout at the pipe's end, waiting up to 2 s after the child's own, and a child another thread is
  starting holds a copy of the write end from its fork to its exec. With the test's body looped in 8 GB processes
  beside 8 threads starting children (3 at once, 40 burners) that end came up to 1.31 s late (1,225 times over
  20 ms), never 2 s; 300 runs alone and 100 with the other kid tests passed. Since 2026-12-16 the host takes the
  child's lines as they come and stops 2 s after its end, whatever holds the pipe (`export::agent::child`). Seen once
  on 2026-12-13 and passing on the next run: the window test's `quitcl` (the
  agent's export done at 85.7 fps before the check that it still runs). Fixed: `live::tests::header` failed within 12.5
  min of boot: its `t0` was `mono() - 754 s`, which underflows before then (CLOCK_MONOTONIC counts from boot); it is
  754.5 s ahead now, the header reading the distance (`abs_diff`), and passed at 11 min of uptime. The fake GPU
  check's "Text file busy" (`kid_every`, a script still open for writing in a process another test thread forked) is
  fixed in the test helper (it runs the script until it no longer fails so; 100 of 100). Fixed: the app's MCP test
  `x5_samples` asked for 10–40 s, written against a
  62.9 s clip (its proof run of 11-07 had no v635 and took the first `.insv`, v603); v635 is 5.84 s and the server
  refuses a range past the end by design, so the export cut short by stdin's end now takes the whole clip.
  `live::tests::rtmp` and `rtmp_backlog` named their file by the frame rate alone; now by both of `stream`'s
  parameters (`live-rtmp<fps>-<back>.flv`). Still failing, from the Radeon's CBR rather than our code: crate video's
  `cbr` (H.264 +9.2 %, H.265 +13.2 % at a 1000 ms buffer, 2 % allowed) and `h265_lens0` (+10.8 % against 10 %, and
  its first IDR at 32.8 dB against 33), crate export's `segments` (its first IDR at 32.6 dB against 35). Between 10-27
  and 11-03 the encoder's rate control changed: for the same pictures from a 250 ms buffer on, the stream's first IDR
  comes out smaller (`segments`: 1080 → 732 kB, 38.5 → 32.6 dB, the JPEG grab beside it byte-identical) and the
  P-frames run over their share and never pay it back; 100 ms streams and VBR stay byte-identical. The code of 10-27
  (0c67ef9) and of the first commit (495bbc4) write today's bytes; Mesa 26.2.6 lists no RADV encode change and 26.3.1
  (today) changes none of these bytes; the system update of 11-03 10:55 brought linux-firmware 20261019 (the VCN
  firmware runs the rate control) and OBS 33: the firmware is the likeliest cause, unconfirmed. App exports (CBR,
  1000 ms) come out about 9 % over the rate asked, their first IDR worse. Left failing for now (the user,
  2026-11-29; the other choices were a report upstream or a per-vendor tolerance). Kernel 7.3.5 (the reboot of
  11-21, Mesa 26.3.1, the same firmware) changes nothing: `cbr` +9.2 % (H.264, 1000 ms), `h265_lens0` +10.8 %,
  `segments` 32.59 dB. Fixed since, in crates obs and
  media: obs's `tests::layout` wanted our declared libobs API (32.2.2) equal to the installed one (33.0.1 since
  11-03), but libobs refuses only a module whose major.minor is newer than its own (`obs_open_module`, 32.0.0 to
  33.0.1); the test now checks that, and the plugin keeps declaring 32.2 (libobs 33.0.1 loads it, refuses a module
  declaring 33.1; declaring 33 would shut out OBS 32). `remux_edit_lists`: the remux applied only the start of the
  source's edit, and FFmpeg 9.1 cuts the AAC remainder with the edit's end alone (9.0.2 also shortened the last
  frame), so the remux played 820 samples more; `Track::end` gives the edit's end and the remux ends the track there.
  The export copies the X5's two-channel audio, which has no edit list, and ends it with the video (360° audio is mixed
  since S4). `music::tests::formats`: 9.1's
  `dash.m4a` states its remainder only in `sidx` and the MPD; FFmpeg and mpv play those 820 samples too, as our
  reader does, so the test expects the file's samples. `encodes_v635_like_ffmpeg` and `rates_across_samples` held
  our AAC encoder to the installed FFmpeg's (9.1's gained 3–12 dB SNR); now to our own figures of October, judged
  then against FFmpeg 9.0.2, less 1 dB, with FFmpeg's printed beside them; ours unchanged.
  Fixed 2026-12-01 (`flakes`): `capture::tests::replay_path`'s packets "lost on the link" were the camera worker
  dropping live-preview packets while the Feed's 64-packet queue was full; it filled because each picture's decode
  waited 200 ms or more (the decode thread's cap) on the video engine, which about a dozen footage tests share at the
  suite's start (VCN 94–99 % busy; decode p99 200 ms in all 13 failures seen, 5 ms when passing; one export beside it
  leaves it at 304/304). The real-time tests now take the engine alone (`gpu::Engine::alone`: `replay_path`,
  `replay_output`) and the footage tests keep it busy (`Engine::busy`: ai's and export's `gpu()`, `player::verify`'s
  rig, the clip, movie, player and editor footage tests); the two run after `stab_v606`, about 21 s at the suite's end.
  `live::tests::rtmp_reconnect` forked its second ffmpeg listener after the first died; forking the suite's test process
  took 35–826 ms (1 ms in a small process), sometimes too late for the publisher's retry 1 s later (reconnects 2, "never
  live again"; reproduced with a 1.2 s stand-in delay); `listen` now forks before the first listener goes and execs
  ffmpeg after, listening 42 ms later. Three full suites with `X5_LIVE` and `X5_CONF` passed in a row (1526, 1525, 1527
  s), plus `--test mcp`. Left: "reconnects == 1 failing with 2" not reproduced; a new footage test must take
  `Engine::busy`, or the real-time tests share the engine with it again.
- [x] **Live preview after dropped packets** (2026-12-02, `target/drop-scratch`). Confirmed on pictures: the decoder
  took the pictures after a mid-GOP drop without an error and filled the missing references with stale pictures, so the
  preview and the live outputs showed broken pictures until the next IDR (5 packets dropped: 26 dB against the decode
  without them, content missing; 1 in 4 kept, as under load: blocky noise down to 23 dB; the replay path with the decode
  slowed: coloured blocky noise). Fixed in the Feed: the camera worker counts a loss before it sends a later packet
  (`Tap::lost`, shared with the Feed); after a loss the decode thread drops the queued video and the rest of the GOP and
  restarts at the first IDR framed after the loss was seen (`feed::Gate`), holding its last good picture; the statistics
  say how many it skipped ("N lost on the link (M more skipped to the next IDR)"), and losses on the link no longer
  count as camera gaps. The backlog goes, not the newest packets: with the decode slowed to 150 ms a picture, pictures
  up to 3.2 s old (3.3–4.0 s under the suite's load) became at most 1.7 s (the channel's 64 packets), with ≤ 1 s held.
  No request to the camera; Webcam Mode's JPEGs need nothing. Left: the channel's size still sets the worst latency
  before a loss; a lost IMU packet also closes the gate; the real X5's USB timing not tried.
- [x] **`plates_rides` 66 of 85: the labels' frame, not the blur** (2026-11-23, `target/level-scratch/plates`). The
  labelled plates (`rides_plates.txt` of 11-09, `v606` / `v627` / `v635_plates.txt` of 11-07) are directions in the
  equirect as stitched then, with stab's direction-locked poses. 8868548 (stab's gravity filter on a vibrating mount)
  levels the rides anew and so heads them anew (the lock keeps the first frame's heading), and the tests compared
  today's regions with the old directions: at the 85 labelled frames the equirect turned by 0.07–11.9° (median 2.3°);
  the 66 left uncovered moved by a median 1.16 of their width, the 19 still covered by 0.21 (at most 0.44). The blur
  moves with the picture (the privacy pass searches the equirect stitched with the export's own poses), so exports
  were never short of it. The poses at all labelled frames (`pq.rs` there) are the same at 0018c58 and 344ecfa, and at
  8868548 and main: no other commit moves them. `plates_rides` alone on the 4090: 0018c58 2 of 85 (1164 s, software
  decode), 344ecfa (8868548's parent) 2 of 85, 8868548 66 of 85, 28 of 32 readable (the same 66 as main), main 66 of
  85 (1084 s; the Radeon the same, 861 s). Fixed in the tests (`footage.rs` `plate`): a labelled plate's line ends in
  the pose its equirect was stitched with (`Pose::q`, x y z w), which takes it into the body, and that frame's pose
  today takes it back, so stab may change again. **The fixtures need those poses:** `target/level-scratch/plates/fx`
  holds `rides_plates.txt` and `v6*_plates.txt` with 0018c58's poses appended, labels unchanged (`py/withpose.py`), to
  copy into `eval-fx`; the old files now fail with "a labelled plate without its pose". With them on main:
  `plates_rides` 3 of 85, 0 of 32 readable (Radeon, 672 s; the 4090 the same three, in its footage suite: 11 passed,
  2778 s): the two of before (718 frame 60, 693 frame 150, 32 and 49 px, bars) and 673 frame 2310 (30 px, a bar, on
  the held-out night ride). That one is covered at 344ecfa and not at 8868548 or main with the poses applied (that
  clip alone, Radeon): turned by 10.1° there, the picture still gives detections on nearly every searched frame
  (0.1–0.74), but two sure ones (≥ 0.5, 30 px) instead of four, and the regions no longer cover it at frame 2310
  (guess: `Hide`'s span for it ends short). `plates` (all under 30 px; on the Radeon 344ecfa / 8868548 / main with the
  poses): v606 uncovered under 10 and 10–20 px 30 and 13 / 30 and 24 / 29 and 14 of 30 and 26, regions on no
  labelled plate 0.17 / 0.43 / 0.11 deg² a labelled frame; v627 10–20 and 20–40 px 7 and 5 / 8 and 5 / 8 and 5 of 9
  and 34, 0.19 / 0.10 / 0.10; plates found v606 315 / 270 / 270, v627 270 / 258 / 258, so the levelling changes what
  the search finds there too (the 4090, 344ecfa / main with the poses: v606 10–20 px 14 / 18 of 26, 0.12 / 0.11 deg²,
  313 / 283 found; v627 7 / 8 of 9, 0.19 / 0.10, 273 / 258). `plates_flags` 38 of 741 still blurred, 205 of 216 kept,
  no mark uncovered, as recorded (its detections and labels were dumped in one frame; a fresh `flags_dets.txt` would
  need the old poses too). The still checks (`score_stills.py`, Python on the ONNX files) run none of this code, and
  no plate model or plate code changed since 0018c58: not rerun. New labels carry their pose too (2026-11-23):
  `plate_dump` writes each crop's equirect pose into `crops.jsonl` (`q`, `Pose::q` x y z w) and plates-train's
  `make_large_fx.py` appends it to the fixture line (the original kept as `make_large_fx.py.orig`); a dry run on 669
  frame 1200 (`target/level-scratch/unlevel/dry`) made a line `plate` reads, its plate in the body 0.022° from the
  fixture's own label of it (labelled under 0018c58's poses), covered by `plates_rides`.
- [x] **Wrap up** (2026-12-01, `target/platewrap-scratch`). `plates_flags`, `plates_rides`, `plates` and the still
  checks; `cargo fmt`; models/README (sha256, data, results), the About page and `PLAN.md`; commit, merge and push on
  the user's word ("review and finish them"). The five files plates-wt held uncommitted since 11-20 were
  `target/crop-scratch/ring.patch` byte for byte: its TODO.md half is on main since f1b8fce (the unlevelled note's
  fix since f4a07af), its code is the dropped ring search (rechecked above), so nothing was ported. Checks on main
  4a96261 (Radeon) against the last recorded (11-29 with `FINER`, Radeon): `plates_flags` 28 / 28 of 741 still
  blurred, 203 / 203 of 216 kept, 0 / 0 marks uncovered; `plates_rides` 2 / 2 of 85 uncovered (718 frame 60, 693
  frame 150), 0 / 0 of 32 readable; `plates` 61 / 61 of 100 uncovered, regions on no labelled plate v635 / v606 / v627
  0 / 0.11 / 0.20 deg² a labelled frame both (the three in one process 1,454 s; before 916 s and 551 s apart). Nothing
  moved: crates track, stitch and stab are as then but for the old model's removal (1019a53). The still checks (the
  shipped file on the stored vehicle crops, onnxruntime): every box the same as the fine-tune's. `vs_onnxruntime`
  passes; `cargo fmt` clean. models/README: its opening still called the plate detector the GPL-trained YOLOv9-t and
  quoted that model's onnxruntime differences (stale since 1e566ae), now today's; today's figures beside the
  fine-tune's; sha256 and training data were current. The About page's row stands (its data list covers the detection
  review: own footage, judged by eye). plates-train's `PLAN.md` caught up from 11-13. Commit, merge and push: the
  lead's.
- [x] **Remove the old yolo-v9 plate model files** (the user, 2026-11-29). `yolo-v9-t-256-license-plates.onnx` and
  `LICENSE-yolov9-plates` are out of the tree, in git history up to ce2edd8; plates-train's `scripts/score_tiles.py`
  reads its copy in `target/plates-wt`.

## UI redesign

- [x] **Build the redesign** (mockup of 2026-11-07, the "X5Desk Redesign" design canvas). Nine tabs become places
  in a slim icon rail: Library (files and the camera's album in one browser), Viewer (one side panel), Export as a sheet
  over it, Edit (inspector tabs; the Effects screen in one), Camera with Capture, Stream (a card per output); the
  "Darkroom" look (graphite, one amber accent, Inter and JetBrains Mono); the X5's lens presets (Tiny Planet, MegaView,
  Linear, Narrow) with Dewarp; following a person on Stream. Built so far: the look and the rail, the Library, the
  Viewer, the Export sheet with Activity's exports, Edit, Camera with Capture, Stream, Activity, Settings, the picture
  search, Help. Order:
  1. the mockup brought up to date (2026-11-29): Activity, Settings, Help (About and a Viewer how-to page), Library's
     picture search and Edit's Audio tab drawn; highlight-mark ticks, AEB groups, the wind filter and the GPU fallback
     added. The user's decisions on it (2026-11-29): MegaView gets a name of our own (Linear, Narrow, Tiny Planet and
     Dewarp stay); agents' jobs show in Activity and can be cancelled from the window (it reads the MCP host's state);
     highlight marks are white (the app's yellow changes); picture search also covers photos and the camera's album
     (the camera's by their thumbnails); a GPU picker in Settings › Graphics (automatic, or one GPU, applied at the
     next start; `--gpu` overrides it); Help regrouped by the new places. The tracking states in three looks instead
     of five colours (the user, 2026-11-30; built in the Viewer stage, on the timeline's band and the viewer's box):
     followed (tracked, checked, found again) light grey and solid, kept darker than the white marks; unsure (missing)
     dimmer and dashed; lost red, the one to act on (draw a new box); the finer state in a tooltip; amber stays the
     selection's. Not drawn yet: Edit's Effects tab, the tracking states, the other help pages (built in HelpViewer's
     form);
  2. built in egui (the user, 2026-11-29), in stages, one agent at a time, each reviewed on screenshots: the look and
     the rail; Library and Viewer (lens presets, Dewarp) with the Export sheet; Edit; Camera with Capture; Stream. The
     look and the rail: done 2026-11-29 (`theme.rs`; Inter 4.001 and JetBrains Mono 2.304 bundled, 1.13 MiB; the rail
     with the camera chip; today's screens behind it until their stages: Edit = Editor | Effects, Camera = Camera |
     Capture, Stream = Live, Activity = Export, its queue being today's only activity). Left for the screens' stages:
     one amber button per view, switches in place of checkboxes, the 30 px controls crowding a small window, the music
     lane and speed curve, the album tile's star and tick, Activity's downloads and agent jobs. The Library: done
     2026-11-30 (`library/browse.rs`): one browser of the X5Desk folder, Exports, Recent, the camera's album (all, Not
     downloaded) and a mounted card, by day, with the album's filters and sorts, today's picture search and tags,
     details and actions on the right (one amber button: Open, or Download / Import); Open shows the item in place of
     the browser with "‹ Library" to go back, as the Viewer will have it; the Camera screen's Album pane went. Left:
     thumbnails of plain exports (nothing decodes them without the GPU player); a camera video's size is shown from its
     lens's square (3840² as 8K 360), unchecked against the real X5's listing; the picture search over photos and the
     album (LibrarySearch). The Viewer: done 2026-11-30 (`viewer.rs`, the player, photo and plain-video viewers): the
     bar (‹ Library, name, date, length, picture; Grab still, the frame as shown; Add to edit; Export… to today's Export
     screen), chips for the lens, seam, stabilisation and proxy, yaw / pitch, Dewarp on the picture; the seek bar with
     white highlight marks and the tracking band in its three looks; frame step, timecodes, Loop, volume, a ⋯ menu
     (proxy, flow seams while playing, statistics), full screen; one side panel: View, Stabilise, Follow a subject,
     Privacy, Auto edit. Lens presets on edit's projection axis, our values: Tiny Planet stereographic 280° looking
     down; Wide general perspective d 0.5 at 150°, with Dewarp Panini 1; Linear d 0.25 at 100°, with Dewarp rectilinear
     (the default, the old view); Narrow rectilinear 70°; the whole sphere; a flat export gets the same projection.
     Agents get the presets too (2026-12-01): `view.lens` (tiny_planet, wide, linear, narrow) with `dewarp` (default
     true), in the catalog's `lenses`; a preset's still is the Viewer's grab of it byte for byte (`agent_lens_parity`).
     Left: a box can be drawn only in Narrow or Linear with Dewarp (the tracker's subject comes from a rectilinear
     camera). The Export sheet and Activity's exports: done 2026-11-30 (`export/sheet.rs`, `export/activity.rs`): every
     Export… (Viewer, Library, editor, Effects) opens the sheet over its screen: preset cards with size and rate, the
     default marked; Custom… (output, size, codec, 10-bit, bitrate or QP, frame rate); range; look with intensity and
     adjustments; processing (seams, colour matching, stabilisation, face and plate blur); audio; Still of this frame
     (Grab still's JPEG quality and noise reduction, Grab 360 / view); save as (name, folder); the estimate (the size at
     a constant bitrate over the length, audio left out; the disk's free space; a time only after a like export this
     session). Export queues the job and closes the sheet; Grab still grabs at once and stays in the Viewer. Activity
     lists the exports running, waiting and finished (progress, frames/s, time left; Cancel, Retry, Remove, Show in
     folder, Open; Clear finished); the Export screen went. Cancel kept what was changed, as the screen did (until the
     decisions below). Left: Activity's downloads and agents' jobs, its kind filter and disk bar; a timeline's codec
     limits are checked only as it queues; in a low window at zoom 1 the sheet's body is about a row tall; Change…, Show
     in folder, Open, Clear finished and Escape not tried in a real window. Edit: done 2026-11-30 (`editor.rs`,
     `lab.rs`): the bar (the project's name with its menu: New, Open, Save, Save as; undo / redo; Flat | 360; the preset
     the viewer frames for, with the RAFT seam; Export… to the sheet); Media (the timeline's and the Library's
     recordings with the camera's thumbnail and length; Auto edit music); the viewer's timecode, a chip per tab and the
     transport (±1 s; volume on the Audio tab); the timeline (V1 names, white marks, amber keys, the tracking band; A1
     waveforms, read from the AAC track on a thread; the Music lane; a clip's menu: move, split, duplicate, delete;
     shorter rows under 600 points of window height); one inspector: Clip (in, out, speed and ramps, freeze, reverse,
     duplicate, delete), Reframe (the Viewer's lens presets and Dewarp on the keys' views, per key as before; yaw,
     pitch, roll, zoom; keys; easing; Follow a subject; auto framing; under them keys on clip or timeline, the whole
     sphere, camera movements, the edit's stabilisation), Colour, Audio (the clip's volume and points; the edit's music,
     gain, duck; wind filter and denoise), Effects (the effects on the selected clip's recording, its source span the
     range until changed, the editor's or else the Viewer's finished runs of it; Preview, shown large on a click;
     Export… to the sheet; Add to timeline, Replace the clip; Overlays). The Effects screen and Edit's switch went; an
     effect now needs its recording on the timeline. Left: dropping files and music, double-click, the menus, the large
     preview, Replace the clip and Add to timeline not tried in a real window; the `lab=…,box=…` flow, playback with the
     new transport, `tlexport=` and `xsheet` over the editor not run; at zoom 1 in a 948 × 463 window the picture is
     about 140 points tall; In / Out text centred (egui's field). The user's decisions of 2026-11-30: done the same day
     (`ui-polish`). The Export sheet's Cancel, ✕ and Escape put every setting back as it was when it opened
     (`Sheet::was`: the settings, the kept settings with the default preset rule, the range, the folder; a folder
     dialog's late answer dropped; opening another sheet counts as Cancel); only Export keeps them, and the settings
     file is written once no sheet is open; the backdrop never closed the sheet. Grab still confirms over the Viewer
     once the JPEG is written (`viewer::toast`: its name and Show in folder, or the failure in the danger colour; 4 s, 7
     s for a failure, longer while hovered). The estimate includes the audio as written: the source's AAC rate when
     copied (`sheet::aac`; v606 about 189 kbit/s), `ABR` (192 kbit/s) when the wind filter or denoise mix it, a
     timeline's soundtrack (`sheet::soundtrack`, through `export::plain`); a real 1080p export came out about 9 % over
     its video bitrate on a 5.8 s clip (encoder and container, not the audio). Shift+← / → move the editor's playhead a
     second. US English in what people read: the app's strings, help, README, the MCP server's descriptions
     (`help::tests::us_spelling`); identifiers, hook tokens, settings keys, project and MCP field names and values
     unchanged. Left: MCP errors naming `stabilisation`, the catalog's "Licence plates" (an input value); the Camera
     stage then wrote its own text in US English (`us_spelling` covers it); Show in folder, Escape and Close not tried
     in a real window.
     Camera with Capture: done 2026-11-30 (`camera.rs`, `capture.rs`, `bt.rs`): one screen. The header (model and state,
     Recording with its time; link · firmware · clock; battery, card space with its bar, the time or photos left; Live
     preview | Webcam Mode, ⓘ for the details, Disconnect); the picture with the Live chip, size and rate, the level
     line, the Viewer's lens presets, Whole sphere, Dewarp, Level: on, Smooth: on (the camera's pace), ⋯ (statistics,
     stop); one panel: MODE as cards of the camera's `/CONF` modes in Photo, Video and Live groups (a list under 600
     points of window height), the shutter (Space bar, what fits, the running time, Highlight in modes that take marks,
     the self-timer), SETTINGS in the design's rows with More settings of this mode (the `/CONF` keys the app cannot set
     read-only there), "untested" in place of ⚠; the ⓘ face: model, firmware, serial, clock and Sync time, the capture
     state, the camera's Wi-Fi, Format SD card; not connected: what is happening, the last error, Connect or Cancel, the
     ways to connect, with USB, Bluetooth and Wi-Fi in the panel (the old Wireless pane). The Camera | Capture switch
     went; Downloads sit behind Activity's Exports | Downloads switch until its stage. The simulated camera remembers a
     mode switch and a capture's start and stop (`replay.rs`). Open for the user: 14 mode cards push the shutter below
     the fold in a 948 × 463 window; Exposure lists the X5's six programs, not Auto | Manual (AUTO against FULL_AUTO
     unknown); ISO and shutter are lists, the X5 reports no auto value; AdaptiveTone under More settings. Left: mode
     switches, Space, ⋯, Connect, Sync time, Format, Highlight and the Bluetooth actions not tried in a real window or
     on the real X5; the simulated camera's photo modes report no resolution ("?").
     The user's answers on the Camera stage (2026-11-30): done the same day (`ui-camera2`). The mode cards: at most two
     rows (the design's Video, PureVideo, Photo and Timelapse, then the camera's next in its order; the current mode in
     the last place when not among them; the rest under More modes, `capture::pick`, `fits`), one row when the shutter,
     the mode's main settings and its More settings line would not fit without scrolling; under 600 points the list
     only. AdaptiveTone is a main row (Video's More settings: 3). Exposure, ISO and shutter stay lists. The Export
     sheet's footer says how much of the size is audio (`sheet::size_text`); Shift+← / → move a second in the Viewer's
     player too (`player::hop`). Localization (UK and US English, a Language choice) went to its own branch. Left: the
     cards and More modes not clicked in a real window; no real window taller than 463 points tried;
     `live::tests::rtmp_reconnect` failed in two of five full runs today and passed alone, with the live, capture and
     replay tests, and beside heavy exports (nothing of the Camera stage shares a port, thread or the GPU with it;
     guess: the second ffmpeg or the encoder slow under the suite's load).
     Localization (the user, 2026-11-30: "Split the localization between UK English and US English. We need localization
     for other languages anyways."): done the same day (`l10n`). Our own layer, `l10n.rs`, no dependency: US English
     stays the source text and the key; `t`, `tr!` (named placeholders filled after the lookup, so a language may
     reorder them), `trn!` (singular and plural) and `tx` (the camera worker's notes, matched against the catalog's
     templates) look it up in the active locale's catalog, `locales/<tag>.txt` compiled in (`<` source, `>` text). The
     Darkroom parts look their own labels up. en-GB holds the 63 texts whose British spelling differs (colour, centre,
     grey, licence, analyse, favourite, stabilise, minimise, authorise, cancelled); US text says canceled, the MCP job
     state stays `cancelled`. The locale follows the system (gettext's variables on Linux, the preferred languages on
     macOS, the user locale on Windows; British spelling for the regions in `l10n::GB`, not Canada); Settings › General
     › Language picks System, English (US) or English (UK), saved as `lang=`, applied at once; a hook run takes `lang=`
     or en-US, never the system's. A language is one catalog and one line of `l10n::LOCALES`. The cam worker's notes are
     US English and the MCP server's parse follows. `l10n::tests::gb` replaces `us_spelling`: every US form has its
     en-GB entry, no stale entry, placeholders match. Not localized: the MCP server, README, log lines, playback
     statistics, parser errors, other crates' error text inside messages, the CLIP prompts. Left: macOS and Windows
     detection only type-checked; context (msgctxt) and three-form plurals not built; text made once (errors, notes, job
     subtitles) keeps its language until made again; decimal points; the agents' engine's "stabilisation" errors and
     "Licence
     plates" catalog name.
     Stream: done 2026-11-30 (`live.rs`): the header (Not live · n outputs ready, or Live for t · the outputs running;
     one amber Go live that starts the outputs switched on, and Stop); Source as three cards (Player, Camera live
     preview with its size and rate, Webcam Mode), each saying when it can't be used and where to start it; the preview
     as sent (RTMP's picture while it is on, else the 1920 × 1080 view) with its size and rate, the Viewer's lens
     presets and Dewarp on the source's own view, play / pause for the player, ⋯ Statistics; Follow a person on the
     Player (the Viewer's tracking: pick on the paused preview, Pick someone else, the follow switch, the box in its
     state's look, `player::hand`, `boxes`, `hint` shared with the Viewer); the audio line; Outputs as cards with
     switches and states (RTMP with a switch of its own, `rtmp=` in the live settings; OBS source; PipeWire camera). OBS
     and the PipeWire camera now run only while live (before: whenever checked; the user kept it, 2026-11-30). Live
     following on the camera preview and Webcam Mode: measured here first, then built 2026-12-01 (below). Left: nothing
     tried by hand in a real window; at zoom 1 in 948 × 463 the source column scrolls; the Lost / Missing looks on
     Stream, an OBS client or PipeWire consumer attached, RTMP at 360 not seen.
     Activity: done 2026-11-30 (`activity.rs`, `activity/host.rs`): one list of the camera's downloads (an item a row,
     in run order, `Cam::rows`), exports and agents' jobs; All / Downloads / Exports / Agents; Running, Waiting,
     Finished today, Earlier; the side panel (where files go, Change the download folder…, the disk's bar, the camera's
     downloads, agents); the Exports | Downloads switch went. Agents' jobs from the MCP host's files (read with mcp's
     loaders, its lock telling whether it runs), the host's `job_list` once a second only while Activity shows an
     unfinished one (each call a line in `mcp.log` and the host's idle timer reset; the user kept it, 2026-11-30),
     Cancel through
     `job_cancel` over the endpoint (`mcp::endpoint::client`, unix; verified on a `--sim` host). The rail counts all
     three kinds. Left: Windows has no live reading or Cancel; AEB brackets are a row each; Settings has no agent tiers,
     the panel says to use `x5desk mcp enable`; agents' finished jobs from before today hidden, Clear finished on them
     only for the window's session; the folders shown in full (the design abbreviates `~`); nothing clicked by hand in a
     real window; a card import row, Earlier, several hosts not seen.
     Settings: done 2026-11-30 (`settings.rs`): the header with the config and cache folders; cards in up to three
     columns: General (Language, Download folder with Change…, Default export preset), Audio, Thumbnail cache (In use
     with Clear, Limit, Folder), Camera link, Graphics (Passed over, the device's rows, Decode checks, GPU to use:
     Automatic or one adapter by name with its kind, driver and codecs, the one running marked; `gpu=<name>` in the
     settings file, read where `--gpu` is, applied at the next start, `--gpu` over it; a pick not present: Automatic,
     said on stderr and on its card), AI agents (the tiers as switches through mcp's `config` as `x5desk mcp enable`
     writes them, the agent folder, what agents read, the Claude Code command with Copy). Activity's panel points at
     Settings › AI agents. A picked GPU whose device fails falls back to Automatic (the user, 2026-11-30; built in the
     polish below); `x5desk mcp` keeps its own `--gpu` (the pick would load the drivers in the host). Left: the menus,
     Copy, the cards and switches not
     clicked in a real window; a running host picking up a tier change not seen live; macOS not built; finding:
     `export::sheet::row` puts its switch in a `scope_builder` over a centred rect, so a row whose sub-line is taller
     than the switch overlaps the next (the sheet's one-line rows lose about 6 px); `capture::tests::replay_path`
     (real-time, runs only with `X5_LIVE`) failed once in the full suite with 67 packets lost and passed alone.
     Library picture search over photos and the album: done 2026-11-30 (`library/find.rs`, `library/browse.rs`): every
     recording and photo of the X5Desk folder, Exports and Recent and the album shown (camera or card); a photo by its
     equirect scaled to the frames' width (an `.insp` the app can't stitch by its trailer's thumbnail), an album item
     with no file here by the thumbnail the camera worker fetched (the thumbnail cache, else handed over as it comes,
     `Cam::sink`) until it is downloaded, then by its file; an AEB shot once. The view as LibrarySearch draws it:
     sources with their matches (a click narrows the search), tags, Matches for "…" with All | This computer | Camera,
     tiles with score, where and how judged, tags and ≈, details with Match, Tags, Looks like, Highlights, Duration,
     Frames, Size, Video, Stored. The album's name filter went (names holding the words rank first; the user: fine as
     it is, 2026-11-30).
     Left: the real X5's album and `.insp` photos; the shots came out 468 × 463 (no monitor: XWayland's window),
     stand-ins at zoom 0.3 and 0.47 laid out as 948 × 463 at 0.6 and 1; clicks in a real window;
     `capture::tests::replay_path` failed again in the full suite (77 packets lost) and passed alone twice: it fails
     under the suite's load whenever `X5_LIVE` is set (two of two such runs).
     Help by places: done 2026-11-30 (`help.rs`): the list with the design's lines; Keyboard and mouse as a card per
     place from `KEYS` (the window's keys last; Ctrl+Plus, Minus and 0 are egui's keyboard zoom, on by default); a page
     per place as HelpViewer draws it (headed paragraphs, its keys beside them, under them in a narrow window); today's
     text moved to its place and checked against the code (the Library page's viewer paragraphs to the Viewer, Editor
     and Effects into Edit, the Export page's to the Viewer's export paragraphs and Activity, the album and cards to the
     Library; corrected: Stabilize and Auto framing are switches, a blur previewed in the Viewer turns that blur on for
     the export, the holder's face only may stay sharp, Shift+← / → jump a second only in X5 recordings; new: AEB
     photos, Activity's downloads, exports and agents); About as Help draws it (the models' table with ⚠ and a row
     opened for its source, data and licence text; the fonts in the same table). `help=` takes the new names, maps the
     old ones (`editor`, `lab` → Edit, `capture` → Camera, `live` → Stream, `export` → Viewer), and `about:<name>` opens
     a row. ⋯ and ⓘ, which no bundled font draws in text, became words. Left: clicks in a real window; a real 948 px
     window (stand-ins at zoom 0.3 and 0.47); macOS; the unused `NOT` entry in `l10n/tests.rs`.
     Polish (the user, 2026-11-30 evening): done 2026-12-01 (`polish2`). A GPU picked in Settings whose device fails
     falls back to Automatic (`video::PREFER`: the pick first, the others after it in Automatic's order), said on stderr
     and in Graphics (Passed over names the pick; its card "did not open at this start: on Automatic"); `--gpu` still
     stops the start. Dates and times in each locale's form from its `LOCALES` line (`l10n::Dates`; en-US "Friday,
     January 16, 2026", "Sat, Jan 17, 4:34 PM", 12-hour; en-GB "Friday 16 January 2026", "Sat 17 Jan, 16:34", 24-hour
     with two-digit hours), in the Library's headings, tiles and details, the search's tiles, the Viewer's line, the
     Media rows (a two-line name now pushes its length down; it overlapped before), the camera's Set time question and
     Settings' note; en-GB says number plates (model descriptions too, proper names not); fr-CA picks a French catalog
     once one exists, en-US until then; en-CA stays en-US. Left: match tiles cut the date short at 948 px (en-US loses
     the time); Activity's Earlier rows show no date; "May" is one key for the short and long name; macOS and Windows
     not built; `cargo test -p video`'s targets after enc not run on this branch (an orphaned ffmpeg of the following
     agent held the Radeon's lock).
     Background behind a followed person in flat exports (the user, 2026-11-30): done 2026-12-01 (`export-bg`;
     `effects::Matte`, `matte.wgsl`): the sheet's Background row (Off / Color / Image / Blur, offered only for a flat
     output of a clip following a subject), the mask from PP-HumanSeg on a crop of 1.25× the subject's box (a 30 px gap
     in a subject half a 1080p frame high gets 8.5 model pixels), the region joined to the box's middle (no hole
     filling; other people background), a guided filter on 384² cells, smoothing along the track (a newly opened gap
     clears at once; a model miss holds the last mask up to 4 frames), track gaps up to 1 s bridged, else the frame
     background only; the mask 3.5 ms a frame at 1080p, 5.8 ms at 4K, the export's speed unchanged (decode-bound, about
     83 frames/s). No matting model (the user: not yet). Left: editor timelines and Effects (a track per timeline clip
     and a box hook per output frame); agents (a follow subject and `background` in `export`); a reflection joined at
     the feet is kept; a person touching the subject stays with them; frame grabs get no background; the real portal
     dialog, other projections than perspective and macOS not tried.
     Live following (the user, 2026-11-30): done 2026-12-01 (`live/follow.rs`): Follow a person on the camera's live
     preview and Webcam Mode's 2880 × 1440 picture as on the Player (Pick someone with the people found boxed on the
     preview, found again every 0.3 s; a click picks one, `Ai::pick` on the picture of the moment, else the detection
     nearest the box clicked; Pick someone else; the follow switch; the box in its state's look with its tag; "waiting"
     while another AI job holds the models). A follower thread per pick draws each new picture the source holds as an
     equirect (`Source::aim`), steps the tracker with the models taken per step (`Models::try_with`), and sets the
     source's view to the direction smoothed causally (half Gaussian, σ 0.25 s: 0.2 s behind an even walk). Ends with
     the source, another source or Stop. Measured on the Radeon (`live::follow::tests::cost`, ignored): RTMP 1080p30
     identical with following on and off (900 of 900 frames, none late or dropped), steps 2.5 / 5.5 ms median (p99 53 /
     90 ms), +83 MiB VRAM, +54 MiB GTT. Test sources made in its scratch from v627 (a `replay=` recording, a Webcam Mode
     MJPEG). The user kept Stop ending following and the nearest-box fallback, and had the box dimmed while waiting
     (2026-12-01, `readme-shots`); open: the tracker's fixed 30 fps rate. Left: clicks by hand in a real window; the
     real X5; an OBS or PipeWire consumer while following; macOS; a drag on the Camera place while following doesn't
     switch it off. An earlier failed run of its measurement left an ffmpeg listener holding the Radeon's lock for an
     hour (fixed: the listener runs under `timeout` and is reaped on drop).
     Background behind a followed person on the OBS source (the user, 2026-11-30): done 2026-12-01 (`obs-bg`). The OBS
     card's Background behind the person, Off / Transparent / Blur (radius 0.25–5 % of the frame's height, saved in the
     live settings as `bg=`, `bgr=`), on the view source while live, OBS shows the view and the view follows someone
     (the Player after its tracking run, the live preview, Webcam Mode); the card says when it can't apply. Frames stay
     AB24 with straight alpha, as OBS draws a source (OBS 33, e2e `alpha`: max error 1/255; a scene over magenta 99.9 %
     magenta around the person); plugin and protocol unchanged. `effects::Matte::split`: a worker masks a recent output
     frame under BURN (3.4 ms at 1080p on the Radeon) and publishes it; each frame fits the newest mask to itself
     (`Fit`, 0.09 ms, blur 0.4 ms); frames before the first mask go as drawn; while missing or lost, the last box. RTMP
     1080p30 beside OBS while following, Transparent and Blur: 3747 frames made, none late or dropped, the view 0
     skipped or missed, about 92 % of frames with a new mask, +18 MiB VRAM. The user kept the opaque frames before the
     first mask and the last box held while lost (the export blanks lost stretches over 1 s), 2026-12-01; Stream's
     preview shows the view as OBS gets it (a checkerboard behind the person, or blurred) since `readme-shots`. Left:
     Webcam Mode not run; the real X5; OBS scaling the transparent source (a possible fringe with straight alpha); the
     live preview's edges coarser than an export's. macOS: through Syphon since 2026-12-04 (Other platforms), the
     Transparent view byte for byte in OBS 33 on OpenGL; through our plugin since 2026-12-06 on OpenGL and Metal
     (straight alpha byte for byte, the e2e's `alpha`; the app's `obs_bg`).
  3. README screenshots (the user, 2026-11-30: "When you're done with the UI updates, add some (simulated) action
     screenshots to the readme file, so a user discovering this project on github knows what it looks like before
     downloading it"), once the redesign's stages are built: the places in use, the camera's on the simulated X5
     (`replay=`), our own footage with bystanders' faces and plates blurred, sized to read on GitHub, small files in the
     repo (e.g. `docs/screenshots/`). Done 2026-12-01 (`readme-shots`): seven 1600 × 900 WebP images (906 kB in all) in
     `docs/screenshots/`, taken on a virtual display (Xvfb with Mesa's software presentation, `MESA_VK_WSI_DEBUG=sw`; no
     app change), the camera's and Stream's on a replay made from an export with faces and plates blurred; every face
     and plate checked unreadable at full size; a gallery after the README's first paragraph.
  GPUI was weighed and set aside for now: its Linux renderer is wgpu since Zed's PR #46758 (2026-02), but it makes
  its own device, and ours carries the decode and encode queues, so zero-copy needs GPUI patched to take our device (a
  fork, its wgpu version ours) or each frame handed across as a DMA-BUF with a fence; macOS has no path yet (its
  surface takes only a CVPixelBuffer); no crates.io release has the wgpu renderer (0.2.2, 2025-10, is Blade); Zed's
  components are GPL, so the widgets would be ours. Estimate: about twice the egui build, after a spike (the rail and
  the player on GPUI, our video from our device without a copy at 4K and 8K preview, a screenshot hook).

## Player

- [ ] **Four-channel AAC** (found by S9's real-X5 run, 2026-12-13, outside M4). The X5's recordings in that run have
  4-channel AAC (LC, 48 kHz, layout 4.0: the camera's "360° audio" setting, which the user records with since then); the
  user's own older sample `VID_20251128_134229_00_001.insv` has 2-channel AAC. symphonia-codec-aac 0.5.5 refuses more
  than 2 channels, so until S4 (2026-12-22) such a file played silently in the player and the live outputs, had no
  sound and no waveform in the editor, failed every export that mixes, was copied as four channels by those that do
  not (other players take them for loudspeakers), and failed the Auto edit outright (from S3 to S4 only its loudness was
  left out).
  Built in stages S0–S4 (branch `audio-360`, 2026-12-13 to 2026-12-22): the four channels are first-order ambisonics
  with the omni channel (W) first (elements SCE CPE SCE, all decodable by the stock decoder one element at a time);
  every consumer gets W on both sides first, the view-following decode and spatial 360° exports later.
  - Settled (S1, the decoder): `media::audio::Aac` decodes AAC-LC of channel configurations 1–7 at every standard
    rate. Configurations 3–7 are split into their channel elements, each decoded on a stock symphonia decoder
    (`media::aacsplit`: no fork); the planes come out in ffmpeg's order, so the X5's W is plane 0 (for configuration 7,
    ffmpeg 8.1's 7.1 order). Elements are matched to the configuration by position and channel count, as symphonia
    matches them, so an LFE coded where an SCE belongs, or the reverse (4.0 and 5.1 as some encoders write them),
    decodes as in ffmpeg. Tested bit-exact against per-element decodes (every scalefactor band of every rate included, a
    single wrong table value caught without ffmpeg) and at > 120 dB per channel against ffmpeg, the user's 360° clips
    included. A packet it refuses reaches no element's decoder (it checks what the stock decoder checks, scalefactor
    ranges included, each check with a test of its own, the limits it takes tested too), so no element runs a frame
    ahead of the others.
  - FFmpeg 9.1 (PR #11, squash-merged into `audio-360` 2026-12-20 as ba59deb): its encoder writes no per-band M/S for
    the 4.0 fixture, so `quad_matches_ffmpeg` prints its count instead of asking for some, and `decode_both`'s
    reference decode ignores the edit list, so complete tracks are compared. The X5's audio has no edit list; some X6
    originals' has one, which makes FFmpeg's default decode 3 frames short (the contributor's clips). M/S and intensity
    bands are compared with FFmpeg by `mid_side_matches_ffmpeg` (f4852d8), on AUs built by hand.
  - Settled (S2, the channel model): `media::foa` says what a track's channels are (`Layout`: mono, stereo,
    loudspeakers, first-order ambisonics) from the AAC channel configuration and the track's `SA3D` box, which
    `mp4::Track::sa3d` keeps (strictly parsed, 66 channels at most; a malformed one is ignored, never an error opening
    the file). Configuration 4 without a box is the X5's 360° audio (`foa::X5`: W is channel 0); first-order AmbiX
    (ACN, SN3D, the identity map) in configuration 4 is `foa::AMBIX`; any other box on more than two channels gives W
    alone, from the channel its map gives the first component (channel 0 if the track has no such channel), with a log
    line; one on one or two channels is ignored (since S3: no ambisonic layout has two). Layouts tell
    `X5` from `AMBIX` by which static it is, not by value, so a calibration cannot make them equal. The trailer's
    audio mode (#61, `insv::Meta::audio_mode`) reads 10 in the user's 360° clips and their proxy, 9 in the two-channel
    one. `Aac::stereo` hears any layout on two channels: one channel on both sides, stereo as decoded (both bit-exact
    with `decode`), loudspeakers by ITU-R BS.775 (moved out of `music.rs`, bit-exact with music's downmix), 360° audio
    as W on both sides by its static's `w` (bit-exact, the user's clips included); a layout set by hand that does not
    fit the channels gives the first two, so it is always two samples a frame. `Aac::of` (a track) and `Aac::new`
    (an ASC alone) set the layout.
  - Settled (S3, every consumer on two channels): the player (and the movie player), the editor's preview sound and
    waveforms, the export's mixdown, the Auto edit's loudness, M4A / MP4 music and the live outputs build their
    decoder from the track (`Aac::of`; the live outputs, which have the ASC alone, `Aac::new`) and take their PCM
    from `Aac::stereo`, no longer the first two planes; the decoded PCM of one and two channels is unchanged, bit for
    bit (a mono track on both sides; the loudness is the mean square of the two sides, a mono track's as its one
    channel's), tested per consumer through its own path with the workspace encoder's mono and stereo tracks (RTMP:
    its encoder's input by `live::lay`'s test, bit for bit, the stream after its re-encode). Two device-level changes:
    the player opens a two-channel stream for a mono track on Linux and, not run there yet, on Windows (one before, its
    ring then 1.36 s of it, now 0.68 s as for stereo; macOS already chose the device's own channels, and plays the same
    samples), and OBS gets a mono
    source as dual mono with two channels announced (`live::format` says two for every source the decoder takes; one it
    refuses, as its ASC says, as before). The Live screen's "no sound (format not supported)" also covers a one- or
    two-channel track the decoder refuses (AAC Main, LTP, SSR, 960-sample frames: before, "the video's sound" while
    silence went out) and an ASC that does not parse (before, "silent, the video has no sound"); with no rate for such a
    track, the screen no longer says that the stream's rate differs. A one- or two-channel track with an `SA3D` box
    plays as decoded, as before. Found on the way and fixed: the live outputs' decoder went on across a jump of the
    source (a Viewer seek, a loop, a stall over 0.5 s), so RTMP and OBS got the first packet after it decoded on an
    unrelated packet's overlap, a click at every seek while live; `live::Tap` now hands the packet before the first
    heard, unheard, on which the decoder restarts (`live::hear`), as the player's does, so every packet is bit-exact
    after a jump too (`live::tests::tap_restarts`, and `obs_on_two` with a jump). The same held after a packet that
    fails to read (`Tap` restarts after it: `tap_unread`), at a switch to a source that does not restart there (the
    webcam, or a player paused meanwhile, whose ASC is the last source's: an export's and the webcam microphone's are
    the same two bytes), and within the webcam microphone's stream, at a new encoder after lost input or after a second
    dropped while no output listened (Linux). The outputs' decoder now restarts at every switch of source
    (`obs_switch`), and the webcam hands an empty packet, a restart, before those packets (`webcam::put`,
    `webcam::tests::mic_restarts`).
  - Settled (S4, 360° audio heard): the decoder takes what it can split (`Aac::of` of a track, `Aac::new` of an ASC
    alone), so every consumer above plays, draws, mixes and scores 360° audio as W on both sides. Exports copy AAC of
    one or two channels only (`export::copied`): 360° audio is mixed to stereo also by a plain cut, at `ABR`, which the
    sheet's estimate says (`sheet::aac`, `soundtrack`); a `Cut::Segs` job, which copies only (the tests of `export` and
    `effects`), fails on it. A track the decoder refuses (a PCE) or not at 48 kHz is copied as before, since a mix of it
    would fail. Both sides are the same bit for bit in the mix; `aacenc` codes bands it takes as masked per side, so an
    export's differ by 70 dB less than their level (`quad_mixed`). MCP's `file_info` gives a track's channels, sample
    rate and kind (`foa::kind`) and the trailer's `audio_mode`, the Library's details an "Audio: 360° audio" line. Log
    lines come once per process: a box `foa::Layout::of` does not take, and a recording whose audio mode (#61) and first
    AAC track disagree about 360° audio (`foa::check`, by the player and the exports; the track decides). The tests'
    tracks are the workspace encoder's, four channels joined from its mono and stereo ones (`media::synth`, also in
    `export::synth`'s recording).
  - Still open, for the user's recordings: W's level against the two-channel modes (`foa::X5`'s `w`, 1.0 and unmeasured)
    needs a paired one, and so does the A/V offset of 360° audio against the two-channel modes' (within a frame, else
    an offset per mode); the X5's dipoles (order, polarity, front and gains, an ACN lean, `known` false) wait for a clap
    recording. A PCE or a CCE stays unsupported (music in ADTS too: symphonia's registry takes two channels at most).
    The live outputs have the ASC alone, so an `SA3D` box is not read there: a file with one that is not the X5's is
    heard there from channel 0, W unless its channel map says otherwise.
  - Linux run of S3 and S4 (2026-12-22, Radeon, Mesa 26.3.2, kernel 7.3.9, FFmpeg 9.1, debug builds, d5e28ef with
    v606, v635 and v627 in `X5_SAMPLES`): `cargo test -p media`, `-p track --lib`, `-p export`, `-p app --bin x5desk`
    and the app's `file_info_audio` pass, but for the export's `segments`, whose first IDR is the Radeon's known
    32.59 dB (its item is above); with that limit lowered for one run its audio half passes too (each clip's AAC frames
    unchanged and back to back). The export's `quad_mixed` gives 82.1 dB SNR against W; v718 and v722 were not there.
    Still open: the microphone's own restarts (`webcam::mic`) want a run of Webcam Mode live with its sound.
  - Real clips (2026-12-22, macOS, the code merged with main 5bfe485): six loop-recorded minutes of 360° audio (2880 ×
    2880 per lens at 59.94 fps, firmware 1.13.21) and three of their proxies, put in `X5_SAMPLES` under v718's and
    v722's names. #61 reads 10 in each; every channel decodes within 135.0–136.5 dB of FFmpeg; `Aac::stereo` is W bit
    for bit; `quad_mixed`'s exports of the first are 39.7 dB SNR against W at 192 kbit/s, their sides 67.4 dB apart. At
    `w` = 1.0 W stays under full scale (peaks -4.3 to -11.0 dBFS, -26 to -35 LUFS). Its power is within 1.3 dB of the
    other three channels' together, as first-order ambisonics in SN3D has it, but for the quietest clip (4.3 dB under).
  - Still open, before `X5.known` is set (S5): a configuration-4 track whose `SA3D` box is malformed (short, longer than
    its map, over 66 channels) is taken as the X5's, the box ignored as S2 has it, though the X5 writes none and such a
    file comes from another tool: decide whether it should be W alone instead, which needs `Track::sa3d` to say that a
    box was there.
  - Found by S1, pre-existing: symphonia's decoder panics on a malformed packet whose max_sfb is past the scalefactor
    bands, or that has more than 64 sections. The element path refuses such packets before they reach it, but the
    1–2 channel path, unchanged, still hands them over.
- [x] **Wayland frame pacing with the display on.** Measured 2026-12-07 on COSMIC 1.12 (release build of a5620f0,
  Radeon 8060S, RADV / Mesa 26.3.1), the window 910 × 431 on a 1920 × 515 output at 59.998 Hz (a 2560 × 1080 one at
  59.978 Hz beside it; no VRR), RAFT seam on (no hook switches it off), `stats=30` (`loop` on the short clips).
  Native Wayland (the app's own `xdg_toplevel` in a `WAYLAND_DEBUG=client` trace, no X window): UI frames lock to
  the refresh, gap p50 16.65–16.68 ms, p99 17.4–17.6 ms; v635 (full and proxy) and v606 at 29.97 fps: every due
  frame shown, none dropped or late; A/V (shown pts − clock) p50 −16 ms, half a frame. Max gap 30.5–30.8 ms on the
  full-resolution loops: the trace's frame callbacks show one missed refresh per loop restart (5 in v635's 5 loops),
  none on the proxy's (likely the seek; not traced further). XWayland on the same display: the same video figures,
  but twice the UI frames (3583–3600 in 30 s, gap p50 3–15 ms): the X11 swapchain doesn't hold a frame per vblank.
  GPU (GFX busy) 80–85 % on the 30 fps clips, the `raft playing` thread ~70 % of a core. Scripts and logs:
  `target/pacing-scratch` (`bin/runs.sh`; `logs-1` is a pass without `loop` and with a broken sampler).
- [x] **60 fps rides dropped 13–17 % of their frames in the player** (fixed 2026-12-07). Measured on
  `VID_20260413_173716_00_717` (two HEVC 2880² streams at 59.94 fps): due 1798–1799 in 30 s, dropped 204–315, late 0,
  on native Wayland and XWayland alike. Not the decode: a per-UI-frame trace showed the queue 3 frames ahead, all
  decoded on 1794 of 1800 refreshes, the newest 13–40 ms ahead of the clock (p50 25 ms). The audio clock moved once
  per device buffer (512 frames, 10.7 ms on PipeWire), so from one refresh to the next it read 10.7 or 21.3 ms on
  (±5.2 ms against wall time): at 59.94 fps a refresh had no new frame due and a later one two (259–321 repeats and as
  many skips in 30 s, 70–100 % of the skips right after a repeat; no skipped frame ever shown). The RAFT seam backed
  off on the skips (GFX 9–18 %). The silent clock (2 ms steps) dropped 28. Fix: `media::audio::Clock` runs on wall
  time between buffers, up to the end of the audio handed over that plays without a gap (±0.1 ms against wall time;
  pause and underruns still hold it); the frame choice (`clip::pick`) takes the next frame instead of skipping it for
  one due less than `clip::LAG` (4 ms) ago, which absorbs the UI frames' own timing (±0.6 ms, up to 2.4 ms late; on a
  smooth clock that alone gave 10–13 repeat/skip pairs in 30 s around the 17 s beat of 59.94 fps on 59.998 Hz); the
  stats count a frame due `LAG` after its time. After (release build, same display): the ride 1799 shown of 1799,
  none dropped or late on Wayland, XWayland and the silent clock, 2 repeats in 30 s (the drift asks 1.7), GFX
  85–90 %, the seam thread 78–81 %; v635 and v606 none dropped or late, v635's frames held 1 or 3 refreshes instead of
  2 down from 58 to 19. Test: `clip::tests::frame_choice` (2 minutes of refreshes, 59.94/60/29.97/23.976 fps on
  59.998/60/75/144 Hz with the measured jitter: repeats and skips as the rates ask ±1, never a skip right after a
  repeat; the old choice gave 159–1827 pairs), media `audio::tests::clock_runs_between_buffers`. Not verified: audio
  backends other than PipeWire (CoreAudio, Windows), 75/144 Hz and VRR displays outside the unit test, the editor's
  and `movie.rs` playback (same `take` and clock). Skips a display can't avoid (video faster than it: 120 fps, 60 fps
  on 50 Hz) still back the seam off, as before. Scripts and logs: `target/ride-scratch`.

## Editor: graphics in the scene

Asked for on r/Insta360 (<https://www.reddit.com/r/Insta360/comments/1yyu81i/comment/19v0h4wnwk6qo/>): names, titles,
logos and infographics (PNG with transparency, SVG) placed, turned, sized and anchored in the 360° scene like an object,
beside a person in an interview, instead of flat on the equirect. The user wants it in 0.1.0, which waits (2027-01-01).

There already (read in the code on 2027-01-01): text and PNG overlays with `fx::Place::Sphere`, a plane tangent to the
sphere, so a 360 export shows them undistorted. Missing: they last the whole edit; `Overlay::uniform` takes every frame
for an equirect, so a sphere placement comes out wrong in a reframed preview or export; they hold to the output frame,
whose heading follows the camera under the horizon lock, not to the scene; four sliders place them; one light font, one
line in the field; no SVG.

- [ ] **Stage 1, drawn in the scene.** Sphere placements through every view (perspective, Panini, planet), preview and
  export alike; from and to on a clip, with a fade; held to the scene while the camera turns; turned and tilted out of
  the tangent plane; text made as sharp as its size in the output needs.
- [ ] **Stage 2, placed by hand.** Put down where the viewer looks, dragged, sized and turned in the viewer; their span
  on the timeline; lower thirds: several lines, weights, a plate behind the text.
- [ ] **Stage 3, beside a person.** An overlay follows a tracked subject (`ai::Track`) at a set offset.
- [ ] **SVG files**, with `resvg` (Apache-2.0 or MIT; the user's yes of 2027-01-01 to adding and downloading it).

## Colour

- [ ] **I-Log to Rec. 709.** The I-Log curve is unpublished and there is no preset (`fx/src/cube.rs`): fit its
  parameters on footage shot in I-Log, which needs a clip from the user.

## Other platforms

- [ ] **OBS on macOS.** Our plugin was Linux only (DMA-BUF); the user chose a Syphon server first, then the plugin's
  macOS port (2026-12-04). Syphon: done 2026-12-04 (branch `syphon`; ARCHITECTURE.md, macOS, Syphon output). The card
  "Syphon (OBS)", servers `[X5Desk] 360` and `[X5Desk] view` for OBS's own Syphon Client source, each rendered while
  live and a client is connected, kept across Stop while the card is on (Stop clears their pictures; the user's call,
  2026-12-05; OBS 33.0.3 started while X5Desk was live, a stale UUID saved, back after Stop and Go live, also when Stop
  retired them, 2026-12-06), retired, cleared first, when it is switched off or at quit, those without a client made
  again 7 s after the start and 7 s after that (a relaunch after a crash: OBS back in 7.1 s, 14.2 s), one X5Desk per
  user (a lock in the user's own temp dir), App Nap held while live, no sound (the card points to OBS's macOS Audio
  Capture). Review fixes 2026-12-05: a stop waits for the last frame's command buffer (Syphon's completion handler used
  the freed connection manager), the framework looked for where the script builds it, its stamp hashing the script and
  the framework, the e2e reading libtest's arguments. Syphon.framework built from source at f476167, unpatched
  (`packaging/macos/syphon.sh`, Xcode's Metal Toolchain), carried in X5Desk.app and signed with the Developer ID as the
  app is. Tests: live's `syphon`, the app's `syphon`, `syphon_bg`, `syphon_card` and `tests/syphon.rs` (a second
  process, OBS 33's source modelled, a kill and relaunch), also against the signed bundle. OBS 33.0.3 with a throwaway
  config: on OpenGL the view byte for byte, the right way up (the surface bottom row first, as OBS draws it),
  transparency, cleared at quit; its Metal renderer draws a Syphon source as one texel (OBS's bug, no fix on our side).
  The plugin: done 2026-12-06 (branch `obs-macos` on `syphon`, pushed: 770c29e the clock, 3762971 the Mach transport,
  1b0b447 the IOSurface ring, 1e29d64 the app and Install in OBS, 1ed12d3 the plugin and
  `packaging/macos/obs-plugin.sh`, 527ee11 the e2e; ARCHITECTURE.md, macOS, OBS plugin). `cam::mono` on CLOCK_UPTIME_RAW
  (OBS's `os_gettime_ns`); the frame protocol over Mach messages (`obs_mach.rs`, a service checked in as
  `io.github.anlumo.x5desk.obs`, tests and hook runs on names of their own); frames as BGRA IOSurfaces sent once their
  GPU work is done; the OBS card is our plugin's on macOS too, Syphon a fourth card ("Syphon", off by default) sharing
  each size's draw; X5Desk.app carries the plugin (the user's choice, Q1) and its card installs it into OBS (a copy
  without quarantine swapped in by renames; restart OBS), telling OBS's copy by CFBundleVersion, the build's time; About
  lists it with its GPL text; libobs 33.0.3's headers fetched into a build dir for the `layout` test (Q2, `X5_OBS_SRC`).
  The release, decided by the e2e's probe: a frame back one OBS tick after it was replaced (the spec's R1) held at 12
  sharpened 4K items but not at 30, where OBS still rendered 59 fps (357 of 394 still in use), so OpenGL hands a frame
  back once a GL fence behind OBS's draws signalled (looked up in the loaded OpenGL.framework, nothing linked) and
  Metal, which no fence reaches, two ticks on; a queue of 1 on Metal cost frames, so the queue is 2 on both and HOLD 5
  on macOS (Linux 4), the app's rings 6. The RAFT seams back off while a live output is short of GPU time, debounced per
  second (the user kept it, Q8); a playing player repaints on a timer while all windows are covered. OBS 33.0.3 isolated
  (a throwaway home, the user's OBS closed and its files compared after each launch), all of the e2e on OpenGL and on
  Metal in one run: three BGRA sources and straight alpha byte for byte (max error 0), the properties, a sender restart
  reconnected in about 0.95 s, the sound, X5Desk itself (the grabs byte for byte, hidden stops it, paused 30.0 fps,
  playing 28.6-29.6 then 30.0 against 27); the script's ad hoc release bundle passes `obs` on both; the probe found no
  frame handed back early at 12 and 30 items. Developer ID signing of the script's bundle checked (TeamIdentifier
  G96388C3P5, a timestamp); 2026-12-06 `cargo packager --release` with the Developer ID: the plugin in
  Contents/Resources signed again (TeamIdentifier G96388C3P5, the hardened runtime, a timestamp; its own `--verify
  --strict`), the app `--verify --strict --deep`, spctl accepting the app and rejecting the disk image as unnotarised;
  the e2e with `X5_OBS_BUNDLE` that plugin and `X5_APP` the packaged binary 4 of 4 on OpenGL and Metal, twice.
  Notarised 2026-12-07: the disk image packaged from 1c3ccac (clean, pushed; the plugin's `SOURCE` names it) sent with
  the user's notarytool profile "x5desk" (README, macOS), accepted with no issues. The ticket lists the code hashes of
  the disk image, the app and its binary, the framework and `x5desk-obs.plugin/Contents/MacOS/x5desk-obs`: Apple takes
  the plugin's code in Contents/Resources and the framework without the hardened runtime. Stapled to the disk image and
  the app; spctl "source=Notarized Developer ID" for the app (`-a -vv`), the image and a quarantined copy (`-a -vv -t
  open --context context:primary-signature`), and the app inside it; `syspolicy_check distribution` passes the stapled
  app. Each new package needs the same steps, from a clean, pushed commit (the GPL source offer must name a commit that
  exists; the script allows a dirty tree, Q6). Under the name X5Desk (2026-12-25, 57f6f14): packaged and signed, not
  notarised; `tests/syphon.rs` passes on the bundle and the e2e 4 of 4 on its app and plugin. `syphon.sh`'s stamp
  hashes the script with its comments, so the rename makes it build a `target/syphon` from before again, which needs
  the Metal Toolchain.
  Left:
  - The app inside the disk image has no ticket stapled to it (`syspolicy_check`: "Notary Ticket Missing"); spctl
    accepts it, and a copy taken out of the image, by its code hash (online lookup or this Mac's ticket store), which
    doesn't show what an offline Mac does. To staple it too: `APPLE_KEYCHAIN_PROFILE=x5desk cargo packager --release`
    (cargo-packager 0.11.8 notarises and staples the app before it makes the disk image, which it signs but doesn't
    notarise), then notarytool and stapler on the image: two submissions, untried. No notarised copy has been launched
    yet (from Finder, quarantined, online or offline): only spctl and syspolicy_check judged it.
  - A plugin shipped apart from the app: notarised as a zip (`obs-plugin.sh --notarize <profile>`, not written).
  - Done 2026-12-13: the Linux run before the merge, on the merge with the Windows port (PR #2), Radeon 8060S, COSMIC,
    without the handoff file (it stayed on the Mac). live `--lib --test obs --test obs_stall`, obs `--lib` and the e2e
    4 of 4 (`obs`, `guard`, `alpha`, `app` with `X5_OBS_APP`, `X5_APP` and `X5_SAMPLES` on fresh dirs; `built::dylib()`
    finds the `.so` in cargo's build-dir layout), cam 79, the app's unit tests 302 (`live::tests` and the help test
    among them), its `--test mcp` 31, `--test window` all 53 cases (49 on the macOS work before the merge; `hidden`,
    `hiddenwd`, `playermin` and `quitcl` on the merge, after failing with the display unplugged; `first_gpu` passed
    `<name>, driver <driver>` to
    `--gpu`, which no adapter matches on Linux: fixed, 534ee52). The e2e runs one test at a time on Linux
    (`--test-threads=1`): `obs` makes `X5_OBS` fresh while `alpha` sets up `X5_OBS/alpha` (as before this work). Five
    clippy warnings on this work's lines: `library.rs` 1166 and `window/x5.rs` 3661 (a clone to make a slice),
    `library.rs` 1180 and `live.rs` 5705 (very complex types), `camera/tests.rs` 1012 (`is_multiple_of`).
  - Metal's release is a heuristic: two OBS ticks after the replacement, as nothing tells when OBS's Metal GPU is done.
    OpenGL forced to tick + 2 at 30 sharpened 4K items (OBS still 58 fps) handed back 389 of 454 replaced frames
    (86 %) while OBS's GPU still read them; so heavy scenes belong on OpenGL (README says so). An idea: raise `LAG`
    while `obs_get_average_frame_time_ns` nears the frame interval (HOLD would have to grow with it).
  - A heavy OBS scene starves our source: 30 sharpened 4K items on OpenGL keep OBS at 58 fps but the source at about
    8-11 fps (nearly every replaced frame still unread a tick on, so the app's ring waits for OBS's GPU).
  - The e2e's `app` margin: its first playing window reads 27.5-29.6 fps (stage 7's four runs on the packaged app; the
    window before it, not checked, 25.4-27.6) against 27, as RAFT's back-off still settles there (about 5-6 s after
    playback starts; the second window is 30.0). A window's shift, a slower GPU or a heavier clip could fail it; an
    option: `strain` turning RAFT off at once when a third of a second's ticks are strained.
  - Linux's back-off (written 2026-12-21, no display connected; ARCHITECTURE.md, "Outputs short of GPU time"): left, the
    e2e in OBS. Checked headless on the Radeon 8060S: a GPU load of over 50 ms a frame makes each output alone (RTMP,
    the OBS protocol, the camera over MemFd) call the source strained on 27-60 of 60 ticks, none before or after it
    (`strained`). v635 with RAFT into both OBS sources at 60 fps for 20 s (`raft_outputs`, a debug build, three times):
    the view's frames done over 17 ms after their tick, of about 1194, 187, 115 and 44 without the back-off, 110, 30 and
    31 with it, which stepped 6 times (RAFT gave up after 17 s), twice and never. So the signal steps RAFT back under
    real RAFT, but the runs vary as much as the two sides differ: the gain is not shown yet. RAFT with
    RTMP alone at 60 fps (1080p and 3840 × 1920) never strained: the encoder all but never filled. On a display, with
    `<old>` a build of fbac1d2 (before the back-off) and `<new>` one of main, both `cargo build --release -p app`:
    1. For each: `X5_OBS=<fresh>/obs X5_OBS_APP=<fresh>/obs-app X5_APP=<binary> X5_SAMPLES=<samples> cargo test -p obs
       --test e2e -- --test-threads=1 --nocapture`. It must pass with `<new>`; compare the "pacing over 10 s, playing"
       lines (fps shown, at least 27).
    2. A heavy scene, by hand (the e2e's `load` is macOS only), for each: OBS with our plugin, canvas and output 3840 ×
       2160 at 60 fps, our source on 360 with a Sharpen filter, in 12 and then 30 scene items at twice its size;
       `X5DESK_TEST=play,loop,live,obs <binary> <samples>/v635.insv`, Flow seams while playing on. Over 60 s a phase
       compare the plugin's "fps shown" lines in OBS's log and OBS's own fps; with `<new>` the player should say "RAFT
       seam: the GPU can't keep up while playing" and the source show more frames than with `<old>`.
    3. The same with one plain scene item, `<new>` only, 60 s: the player's chip must still say "Flow seams" (no false
       strain).
  - The camera's buffers rewritten while a consumer reads them (seen 2026-12-22 over MemFd under a slow GPU): fixed in
    `pw.rs`, `St::free`; older than the back-off (fbac1d2's `pw.rs` does it as often). PipeWire (1.6.12) hands a driver
    stream its buffer back at the end of the cycle that sent it, without waiting for the consumer, an async node, which
    marks it busy only once it wakes. With every other buffer in flight or being read, we got the newest one back and
    drew the next frame into it. Now it stays out of use until a later one went out. DMA-BUF had the same fault, seen
    with 2 buffers, not with 4. `pw_burst` (a consumer 20 ms late, every 8th frame slow, Radeon) failed 10 of 10 runs
    on fbac1d2's and on main's `pw.rs`; with the fix no frame was overwritten. At 60 fps it sends as many frames as
    before or more, as a busy buffer no longer hides a free one behind it. Left: a consumer preempted between taking
    the buffer's number and marking it busy, for as long as we take to send the next frame, could still be overtaken.
  - In some runs a test's PipeWire consumer was linked to the camera only after seconds (up to 14 s; once not in 30 s;
    also on main's and fbac1d2's `pw.rs`). It comes with a busy disk, not a busy CPU: WirePlumber, which makes the
    links, then waits for its own writes to reach the disk. `pw_burst` and `pw_late` wait 30 s for the link; the other
    camera tests give up after 10 s and can still fail then (`pw_linear`, `pw_tiled`, `pw_memfd`, `pw_gst`, `pw_two`
    together, seen on main and with the fix above). With a busy disk the test process itself also stood still for
    seconds, so `pw_burst` now sends at least 30 frames however long that takes.
  - A crash as a camera closes (seen once in the suite, 2026-12-22): fixed in `pw.rs`, `Cam::drop`; older than the fix
    above. `pw_stream_trigger_process` only queues the cycle (`do_trigger_driver`) on the camera's loop, with a plain
    pointer to the stream, and `pw_stream_destroy` (PipeWire 1.6.12) doesn't wait for it when another thread calls it:
    the cycle then ran on the freed stream. Now the loop stops first, which runs what is queued, and the stream goes
    after it. `pw_drop` (closes a camera right after `Frame::queue`; `X5_DROPS` sets how many) crashed 50 times in 1150
    drops beside 28 busy threads and never in 4000 on an idle machine; with the fix never in 6000 and 4000.
  - If cargo-packager learns to fill Contents/PlugIns, the plugin moves there from Contents/Resources (the app looks in
    PlugIns first).
  - The checklists with the X5 (ARCHITECTURE.md, macOS: OBS plugin, then Syphon output): Install in OBS from the dmg's
    app, the user's own OBS on both renderers with the plugin, Syphon on OpenGL; the live preview over Wi-Fi, fast pans,
    sleep and wake, the sound and its offset (the plugin's; macOS Audio Capture with Syphon), Stop / Cmd-Q / force quit
    by hand, a heavy scene on Metal against OpenGL.
- [ ] **macOS virtual camera.** The macOS build signs with a Developer ID; its disk image is notarised by hand (done for
  1c3ccac: OBS on macOS, above); the camera extension isn't written (plan §3.2).
- [ ] **Windows port.** Builds and runs (README, Requirements); tried on NVIDIA only, with the DPB in one layered image
  since that driver lacks separate reference images. Needs the WinUSB install, Vulkan Video on AMD and Intel, the virtual
  camera (its frames cross into the Frame Server's LocalService account) and the MCP server's tests. Type-checked here
  2026-12-14 (`cargo check --target x86_64-pc-windows-msvc`; turso_sdk_kit's build script, under burn, wants `rc.exe`:
  a symlink named so to `llvm-rc` on PATH serves): the libraries and the app check, with 14 warnings, mostly dead code
  where the window's hosting of agents is Unix only. The test targets build too (`--all-targets`), the tests that need
  symlinks, FIFOs, signals, `mcp::remote` or `libc::mktime` gated with `cfg(unix)`. Run on Windows 2026-12-14
  (`cargo test --release --workspace --no-fail-fast`, RTX 3080, no samples): 877 passed, 2 failed, 6 ignored. Fails:
  `export`'s `jpeg_synthetic` (the `djpeg` there wants an output file, it doesn't write to stdout; MSYS2's
  libjpeg-turbo 3.2.1 `djpeg` writes to stdout and passes, PR #3's comments) and `media`'s `music::formats` (ffmpeg's
  DASH muxer wrote `-single_file_name` into its working directory; since 2026-12-17 it runs in the test's dir, the fix
  that passed on Windows 11 with a Radeon 780M in a comment on PR #3; not run on Windows here). Since PR #10
  (squash-merged 2026-12-20 as 51b4009) cam's `unsafe_names`, `delete_unnoted`, `deferred`, `claim_quiet`,
  `delete_passes` and `commands` run on Windows
  again; 75 camera library tests passed on Windows 11 (the contributor, simulated cameras; not run on Windows here).
  Since 2026-12-21 Windows sets the camera's clock too: `cam::camera::clock` takes the IANA name of the system's zone
  from Windows' calendar (WinRT, `iana-time-zone` 0.1.65, already in the tree through chrono, its Windows crates in the
  registry cache), the offsets from `GetTimeZoneInformation` as before, and the local time from unix time plus the
  offset (`camera::stamp`, a date from days since 1970). Without a zone (that call failing) the worker still leaves the
  clock and says so once (`time` and Sync time decide by the zone now, not by `cfg(unix)`). The clock tests are no
  longer gated: cam's `connect_time`, `silent_time`, `acting` and the clock parts of `commands` and
  `connect_no_clock`, `mcp`'s `attached::{release,sessions,connect_race}`, `app`'s `clock_row`; `connected_with_clock`
  expects the clock set wherever a zone is found. `local_clock` stays unix only (it asks the `date` tool); the new
  `clock_text` checks everywhere that the zone is an IANA name and the local time is unix time plus the offset;
  `no_zone` runs where no zone is found and skips itself elsewhere. Checked here: the Windows type-check
  (`--workspace --all-targets`, offline) with the same 21 warnings as before; cam's `camera::tests` on Linux (45
  passed; `stamp_dates`, and `stamp_libc` against glibc's `gmtime_r` every 1 000 003 s from 1600 to 2400); mutations:
  the year carry for January and February in `stamp` (both `stamp` tests fail), `time`'s zone check negated (the
  clock tests fail), Sync time's negated (`commands`), and an empty zone forced on Linux: `no_zone` and the tests
  through `connected_with_clock` pass there, `clock_text` and the clock tests fail. Not run on Windows: that its
  calendar gives the zone (`clock_text`; a `GetTimezoneError` leaves it empty, then `no_zone` runs instead), that the
  ungated tests pass there, and that a real X5 takes the zone and shows the local time after a connect (the app's Clock
  row and the note "camera clock set to … (zone)"), DST and a zone without DST alike. The MCP tests' long exports are
  8-bit on a GPU whose self-test lists no H.265
  Main 10 encode (fd2f5ff; the PR had a switch, `X5_TEST_H265_8BIT`); only the Main 10 side was run here (Radeon 8060S,
  and the 8-bit side forced on it).
  - [ ] **OBS source on Windows.** Written 2026-12-28 (ARCHITECTURE, OBS plugin), never run on Windows nor in a Windows
    OBS. Open: a build with the MSVC linker; the tests of `live`, `obs`, `cam` and `app` there; the picture, sound,
    background, Stop and Go live again and either program closed first in OBS 32 and 33; the import on NVIDIA, AMD and
    Intel drivers; two GPUs; the install without administrator rights and over a loaded DLL. `obs_card` runs there now.
    A second server's refusal rests on `FILE_FLAG_FIRST_PIPE_INSTANCE`, which Wine 11.23 ignores: only Windows
    proves it. With that flag emulated in a scratch copy, live's transport tests pass under Wine. An OBS that hangs with
    its end open keeps the pipe's name: Go live then fails, and its message names that cause too.
    No package carries the DLL yet (`x5desk-obs.dll` beside `x5desk.exe`), nor is it signed.

## AI features

Compared with the vendor's apps (2026-11-13). Here: subject tracking (VitTrack, YOLOX-nano, LOMO re-identification),
face and licence plate blur (YuNet, our YOLOX-nano plate fine-tune), auto edit (heuristic highlights, auto framing,
cuts on the music's beats), seam flow on exports and paused frames (RAFT-small), Freeze Trail and Echo Trail
(PP-HumanSeg), voice denoise on editor timelines and exports (RNNoise), library search (TinyCLIP).

- [x] **Wind noise on every export.** Library exports take the editor's RNNoise (`Set::denoise` into
  `export::Edit::denoise`): the Export screen's Audio row, the MCP `export` tool's `denoise` (0–1; catalog: denoise).
  Off by default: trailer audio mode (#61) 9 marks AI wind reduction, but all 46 X5 files we had then (firmware
  1.7.43–1.13.21) carry 9 (360° audio since: 10), so the mark tells nothing apart, and at strength 1 a ride without
  speech exports nearly silent. Those recordings are dual mono (L = R). Score (no clean reference) on the five ride
  dates, wind and motor whine, no speech;
  speech only in 910, 631 and 605: at strength 1 both RNNoise and DeepFilterNet 3 take a ride 35–45 dB down below 300 Hz
  and ~30 dB above; the strength mixes linearly (0.5: −6 dB). Clean LibriSpeech over ride noise, −10…+5 dB: DFN3 SI-SDR
  11.2–20.6 dB against RNNoise's 6.1–13.1, PESQ-WB 1.62–2.88 against 1.33–2.24; on real speech the two are close. Cost,
  one core: RNNoise RTF 0.038, DFN3 0.030 (its tract binary). DFN3: code and weights MIT or Apache-2.0 (README, since
  2026-11-06).
- [x] **Replace RNNoise by DeepFilterNet 3?** RNNoise stays (the user, 2026-11-29). DFN3 is better on speech
  under ride noise (above), same cost. About 2.1 M parameters, 8.6 MB fp32 ONNX in three graphs (Conv,
  ConvTranspose, GRU, Einsum), which burn-onnx 0.22 turns into code that compiles (not run); around them a port of
  libDF's DSP (STFT 960 / 480, ERB and complex features with running norms, the deep filter), or the `deep_filter`
  crate with tract as a dependency. Neither removes wind alone: both are speech denoisers.
- [x] **Wind filter** (2026-11-29, `target/windf-scratch`). `media::wind`, plain DSP (no model), before RNNoise: a
  fixed low cut (4th order, 80 Hz) and, while a gust outweighs the voice band (its excess over the 2 s floor below
  100 Hz against 300–3000 Hz), the bands under 600 Hz taken back down to their floor + 3 dB. 40 ms STFT every 10 ms,
  30 ms late, RTF 0.0018; it subtracts what it removes, so strength 0 is the input and the voice band passes untouched;
  the strength scales the dB (RNNoise's mixes linearly). The Export screen's Audio row, the editor's sound settings
  (project `"wind"`), `export::Edit::wind`, the MCP `export`'s `wind` (catalog: wind). Off by default. Rides with the
  cage (46 clips): −14…−19 dB below 100 Hz, −1…−2 dB at 100–300 Hz, voice band −0.1…−0.2 dB (speech frames −0.04 dB),
  nothing above 3.4 kHz, where RNNoise takes 30–45 dB off everything. Synthetic brown-noise gusts over LibriSpeech at
  −5…+10 dB: SI-SDR +4.4…+7.4 dB, PESQ kept; in front of RNNoise −0.5…−1.2 dB SI-SDR on gusty wind at strength 1,
  nothing at 0.5. Listening snippets in `target/windf-scratch/listen`. Open: a voice whose fundamental is under 100 Hz
  can feed the gust detector (not seen on the speech at hand); everything under 80 Hz goes (engines, music bass); a
  filtered export re-encodes the AAC instead of copying it. By ear (the user, 2026-11-29): RNNoise at strength 1
  cuts away many words of the talking in 910 (background chatter, a hard case; heard after the wind filter).
  The wind filter alone sounded right to the user on 693's windiest stretch (2026-04-29 ride, with the cage).
- [x] **Remembered export settings** (the user, 2026-11-29: "default it to off, but remember the last setting the user
  did"; `target/sticky-scratch`). The Export screen remembers every option the user sets there across starts
  (`export.<key>` lines in `<config>/x5desk/settings`); each clip still brings its range, view, subject and the player's
  stabilisation (the view is in that frame), and its blur preview adds to the user's blur. New editor projects start
  with the wind filter and denoise last set in the sound settings (`editor.wind`, `editor.denoise`). The first time, the
  built-in defaults: wind filter and denoise off. Picking Settings' default export preset applies its format now and is
  remembered with the rest. The MCP export and test hooks are unaffected (hooks: `prefs=`, `xset=`). The export folder
  picked last is remembered too (`export_dest`; at start only while it is a directory, else the default: an unplugged
  disk's path isn't made again).
- [ ] **Wind: cage-less rides, the default, option 2.** First cage-less rides (2026-12-02, 18 min, `target/windr-scratch`;
  the user: no talking, no cage, and the camera's wind reduction on its strongest setting, as on every earlier ride):
  trailer audio mode 9 as on every earlier file and no field records the level. Outdoors a
  broadband rumble under 100 Hz holds most of the energy, standing still as much as riding, near the caged rides'
  level (per-second median −22 against −19…−20 dBFS). Wind filter at strength 1 (`realeval.py` measures per
  stretch): −11…−14 dB below 100 Hz riding, −10…−13 standing, −0.5…−2.3 dB at 100–300 Hz, voice band −0.1…−0.5 dB,
  nothing above 3.4 kHz, 3–5.5 LU quieter; the fixed low cut does most of it (20–50 Hz −15…−21 dB alone), the gust
  part adds 1–3 dB. Without wind (indoors) it acts as an 80 Hz high-pass (voice band −0.2 dB). RNNoise 1: voice band
  −24…−33 dB, near silence. Snippets (original, wind 1, wind 0.5): `target/windr-scratch/listen`. Left: the default
  (on at strength 1 if they sound right to the user); recordings with the camera's wind reduction off (each audio
  setting's mode; stereo L ≠ R?), with talking and a caged stretch; option 2, RNNoise retrained to remove wind and
  keep everything else (same code, new weights; X5 wind-only takes mixed with speech and ambience under licences the
  user accepts; candidates and licences in the windr report), scored against the filter on the same clips.
- [x] **Forward view.** `stab::Lock::Forward`, "Forward" beside the locks in the player, the Export screen, the
  editor and the MCP's `stabilisation` (`forward`, catalog and docs); auto edit's framer looks along it where no
  subject wins (`track::Framer::ahead`: none yet, or the subject gone for `GONE`). The direction of travel from the
  focus of expansion of the image motion the gyro leaves: `export::flow` stitches a frame every 1/15 s 1024 wide with
  the gyro's rotation out and tracks its corners between 10° and 160° polar (`stab::vis`); `stab::fwd::fit` fits the
  translation per pair (RANSAC over the great-circle constraint t · (a × b) = 0 with the expansion's sign, then least
  squares on the inliers); features without parallax (under 0.09°: sky, far scenery) or that keep their place
  relative to the camera body (the rider, the scooter) don't vote, moving objects are outliers. `fwd::yaws` smooths it
  on the circle (Gaussian, robustly reweighted; σ the smoothing setting, at least 0.25 s); below walking pace (speed
  over camera height under 0.3/s, from the ground features; v606 walking 0.4–0.6, standing 0.03–0.2) the horizon
  lock's heading turned by the travel's usual offset from it (±2 s around the stop), faded over 1 s at the edges. The
  analysis is kept per file for the process (`export::travel`): the player runs it on its worker (the line counts the
  frames; leaving the mode stops it), the Export screen before the privacy pass, auto edit before its detections, a
  job's plan otherwise (MCP). Measured (`crates/export/tests/forward.rs`; figures by
  `target/forward-scratch/py/measure.py`, `sigma.py`): on eight rides of five days (scooter stem mount: the camera's
  heading is the travel's plus steering) the travel runs 12.3–13.9° off the camera's heading (9.5° on 03-11),
  per pair 0.7–1.6° (median) from that, over 10° on 0–1.7 % of travelling pairs; at σ 0.5 s the view stays within
  2.6–6.7° (p95) of camera + offset on straight stretches, with 1.4–3.4 °/s of heading jitter there against the horizon
  lock's 1.7–2.8 (smoother on 7 of 8), and no lag (yaw-rate cross-correlation 0 ± 50 ms). σ 0.25 / 0.5 / 0.75 / 1 s:
  jitter 3.2 / 2.0 / 1.6 / 1.4 °/s, turns rounded by 1.6 / 3.1 / 6.6 / 12.0° (p95); 0.5 s (the default) is the knee.
  v606 travels 61 % of the time (standing before 5 s and after 26 s), v627 and v635 never. Contact sheets (forward view
  over the horizon lock's every 3 s, the raw travel as a red ring):
  `worktable:/archive/x5desk/measurements/forward-scratch/out/*_forward.jpg`; the
  roads' and paths' vanishing points sit at the forward view's centre. Cost on the Radeon 8060S: 27–38 s a minute of
  footage, the decoding alone 34 (2048 wide: 116–184 s, no better). GPS: none of the 11 clips has a GPS record
  (record 7, 0 bytes), so no course over ground is used. Open: no helmet clip to try; the vendor's AI Forward not
  compared; on 738 the road's vanishing point, where the travel sits, drifts from 13° above to 13° below the horizon:
  the gravity estimate's tilt (`Track::new`, branch `level-check`), which the forward view inherits as every lock
  does; the travel's elevation on roads could check the level.
- [x] **Highlight marks in auto edit.** Marks set while recording (Capture's highlight mark, the phone app's, the
  camera's button) in trailer record 10 become highlights auto edit always keeps, and show as yellow ticks on the seek
  bar and on the editor's clips (in each clip's source time, `Timeline::from_track`; freeze frames get none). Read once
  per file: `effects::Clip::marks`, the player's trailer, `deck::Info::marks` (the proxy's trailer carries the main
  file's marks). `Scorer::pick` (2026-11-29): a 2 s core centred on each mark on the 0.5 s grid, the mark at least
  0.75 s inside; marks under 3 s apart share one. The cores are paid from the duration asked for first, then each
  grows by the score as the other highlights do, best first and 1 s off the other cores, then the score's own
  highlights fill what is left; marks that alone need more than asked keep 2 s each. `fit` ends a marked highlight no
  earlier than `AFTER` 0.5 s past its last mark; a start only moves earlier. Without marks: main's picks bit for bit
  (`track::tests::marks`), and the auto edit timelines of v635, v606 and v627 the same as ae78b0b's on the Radeon; the
  two marked clips keep each mark (`ai::tests::auto_marked`, `X5_MARKED`). The MCP reports no highlights. The user
  kept the 2 s core, `AFTER` and marks past the duration asked for (2026-11-29). Open: marks
  on footage with content (the marked clips are dark; growth around a mark is tested on synthetic scores only), other
  frame rates and modes, recordings split into several files. Record 10 confirmed on the X5 (2026-11-29, fw v1.13.21,
  two marked 8K30 clips; `target/cam-scratch/logs/marks.txt`): blocks of `u8 kind, u32 count, items`, kind 1 the marks (i64 µs on the clock of #24 `first_frame`), kinds 2–18
  empty; unmarked files carry the 35-byte empty record. A mark lands on the 30 fps grid (frame 0 + n × 33 333 µs),
  about 0.7 s before its request arrives, whatever ms the request names; the app applies no trim to marks. Read:
  `Trailer::marks` (s from frame 0) for local files, `GET_FILE_EXTRA` 10 (the record byte for byte; the LRV carries it
  too) and `insv::marks` less #24 for files still on the camera. The app makes each mark a ±1-frame highlight that its
  auto clip grows. Open: other frame rates and modes (LOOP, HDR, TimeShift). No X5 file holds records 18 / 26 yet
  (Camera: "Unconfirmed on X5 firmware").
- [x] **Overtakes.** Vehicles overtaking within metres (the vendor's Overtaker): `track::Framer::passes` on the
  detections of the one pass auto framing and auto edit share (`ai::scan`, no second detection loop), in the travel's
  frame (`Framer::fwd`: the forward view's level poses turned into the pass's stitch frame; `ahead` is its centre).
  Vehicle boxes (bicycle, car, motorcycle, bus, truck; a box whose centre lies inside a wider one's on the same side is
  part of it, cut at a tile's edge) are linked into tracks of their own, any vehicle class, on one side: the box
  nearest where the last motion puts the track, within 1.5× of its lateral distance (the box's lower edge on the
  ground, in camera heights; the median of its last three); a track unseen for more than 2 key frames ends (the
  framer's tracklets, per class and by angle only, hop from a passing car onto the parked one it crosses). An
  overtake is a track going from the rear quarter (within 45° of straight behind) to the front one, its median
  lateral distance between them 3 camera heights or less, at 12 camera heights a second or slower (the median rate of
  the cotangent of its azimuth, on the ground along / lateral distance, by that distance), within 8 s; a vehicle seen
  twice passes once. `Pass`: its frames (last behind, first ahead, abeam), side, distance, the track's detections.
  Parked cars cannot do that (they only ever go front to rear), so an overtake needs no speed. We-pass events are not
  counted: from the same rate, the lateral distance and our speed over the camera's height (`stab::fwd::Est::ground`)
  a parked car's speed came out at −0.2 to 0.5 of ours (0.2–0.5 along a close row parked at an angle), the ground
  speed's per-pair estimates are bimodal (a low median made parked cars look oncoming), and no moving vehicle we
  passed turned up to set a threshold against. Auto edit: `Sig::Pass`, 1 over each pass's span, weight 0.2 with the
  other four scaled by 0.8 (their ratios kept: a clip without passes gets the same picks). Effects: Passing Vehicle, an
  editing preset (`effects::cut::passing`: keys on every detection of the vehicle at a fixed field of view, 80° by
  default, as fitting its height would zoom from a few degrees to over 100), offered (enabled in the list) once the
  player's Auto framing run on the clip (`ai::Track::passes`, `Library::framing`) found one: a Vehicle list, the range
  its pass and a second either side, the run's stabilisation. Measured on all 36 scooter rides (five days, 35 min,
  60 fps, horizon lock; dumps, contact sheets and scripts in `target/wind-scratch/overtake`): 7 overtakes, 2026-03-11
  one (night), 04-16 two, 04-29 four (691 one, 693 three), 03-04 (night) and 04-13 none; by eye all 7 true (cars and
  vans overtaking on the left 1.8–2.8 camera heights away in 1.2–5.0 s, one a van creeping past in queued traffic).
  Left out by the rules: a track hopping along a parked row (743, "passing" at 39 camera heights a second), a moped
  that waited 30 s beside us at the lights (669). Within 6 camera heights 8 more (cars in the next lane, 3.1–6.0
  away): the 7 viewed true. Misses, from sheets of a frame a second (the band from +35° to −55°, the travel in the
  middle): 738 none of 2, 692 none (no overtake), 693 2 of 5 (a coach bus and a van passing within about a metre while
  we waited: the bus unseen abeam for 1.2 s, the van's boxes broke into parts whose distances jumped by over 1.5×).
  The detector misses close vehicles: of the tracks of vehicles within 3 camera heights that come onto the side from
  the front quarter, 25 of 49 on the left reach the rear one (most lost 45–80° off the travel), 7 of 217 on the right,
  where the rider's legs hide the right rear (about +100° to +170° on the stem mount): overtakes on the right are not
  seen. Auto edit with and without the signal (30 % of the ride): 738 adds the second overtake (the first was in
  already), 691 and 03-11 718 cover theirs (691 half before), 693 keeps one of three (its 18 s are full: the other
  two lose to its start); 717 (none) picks the same. Cost: 0.06–2.6 ms a ride in release (median 1.1 ms), nothing
  beside the pass's ~60 s a minute. Tried and dropped: crossing abeam on the framer's tracklets (9 events on 717 alone,
  all parked cars or hops), a speed share for we-pass events (above). Tests: `track::tests::passes` (synthetic:
  overtaking on the left past a parked row and on the right; a parked row, a car we pass, oncoming, 5 away, waiting
  8 s beside us; two classes pass once; nothing without the travel's frame), `track::tests::pass_signal`,
  `lab::tests::table` and `presets_v635` (Passing Vehicle's range and keys), `ai::tests::overtakes_ride` (738's two;
  `X5_RIDES`). Open: overtakes on the right; very close big vehicles; 3 camera heights or 6 (the next lane); Passing
  Vehicle needs the player's Auto framing run first; the GUI (the list entry, the Vehicle list) untested by hand.
- [x] **Music in auto edit.** The editor's Media panel picks it (Auto edit music: Choose…, the editor's music
  formats; the player's Auto edit uses it too; not in the MCP, which has no auto edit). It plays from its start under
  the highlights as the timeline's music, gain 1 and ducked as the editor's import puts it on (`edit::Music`, the
  editor's mixer path); appended to a timeline with clips it moves with them and replaces the timeline's. Each cut,
  the edit's end too, moves onto a beat (`track::fit`): in turn each highlight's end to the beat, on a whole frame,
  that its length reaches (at least 1 s, at most its scored span `Highlight::lo..hi`: on while the score stays at the
  median, at most halfway to its neighbours), nearest in beat periods less 0.4 per rms of the beat's bass strength (up
  to 2); it ends earlier, or later and past its span's end starts earlier. Without music nothing changed. The editor
  fades no music (its mixer stops it at the timeline's end), so the music stops there, on a beat. Beats
  (`media::beat`, after Ellis 2007, no model): mean positive flux of a 40-band log mel spectrum (32 ms Hann, 4 ms hop
  at 48 kHz on crate media's FFT, floored 80 dB under the peak), high-passed at 0.4 Hz; the tempo from its
  autocorrelation under a log-Gaussian prior (120 BPM, 1.4 octaves) plus half its double's (TPS2), 40–240 BPM;
  Ellis's dynamic programme (α 100, predecessors p/2 to 2p back), weak beats at the ends dropped; a beat's strength
  is the envelope of the four bass bands (to 200 Hz). Measured on synthetic tracks only (`beat::tests`; no music on
  this machine, none in git), 39 of 30 s at 70–180 BPM (click tracks in noise; kick, snare, hi-hat, bass, a melody and
  a chord pad in noise at −30 dB, straight and swung; three after 4 s of silence): F-measure (±70 ms) clicks 0.999
  (min 0.990), drums 0.973, swung 0.968; tempo right on 37, an octave low on 2 (drums and swung at 180 → 90 BPM, F
  0.657), no 3:2 or other error; beats 0 ms (clicks) and 4 ms (drums) late on average. The bass strength puts beats 1
  and 3 (kick) over 2 and 4 (snare) in 111 of 184 bars (median ratio 2.2), all bands the backbeat (0 of 184, 0.43):
  cuts lean to the kick's beats, downbeat-ish only where the kick falls on 1 and 3. Real music: unverified. Cost: the
  39 tracks, synthesis included, in 4.8 s on one core. Tests: `track::tests::beats` (every cut within a frame of a
  beat at 70 / 120 / 180 BPM, 30 and 29.97 fps; clips inside their spans, 1 s or longer; the total within a period
  per clip), `ai::tests::auto_v635_music` (v635 to a 100 BPM drum loop: its cut 4.9 ms off a beat),
  `editor::tests::put_music`. Open: a music fade at the edit's end (the editor has none); appended to a timeline at
  another frame rate than the clip's, each clip's frame rounding can move the cuts after it by up to half a frame.
- [x] **Auto framing for a whole clip.** `ai::Track::framing`: auto edit's pass (`ai::scan`, factored out of
  `Auto::run`, one detection loop for both: the direction of travel, then YOLOX over the sphere every 10th frame into
  `track::Framer`, the forward view as its `ahead`) over the whole clip, the framer's path as a tracking run of its
  own (`Track::auto`: from frame 0, no samples), so it reaches subject tracking's three consumers through the same
  mechanism: the player's Auto framing tick beside Track a subject (the analysis on the first tick, its progress on the
  view, kept while the clip is open: unticked and ticked again it follows at once; one follow view at a time, a drag
  on the view ends it); the follow view a flat export takes (Export screen: `autoframe_` name, "framed automatically";
  MCP `export`'s `auto_framing`, flat only, catalog and docs: the agents' lanes run the pass in the job's `pre` with
  the models held per frame, `autoframe_` name); the editor's Auto framing (Reframe tab, beside Track a subject): keys
  every 0.5 s over the whole clip at the playhead, one undo step. Like tracking's, the follow view and the keys take
  the path's direction and keep the view's field of view, roll and projection; the framer's own field of view (subject
  height to 45 %, 60–110°: 60° on the forward view) is unused. Nothing changes without it. The framer, fixed after a
  first measurement that framed the rider's legs for a whole ride and never showed the forward view (contact sheets
  `out/*.sheet-before.jpg`): the camera's carrier is never a subject (`Framer::carriers`, on the camera body's frame
  `Framer::body`: the stitch rotations). A seed is fixed to the body (median over its detections of the rms angle of
  its body-frame directions within a second, 25° at most) for 2 s and 40° below the horizon (median: the hand on the
  stick, the scooter's parts, −42° to −58° at 1–9°) or, mostly seen travelling, 40° tall (median: the rider's legs and
  torso, 46–97° at 1–22°) or 20° tall where people are seen in the body frame (within 15°) in 20 % of the ride's
  travelling keys (the rider's head: 26–60 %; the cyclist at a crossing and a walking companion: 10–15 %); standing,
  someone close is not told from the carrier. A close tracklet, or a travelling fixed one 20° tall, within 30° of a
  person's seed is the carrier too (the rider's detections hop between legs, hands, torso and head), and so is a close
  detection there (a cyclist's tracklet that hopped onto the rider). People filmed on purpose are 15–33° tall at −14°
  to −32°: none is dropped on v606, v627, v635 (dropped there: the selfie operator, low, its hands, a bench, an arm
  taken for a refrigerator). While travelling (30 % of the travel estimates within 2 s moving, `stab::fwd::moving`) a
  challenger earns the view over the direction of travel only as a person or animal 20° tall (about 5 m away) at every
  detection for 1.5 s; the subject stays while 10° tall; once the forward view is back the next one earns it afresh;
  standing, as before. The view turns at most 40 °/s from the switch on (a still scene crosses a 100° view in 2.5 s):
  a hand-over of 90° arrives 2.3 s after the switch, of 180° 4.5 s (before: about 1 s, the σ 0.6 s smoothing alone, at
  up to 84–110 °/s). Measured (Radeon 8060S, release; `target/wind-scratch/framing`: `logs/measure-release-*.log`
  before, `logs/measure-final.log` after, sheets `out/*.sheet.jpg`, a frame of the flat view at 100° every 1/20 of the
  clip, FORWARD / SUBJECT marked, the old ones of the first five beside as `*.sheet-before.jpg`; the measuring test in
  `scripts/framing_measure.rs`, the dumps and the lab the criterion came from in `dump/`, `scripts/framing_dump.rs`,
  `scripts/track_tests_with_lab.rs`): cost 50–52 s a minute of 30 fps footage (v606, v627, v635: the travel 25–27, the
  detections 24–25) and 59–64 s at 60 fps (rides 717, 670, 738, 692 of 2026-04-13, 03-04, 04-16, 04-29: 30–35 and
  29–31; the decode runs every frame, the detector every 10th, so twice at 60 fps), the models' first load 4–9 s more,
  the carrier test nothing measurable; the test profile (opt-level 0) is 3.7–6.2 times slower in the travel. Before →
  after, forward share, hand-overs, mean / p95 / max turn (°/s): v635 0 → 0 %, 1 → 1,
  6.4 / 9.4 / 9.4 → 5.6 / 9.4 / 9.4; v627 0 → 0 %, 3 → 2, 17.2 / 71.5 / 110 → 12.5 / 39.0 / 39.1; v606 0 → 33 %,
  4 → 5, 21.6 / 61.4 / 84.4 → 15.7 / 36.1 / 39.3; 717 0 → 100 %, 8 → 0, 7.3 / 32.0 / 43.4 → 0.1 / 1.2 / 1.7; 670
  0 → 62 %, 11 → 2, 11.9 / 40.4 / 84.4 → 5.8 / 37.6 / 39.7; 738 0 → 100 %, 6 → 0, 7.0 / 31.8 / 39.8 → 0.1 / 0.0 / 1.7;
  692 0 → 100 %, 10 → 0, 10.0 / 40.4 / 92.3 → 0.4 / 2.1 / 6.5; jitter (rms of the angular velocity off its 1 s mean,
  1 s clear of hand-overs) 0.04–0.96 °/s. Who wins: v606 the people walking with the camera (0–15.7 s), the forward
  view while walking on (15.7–26 s, where a woman a few degrees tall far off won before), people far off standing at
  the end as before; v627 the three people standing about, no longer the operator crouching at the end; v635 as
  before; 670 the forward view but for the cyclist waiting at the crossing (16–38.9 s, 37° tall, the rider standing
  too); 717, 738, 692 the forward view all ride (no one else near: checked on lens frames). Tests:
  `track::tests::framing` (expectations changed where the cap is meant: its turns at most 40 °/s, were under 80; the
  person 114° away for 3 s is neared within 7.3°, framed before; the A-to-B scene runs 12 s so B is reached),
  `track::tests::framing_ride` (a ride: the rider and its bag fixed to the body never win, the view looks ahead; a
  person 8° tall far off does not earn the view, one 30° tall passing does from 1.5 s after it came until a second
  after it went; standing the far one wins; without the body frame the rider wins), `ai::tests::framing_v635` (the
  path covers the clip, at most 9.4 °/s there; keys span it), `export::tests::follow_framing` (the followed export's
  first frame is the path's view's to the bit, 79.7 off the unframed one per channel), `export::tests::player_spec`,
  `editor::tests::auto_framing` (13 keys over 0–5.81 s on the path), `export::agent::tests::auto_framing_run` (refused
  on a lens pair and without burn; the pass on the lane, 30 frames, frame 0 77.7 off the fixed view's), mcp's argument
  tests; auto edit's (`ai::tests::auto_v635`, `auto_v635_music`) pass unchanged. Open: a companion riding alongside at
  one place for a fifth of a ride would be taken for the carrier, and standing a person posing close is kept (both
  look like the carrier in the body frame); standing, tiny far people still win (v606's end, as before); a hand-over
  pans over the rider when it sits between (670 at 39 s); a subject 90° or more away for a few seconds is barely
  reached at 40 °/s; the editor analyses the clip's whole file, not its span; the player's forward view and auto
  framing run the travel twice when started together (`export::travel` keeps a finished one only); the GUI paths (the
  tick, the button, the labels) are untested by hand.
- [x] **Pick by click.** The detector's people and animals boxed on the paused frame, a click starting subject
  tracking (the vendor's Identify Tracking Targets). With tracking armed (the toggle now in every view; drawing a box
  stays the perspective view's) and the player paused, `ai::pick` finds the frame's people and animals (`track::alive`)
  over `track::sphere()` on a thread of its own, as the privacy preview does, keyed by frame and stabilisation; they
  show as yellow boxes in any projection (`ai::outline`: each side a great circle through the preview's projection,
  `export::proj` / `px`, cut where it leaves the view, on both sides of the equirect's edge; tracking's own box now
  shows in every view too). A click (`export::ray`, the preview's ray, moved out of the export tests) takes the
  smallest box that holds it (`track::at`, `Ai::pick`'s rule, now people and animals only) and starts the run
  through `Player::track` as a drawn box does (its class known, the run skips the class detection); off the boxes
  `Ai::pick` searches crops of 90° and 30° around the click. A boxed subject is taken as shown, not searched again:
  on v627's frame 300 `Ai::pick` at the box of the woman close by returned a 65° box over her and the camera's
  carrier down to the nadir (its 90° crop reaches into the zone the sphere keeps out of), IoU 0.40 against her box;
  elsewhere it refines the box (0.62–0.83, the sphere's box of a close person often cut at the hips).
  `player::tests::pick` (v606 frame 0; `X5_PICK` for more): a person or more found, a click on the biggest person's
  box centre starts a run from that frame whose first box is that box (IoU 1.000), `Ai::pick`'s there printed; the
  views with the boxes into `X5_FIXTURES`. Run on v606 0 and 450, v627 300, v635 90, the ride 2026-03-04 `_670`
  1500, `_631` 3000 and `_605` 900 (Radeon 8060S, test profile): all pass in 28 s, the boxes in 0.4–1.4 s after the
  seek (6.3 s with the models' load), sitting on their subjects in perspective, Panini, equirect (also across its
  edge), tiny planet and a view on the box nearest a pole
  (`worktable:/archive/x5desk/measurements/forward-scratch/pick/fx`). Open: people below
  about −63° (the companion beside the camera, the carrier) are never boxed, as the sphere leaves the nadir out; the
  carrier is boxed like anyone (the ride's rider, and at 0.51 what looks like the rider's arm and gear); the click
  itself and the drawing through egui are untested by hand.
- [x] **Seam flow while playing.** The player's RAFT seam (a checkbox by Proxy, on by default; paused frames and exports
  unchanged) draws played frames from the lenses through a flow stitcher's flow (`player::Seam`, `Preview::seam`): RAFT
  runs on a worker of its own on the belt that a new frame's draw records whenever the worker is idle, the flow held
  until the next run's lands, the decline rule judging each run. A late or dropped frame doubles the least frames
  between runs (64 on time take one off); past a second's frames RAFT stops for that source (template seam, a note). On
  the Radeon 8060S a run takes 75–90 ms, mostly burn recording on the worker's CPU, so it runs every 3.2 frames at 30
  fps and every 5 at 60 fps and lands about as many frames after its frame. That takes burn submitting at most 4 kernels
  a command buffer (`stitch::attach`; cubecl's default 32): beside a run, a 1920 × 1080 draw waited up to 30 ms (16
  kernels: 22, 8: 14, 4: 9, 1: 3.9 ms) and the run took 74.7 ms (75.0, 75.4, 80.1, 87.7). Headless playback
  (`player::verify::seam_cost`, ignored: frames taken on the wall clock at the clip's rate, drawn at 1920 × 1080, due to
  GPU done, 15 s), v606 (3840², 30 fps): template p50 0.7 ms, max 2.1; RAFT with 32 kernels 223 of 420 frames over 16.7
  ms (p50 17), a run every 10th frame still one each; with 4: p50 3.3, max 6.1 ms. Rides 2026-04-13 `_717` and 03-04
  `_670` (2880², 60 fps): 32 kernels 551 of 840 frames over 16.7 ms (`_717`), 4 kernels max 5.9 and 6.1 ms. No frame
  dropped, none over 8.3 ms with 4. A RAFT export (v635 5760 Main 10) 12.70 fps with 32 kernels, 12.32 and 12.42 with 4
  (8: 11.94: run to run noise), its video the same (MD5). Quality (`seam_score`'s measures on the flows the player
  draws, 60 frames after 20 of warm-up, two windows a clip; rides at 60 fps; `seam_hold` in
  `target/forward-scratch/play/harness`), seam: template / RAFT every frame / every 3rd held, landing 3 frames late (the
  player at 30 fps) / every 5th landing 6 late (60 fps), and wobble of the last three: v606 (walking, 1.2° a frame) 9.09
  / 5.77 / 6.16 / 6.39, 0.378 / 0.178 / 0.131; v635 12.95 / 8.11 / 8.20 / 8.31, 0.402 / 0.167 / 0.111; v627 (night) 5.16
  / 3.85 / 3.97 / 3.99, 0.214 / 0.091 / 0.057; `_717` 73.2 / 65.0 / 65.5 / 66.7, 1.83 / 0.84 / 0.51; `_670` 20.5 / 17.1
  / 17.3 / 17.3, 1.30 / 0.51 / 0.30. Held at the player's pace the seam stays within 0.7–6.7 % of RAFT on every frame
  (60 fps: 1.3–10.9 %) and 11–37 % under the template (9–36 %), every 10th frame still 6–35 % under; the wobble halves
  (a step every 3rd frame, none between). Also tried at every 3rd landing 3 late: carried by the gyro's turn, smoothed
  over time as per frame (1 − 0.7ⁿ) and extrapolated from the last two runs came within 2 % of holding on the seam at
  1.3–2.6× its wobble; interpolated, one run late, lost on both. Tests: `player::tests::seam_static` (v635's frame 0
  again and again: the flow drawn at every frame is a fresh run's), `seam_option` (off: a played frame is the template
  preview's picture, on: the flow's), stitch `seam_held` (v606: within 10 % of RAFT on every frame, 25 % under the
  template, less wobble). Not verified: playback in the window (vsync, egui's paint, the compositor); a GPU slower than
  the 8060S, where the pacing should give up.
- [x] **Frame grab denoise.** Stills from video (the player's and the Export screen's grabs, the MCP `render_still`)
  get non-local means in crate fx (`fx::Nlm`; `export::Enc::Jpeg`'s strength) on the stitched frame, before the
  effects and the JPEG encoder; videos and photos are not filtered (the camera processes photos itself; `Keep::photo`
  could take it the same way). RGB averaged with weights from 7 × 7 luma patches over a 15 × 15 search, h scaled by
  the frame's own noise: g = the 10th percentile of a 5 × 5 patch's mean squared luma difference 4 px away (mid-tone
  patches every 4 px), h² = (4·strength)²·max(g² − (1.5/255)², 0). Strength 0.5 by default: the Export screen's Grabs
  row (the player's grab takes it too), the MCP's `noise_reduction` (0–1; catalog: still.noise_reduction). Scored
  against the temporal mean of 6–27 frames from other GOPs of a standing stretch, each aligned onto the grabbed frame
  per 320² tile, on static pixels (night: 670 at a red light 17–33 s, v627 handheld; day: 689 standing 41–59 s; indoor
  v635), 5760 and 7680 wide: night +0.9…1.7 dB PSNR at 0.5 (at 1: +1.5…2.2), the reference's edge gradient kept
  92–98 % (1: 70–92 %), texture 81–93 % (1: 50–78 %); day and indoor bit-identical at any strength (g 0.8–1.4/255
  under the knee, night 2.7–4.9; without the knee day texture lost 23 % at the default). 7 × 7 patches and a 15 × 15
  search beat 3, 5, 9 and 9, 21 at the same detail kept, a search every 2nd pixel lost 13 % of the edges; a separate,
  stronger chroma filter and a two-scale filter came within 0.2 dB. Night noise is blotchy and correlated over
  several pixels, mostly luma (σ 2.5 against chroma's 0.9/255 on flat night pixels); all our footage is 8-bit HEVC,
  no 10-bit clip to try. Cost on the Radeon 8060S: 99 ms at 5760 × 2880, 175 at 7680 × 3840, 12 at 1920 × 1080, 51
  at 3840 × 2160; 4–7 ms under the knee. Contact sheets (100 % crops: input, 0.5, 1 or on day the filter without
  the knee, the temporal mean):
  `worktable:/archive/x5desk/measurements/forward-scratch/grab/out/{night_n670_5760,night_v627_7680,day_d689_5760}.jpg`.
  Not compared with the vendor's own still denoise.
- [x] **New Sky.** An Effects pass (`effects::Sky`, the screen's New Sky, key `sky`: preview and 360 export; the MCP
  lists it with the effects agents can't run yet): EfficientViT-seg B1 trained on ADE20K by MIT HAN Lab
  (weights and code Apache-2.0; ADE20K's images for non-commercial research and education, its ImageNet pre-training
  likewise; 4.8 M parameters, 18.4 MB in git; exported by `models/efficientvit.py`, which writes the network out after
  the authors' code instead of running it; `effects/models/README`) on six 384² tiles of 120° at pitch 35° fixed to the
  world (`Clip::world`: the stitch pose and the gyro), the softmax's sky into a 1024 × 512 equirect of the world mixed
  into the last (half-life 0.1 s), its edge fitted to each frame by a guided filter with the frame's colour as its guide
  (the probability steepened threefold about ½, 21 × 21 mask pixels, applied to the frame's own pixels); from 30° under
  the horizon down (below the tiles) the frame is untouched to the bit. In its place a picked 360 picture (JPEG,
  `.insp`, PNG; 2:1) or one of two gradients made in code (Clear, Dusk), sampled at the world direction so it stays put
  as the camera turns (`sky_world`: a band where the heading puts it, within 1 px at 2048, over a 7.3° turn), its colour
  moved per channel towards the replaced sky's mean (Match the scene, 0.6 by default, smoothed over 1 s; a night keeps a
  dark sky). Frame k's network runs at frame k + 1 (the hook's frame exists only in its encoder): the maker stitches the
  range's first frame and pushes it once before the job. Tiles (chosen with SegFormer-B0 on onnxruntime): six of 100°
  and one on the zenith read a featureless overcast or night zenith as 0.3–0.5 sky, tiles of 120° see the horizon in
  each; 384² against 512² IoU 0.96–0.99 on the day frames with sky. SegFormer-B0 (NVIDIA's weights) was the first
  network, dropped for its licence ("for research or evaluation purposes only"); against its masks (15 frames, upper
  hemisphere, over ½) B1's agree at IoU 0.91–0.98 by day, see less at night (714 0.12 against 0.19) and miss the
  overexposed far end of a bridge; EfficientViT-seg B2 finds those (714 0.30) at 51 ms a frame and 58 MB, the Cityscapes
  models lose the night skies. Against onnxruntime 4.1e-6 of sky probability; the export against PyTorch, logits within
  3.3e-4 (the authors' own code not run). Cost on the Radeon 8060S: 20 / 22 / 24 ms a frame at 2048 / 3840 / 5760, an
  export at 3840 43–45 fps (SegFormer-B0: 56 ms, 17.8 fps); about 0.45 GB of GPU memory at 5760. The mask's sky share of
  the upper hemisphere (solid angle): v606 the gate under a blue sky 0.45, v627 at night 0.71, v635 indoors under a
  glass dome 0.04; rides 717 overcast 0.43 and under a bridge 0.00, 738 0.42, 689 0.53, at night 670 0.15 and 714 0.14
  (night masks soft). Flicker on still stretches (v627 at night, 689 stopped by day): the mask's change a frame where it
  is 0.05–0.95 0.0038 / 0.0045 unsmoothed, 0.0010 / 0.0014 smoothed, the share crossing ½ 0.06 / 0.10 % → 0.02 / 0.04 %.
  Tests: `sky::tests::vs_onnxruntime`, shot `sky_footage` (expected shares, the ground kept, the sky changed),
  `sky_flicker`, `sky_export`, `sky_world`, app `lab::tests::preview_sky` (a picked JPEG; one not 2:1 refused).
  Pictures: `target/wind-scratch/sky/out`. Open: thin things the network calls sky are replaced (lamp posts,
  traffic-light poles, wires, a sign; B1's output is an eighth of its input, and a lamp post SegFormer left faint is
  gone); a tree where the network's edge is off by a degree or two gets a veil; street lamps at night a halo; night
  skies, the far end of a bridge and the glass dome only in part or not at all; on a ride the mask is a frame late
  before the filter snaps it to the picture; the colour match is a ratio of means (no sun, the ground not relit); the
  picked picture faces the first frame's heading (no control); a large panorama is sampled without mips.
- [x] **Library search.** The Library's Files panel: Search pictures ranks the recordings of the Recent and Downloaded
  lists by how well their pictures match the words (best first, the match beside each); a tag filter (Any tag, night,
  ride, road, city, forest, water, snow, indoor, people); each recording's tags beside it, ≈ on a near-duplicate
  (hover: of which). TinyCLIP ViT-39M/16 Text-19M (`track::search`; Microsoft, MIT; trained on YFCC-15M, Creative
  Commons photos, some of them non-commercial, distilled from OpenCLIP ViT-B/16 on LAION-2B; models/README), the
  onnx-community export cut into its two towers with the weights stored as int8 (`models/q8.py`: 39.2 + 45.1 MB
  embedded; embeddings within a cosine of 0.9989 of float32), through burn-onnx like the other networks; CLIP's
  byte-level BPE in Rust from OpenAI's merges (`models/clip_merges.txt`, MIT): no new dependency. A recording is 8
  sync frames at the middles of equal parts, each stitched level (horizon lock, no smoothing) 2048 wide, its two
  equirect halves squeezed into 224² by the crop pass (`crop.wgsl` now also cuts equirect windows), the 16 pictures
  averaged; a query scores by its cosine with that mean. Tags: a prompt per tag against "a photo", with a margin each
  (`find::TAGS`); near-duplicates: every frame of either clip has one in the other at 0.94 (a clip standing still
  scores 0.95–0.98 against itself at other moments, one on the move 0.73–0.92, the next minute of a ride 0.89 at
  most). The search starts on the first use of the box or the filter (`library/find.rs`): a worker of its own embeds
  the lists' recordings one at a time on the app's models, a query first, and keeps them in `<cache>/x5desk/search`
  (32 kB a recording, by path, size and time). Measured on 46 clips (the samples, 7 walks and indoor clips, 36 ride
  minutes) with 11 queries labelled by eye (models/README): mean average precision 0.938 in the app (0.953 for the
  float32 model under onnxruntime); TinyCLIP ViT-8M/16 (the only one that fits in float16 under 50 MB a file) 0.829,
  ViT-40M/32 0.846, ViT-61M/32 0.864; SigLIP B/16 (Apache-2.0, 400 MB in float16) 0.911; four horizon views instead of
  the halves about 0.13 worse (models/README), the best picture instead of the mean 0.863 (onnxruntime). Tags on those
  clips, none wrong: night 18 of 18, ride 36 of 36, water 2 of 2 (the zoo hall and the sea lion pool), indoor 3 of 3,
  people 1 of 1, road 33 of 38, city 20 of 41 (both loose labels), no forest or snow (none there). No near-duplicates
  among them; a copy is one. Cost on the Radeon 8060S (release): the first run after the switch (burn compiling
  TinyCLIP's kernels) took 2.3 s for the models' load with the tags' prompts, 2.0 s for the first recording, 0.15 s
  for the first query; then a recording takes 0.34–0.37 s (a ride minute, 2880² at 60 fps), 0.43–0.53 s (5.7K clips of
  one to five minutes), 0.74–0.91 s (17 and 30 minutes: the horizon lock over the whole gyro track first), a query
  8–10 ms. GPU memory (the device's VRAM + GTT, the lock held): +427 MB once the models are loaded and the tags
  embedded, +1.1 GB at most with a recording's decoders and stitcher on top; the process's peak RSS 475 MB. The app's
  embeddings agree with onnxruntime's float32 ones on the same stitched frames (halves resized by PIL instead of the
  crop's box filter) to a cosine of 0.967 at worst, 0.978 typically. Contact sheet, each query's top 6 by their best
  half: `worktable:/archive/x5desk/measurements/bands-scratch/search/out/sheet-tinyclip.jpg`. Right: night, a city
  street at night with shop lights, a
  sunny day with blue sky, riding a scooter on a road, a man in an orange hat (the one clip, by a margin), concrete
  blocks (the memorial field first), a historic gate with columns (all three in the top 4), parked cars (5 of 6),
  graffiti on a wall (5 of 6, the clearest mural first), trees and green grass 5 of 6; a crowd of people and a glass
  dome right at the top only (then clips with a few people, or none); water finds the zoo hall first and the sea lion
  pool third; snow, which no clip shows, returns night rides on pale roads at scores as high as real matches
  elsewhere: a score ranks, it does not say whether anything matches. Tests: track `tokens`, `vs_onnxruntime`
  (TinyCLIP's pictures and texts), app `library::find::tests::samples_ranked` (seven queries over the samples, their
  tags, a copy as a near-duplicate, the cache). The MCP has no library (its album tools are the camera's, `catalog`
  the render options): no tool. Open: photos are not searched; the cache is never trimmed; queries in English only
  (CLIP's vocabulary); the GUI is untested by hand.
- Not worth doing: AI Retouch, AI Warp, AI templates, AI Vlog and 3D Space (generated on the vendor's servers); beauty
  filter, Bullet Time, Nose Mode, Face Off, Skeleton, Jump / Big Man / Running Planet, Swing Sticky Jump, Similarity,
  Circle Clone, Parallel World, the TimeShift preset (selfie-stick tricks, pose models or bullet-time files, little use
  on ride footage; speed ramps cover TimeShift); InstaFrame tracking during capture (only while tethered); AI Director
  (the camera's own analysis, unconfirmed on the X5); learned colour, automatic underwater detection and model-based
  defringe (the classical Auto colour, Underwater and fringe controls are in); dive-case removal (diving only);
  freeze-frame plane detection (purpose unknown); a learned highlight scorer (no open model for 360 ride footage; marks,
  motion and overtakes first); an automatic selfie view (subject tracking on the person does it). Lens guard detection
  is the Stitch item "Lens guards".

## Camera

Tests on the real X5 send only request types the camera is known to take (unknown codes once rebooted it); never
format the SD card.

- [ ] **Insta360 X6** (the user, 2026-12-17: "yes to taking on x6 support"). An X6 owner offered the work in issue #1
  (calibration, USB, live preview, camera control, in small PRs, tested on an X5 and an X6); nobody here has an X6, so
  hardware checks come from them. Reviewed 2026-12-17: #4 (lens type 193 in v6 calibration, the X5's 200° mask
  borrowed until measured: squash-merged 2026-12-17 as e24da3f), #5 (an empty volume not opened by itself; on the review's
  suggestion for every model, squash-merged 2026-12-17 as 086f294), #6 (a test-only UCD2 framing codec on captured packets: asked to bring it with the X6 USB transport
  that uses it, with fixtures the tests build). Captured X6 data stays out of the repository as the X5's does.
  #12 (`x5desk --x6-status [--watch]`: read-only status over USB in UCD2 envelopes, the X5 worker passing over an X6;
  supersedes #6) squash-merged 2026-12-20 as b546ea9, then on its review: 7cf4932 (a read returns why the session
  ended, between reads or during one; watch mode retries a desync; a wrong model and a missing capture status are
  `Error::Unexpected`, not `Desync`), de12cfe (tests in test modules, the USB plug notes restored), 6be846c (README,
  main.rs doc). Simulated device only here; the contributor ran `--x6-status --watch` on an X6 (v1.4.165, macOS,
  b08addd, 2026-12-20): unplugged while it polled, it printed `unknown (error 0xe00002ed)` (macOS's error for a read
  pending at the unplug, which nusb doesn't name `Disconnected`; kept as an I/O error, the window still saying the
  camera disconnected), then `no camera in USB app mode`, and resumed by itself 15.4 s after the first error; five
  readings after it, a single read closing cleanly and `x6::tests::real_x6` passed. The camera was idle; corrupt
  packets only offline. Done 2026-12-20: an X6 in app
  mode is `Plug::X6` (36b5bcd), named as such in the window's bar, header and not-connected screen and in MCP
  `status`, where it was "another USB mode", wrong for a camera in the mode the X5 needs; the I/O thread frames packets
  through one seam, `link::framing::Framing` (2cc1631), instead of `ucd2()` checks in five places. Checked: link 31,
  cam 81, mcp 326, the app's 308 unit tests (no samples) and 31 MCP tests on the Radeon, the Windows type check, and
  on 2026-12-21 the window test (53 cases, fbac1d2); nothing on an X6. Open: the USB tunnel's packets (`Link::http_*`)
  are still the X5's, so X6 downloads need them in the seam too. #9 (guard projection, merged as f842757) builds on
  #8's field 68 (lens guards, above).
- [x] **Live preview and downloads at once.** On 2026-12-04 the user's X5 left Android App mode "due to an error"
  (its own screen) during a download with the live view open, and came back as a USB disk. The Insta360 app never
  does both: opening its capture screen pauses all downloads, the album closes the preview, and it fetches one file at
  a time over one tunnel connection; X5Desk runs both, 4 connections a file (the preview ~1 MB/s, the download
  29–42 MB/s, ~3 % of the bytes; whether the camera's sender struggles with both is a guess). Decide: pause the queue
  while the preview runs, or one connection a file (~18 MB/s). Fixed the same day (`target/stall-scratch`): the end
  of a dead link (26 s → ~6 s: `link::io` sent each connection's close through the dead transport), the live view
  saying after 2 s without a picture that it shows the camera's last one, the note and the cut download saying the
  camera disconnected, and the download's time left (a 3 s exponential mean of the rate instead of the last 500 ms).
  Decided 2026-12-15 (the user): left as it is, both at once with 4 connections a file; revisit if the camera drops
  out of app mode again.
- [ ] **M4 stage 1 left open** (the camera worker's seams for an agents' host). A pass of the app's own delete is one
  DELETE_FILES of up to 200 URIs (the batch size its tests pin), an agent's beside it of 10 (a headless host's 200, as
  before: stage 2); how long the X5 takes for 200 is unmeasured, so a Disconnect may wait for one such request of the
  app's: time it in the real-X5 run (stage 9; run by S9's real-X5 run, its case `x5delete`: `X5_CAMERA_WINDOW=<scratch
  dir> cargo test -p app --test window`, the X5 in Android App mode), smaller batches if long, and see whether 10 a
  request makes an agent's long delete slow. Run on 2026-12-13 (S9's run, `x5delete`, the X5 on firmware v1.13.21
  over USB): one item (2 files) alone took 1884 ms and 1132 ms, 6 items (12 files) in one request 1764 ms, each call
  with the album listed after it; about 1457 ms a request plus 26 ms a file, so the app's request of 200 files takes
  about 6.6 s and an agent's of 10 about 1.7 s (a straight line through three calls, not a 200-file request timed).
  For the batch question: 200 a request is not long (a Disconnect waits up to about 7 s for one of the app's), so no
  smaller batches; 10 a request costs an agent's delete beside the window's queue about 0.17 s a file against about
  0.03 s in one request (100 files: about 17 s against 4 s), the price of keeping the window's queue moving; left as
  it is. Count there too the delete notifications (8279) the X5 sends during a long delete: their relists wait for its
  end (not counted by that run). A favourite flag still runs in one go (100 a request). Letting go of the
  agents' lane holds the worker up to 2 s. A stopped delete counts its last round's answered files as done without a
  listing (so nothing holds a Disconnect up): the agents' host checks them against its next album (done in stage 2, as
  is R8's refused delete).
- [ ] **M4 stage 2 left open** (the host attached to the window, `Host::attach`). Headless `camera_delete` now goes the
  asked way too (one path for both kinds; its answers and `camera_status`'s notes say what they said, the pump noting
  and logging each outcome as it comes); cam sizes an asked delete's requests by its worker (10 URIs beside the window's
  queue, else 200 as at this stage's base), so a headless host's go as before (the tool waits 60 s + 0.25 s a file as
  before, attached 0.5 s). Since stage 7b the Settings card reads the tiers file as a host does (`config::Watch::host`,
  R7): a later X5Desk's tier name is left off and named on the card, and a switch keeps it at the `tiers` line's end
  (any name it does not know, `all` too). An agent's session is followed by the camera's serial across reconnects; the
  window's own connect ends it by its clock note, but one whose clock sync fails (or that sets no clock: no IANA zone
  found) still counts as the agent's. The window's downloads count as verified copies only while the app runs (their
  sizes are not kept in its queue file). `camera_connect` leaves the album on a card the window shows (one that appeared
  while no camera was connected) and says so in a note; the Library's note (stage 7b) is for an agent's `card_open`
  only (the host's word, `Host::opened`; not a card the camera worker shows by itself), as that card is the window's.
  The window's App Nap hold per call (`Shared::call`) is not observable in tests; check it in the hidden-window runs
  (stage 9). `Host::stop_own` does not hold the camera writes' turn (it blocks, and may be called inside a runtime):
  stage 7b's Disconnect question pauses agents first (`Host::pause`), and a recording's start looks at Pause again under
  `st`, where `stop_own` reads `rec` (`server::held_off` in `Shared::ask_with`'s closure), so none starts in between,
  also from a call already under way. The attached end takes up to about 6.1 s (stop 3 s, lane 3 s
  by R5), more than the hand-back's `end_blocking(4 s)` (merged design §2): stage 3 gives `window::END` (7 s) for it;
  since stage 4 the renders run in the helper child, ended beside those within `host::WORKER` (1 s; measured 0.12–0.15 s
  with an export running in the test's child, 0.09–0.13 s for the real worker's own end mid-export, 1.1 s with the child
  stopped; a killed child not reaped 2 s after the kill has its runs read cancelled without it, so about 3 s at worst),
  so they add nothing.
- [ ] **M4 stage 3 left open** (the takeover, `endpoint::take`, `x5desk/yield`, `mcp::window::Hosting`). `on_exit` ends
  hosting with `window::END` (7 s, stage 5a), which lets the attached end finish; whether macOS tolerates that (plus the
  exit's 5 s) at logout is unverified (since stage 7a a logout's quit goes on to `terminate:` and `on_exit` with no
  question; a shorter bound, the merged design's 4 s, leaves the rest to the next host). Stage 9 by hand on macOS
  (2026-12-13), an agent's export running: X5Desk got kAEQuitApplication with reason `rlgo`, quit without asking
  ("x5desk: quit: the session ends (rlgo): X5Desk quits without asking"), handed the endpoint back in 0.2 s, the
  export was cancelled ("X5Desk's window closed"), the agent's own `x5desk mcp` became the host, and the window's
  process ended within about a second. The user then cancelled the logout (it would have ended the session the checks
  ran in), so the logout itself finishing and the time applicationWillTerminate is given were not seen: still open,
  and Linux's session end is not tried;
  `end_blocking` and `Hosting`'s drop block for up to the bound, on a runtime's thread too (the end then runs on a
  thread of its own), so neither belongs in async code. Since stage 7b `Hosting::state` shows in the Camera pane's text
  during the wait, Activity's host line and Settings' line, with "Take over now" (`take_now`) beside the last two. A
  waiting window asks every 5 s over a new connection, so the busy host's `mcp.log` gets "endpoint N connected" and
  "gone" every 5 s for as long as its export runs. The window holds the election's lock from a yield's answer until it
  binds: while the host waits for a camera write (up to 10 s) and with `force` stops its recording (up to 5.5 s), fronts
  and new `x5desk mcp` starts wait that long. If the window's own connect after a lend is refused as "in use" (the
  host's session or its USB claim took longer to go), it is tried again every 250 ms within 5 s (stage 5a); one still
  refused then is noted and not retried while the window waits; it goes again once the window bound. One that came on is
  seen so only at the next ask's read (5 s): a Disconnect of the user's before it is undone by the connect once the
  window hosts. A host that keeps dropping the yield's connection while its socket takes connections gets 20 probe
  connections a second for 1 s after each drop, three drops an ask, an ask every 30 s (an X5Desk host logs each). A
  window that turns client after a lend (the host stops answering or drops the yield mid-wait) keeps the camera's
  session it made, so the host's reconnect when the wait lapses fails ("in use"). A lend right after a lapse's reconnect
  (the window missed its asks for 15 s) reads the camera Off and records no session, so that wait's own lapse leaves the
  host without one. A window that is a client (another window, an older `x5desk mcp`, one that did not answer, or did
  not end after it said it yields) asks again every 30 s, so a second window takes over once the first quits; each ask
  is a connection on the other's host (logged). One that could not host (the endpoint, its bind, its host's start) asks
  again only on `Hosting::retry`: since stage 7b Retry beside the error; a headless host still yields
  once to a window whose host then fails to start (its options are checked only by `Host::attach`). 2026-07-28 clients
  get no `tools/list_changed` after a switch (they replay nothing; their `subscriptions/listen` ends with -32603). The
  takeover is unix-only: on Windows the window stays a client of the pipe's host (the host's side of `x5desk/yield`
  builds there).
- [ ] **M4 stage 4 left open** (the render worker, `mcp::remote::Remote`, `x5desk mcp render-worker`, the encoder wait).
  Stage 5a wires it (`main::hosting`; a `Hosting` reopens its backend before each attach, `Render::reopen`, as a host
  that ended before it served ended it). Only an export not yet on its lane waits for the window's encoder: one queued
  in the worker's export lane behind another starts when its turn comes, and a running one goes on, even if the window
  began encoding since. The window's host refuses every yield, so the yield's busy answer (headless hosts only, which
  have no encoder flag) never lists a waiting export; `unfinished` and `job_list` do. A worker that lost its device or
  has a wedged lane is retired (the
  next GPU call starts another): one with a wedged lane runs on until its other renders end, so for that long two
  workers hold a device each (a loss of the newer one stops only its own runs, `Run::epoch`); a call or a run of a
  retired worker hung in the driver keeps it, and its device, until the host ends. `Remote`'s calls wait for their
  answers without a bound, as the in-process engine's would for a driver that hangs (the host's end kills the worker).
  `Remote::end` returns within its bound and 2 s more (`REAP`), the runs of a killed worker that is not reaped by then
  read cancelled; its reader thread then looks for the reaping every 50 ms for as long as the teardown hangs (one thread
  per such worker, nothing else waits on it). A worker's end is seen apart from its stdout too (a thread per worker
  looks for its exit every 50 ms), so `lingers`, whose grandchild holds that pipe, no longer reaches `REAP`'s path: no
  test covers it (nothing makes a killed process unreapable on demand). Its halt of a start under way has a test of its
  own (`remote::tests::halted`: the fake's start waits for its halt, which ends it at once; the same worker then
  starts and renders), and so has the earlier look at a window host's cancel before the RAFT re-check
  (`remote::tests::cancel_unchecked`: two exports parked behind a gated start on a GPU without RAFT, the second
  cancelled while the first's submit waits in the worker, ends cancelled with no check again). Each failed with its
  path broken (the halt line not sent, or not acted on in the worker; the early look skipped). The yielded headless
  proxy's GPU device (R1) was measured in stage 6 and goes with its process, which starts
  again (stage 6's item). `Remote` is unix-only, as the window's hosting; the worker's loop builds on Windows.
- [ ] **M4 stage 5 left open** (the window hosts: `main::hosting`, the deferred connect, the split endpoint, `on_exit`,
  the hooks `msim=`, `close=`, `mcp-sim-dir=<dir>`; Activity over the window's own connection, Settings' line, stage
  5b). Activity uses the window's own connection once the window has a host (`window::Local::way`; during its claim
  too), the endpoint while another process hosts or the takeover has not bound yet, and nothing from just before the
  window's bind (`endpoint::Ask::bound`) until its host (its attach, up to `HANDOVER` while another host holds the kept
  files): then it shows the files without the host's reading and a Cancel waits (no Cancel-failed line), as nobody would
  read the window's socket before it serves. Only a connect of Activity's begun between its look at `way()` and the bind
  can still land in that backlog: if the window then serves within Activity's 10 s read timeout, that connection is an
  ordinary `endpoint N` client of the window's host for its life (logged, under the tiers), so a Cancel pressed then is
  refused with `local` off (R6); otherwise its Cancel fails rather than run later, as below. Activity could drop an
  endpoint connection once `way()` reads `Own`. A panic of the takeover's task
  leaves the window hosting no agents until it starts again (`Failed`, nothing asks again; the Retry shown beside it
  since stage 7b does not either); one between the attach and the accept loop (only a poisoned lock there) leaves its
  unserved host to Activity (`Own`) until the end. A headless host also binds before it serves (`Elect::host`:
  `Host::new` waits up to `HANDOVER` for the kept files), which Activity cannot tell from outside: while the window is a
  client, Activity's `job_list` there may wait in that socket's backlog up to its 10 s read timeout (the rows without a
  reading, then an error line); its Cancel goes only over a connection that answered once, so it fails then rather than
  run later as that host's client. A switch while Activity holds a connection is stage 6's `switch` window test (a
  download at a crawl). Activity reads only jobs kept in its dir: a window's host that keeps its files in memory
  (another process holds `mcp-downloads.lock`) shows none there, as a headless host's (since stage 7b Activity's Agents
  header says so, `Hosting::memory`). Settings' line says who hosts or why not, with Take over now and Retry since stage
  7b, but while waiting not what for (`Busy`: Activity's header says it); it is read again each second while Settings
  shows (a repaint a second while the window hosts or tries to). The split endpoint is told by the window's own connect
  only: with its auto-connect off, the camera not plugged in for the app, or on Wi-Fi, it hosts beside the other host
  (its agents' `camera_connect` "in use"); another app holding the camera reads as a split too (the window then hosts no
  agents; an agent's headless host on its endpoint gets the same "in use"); a host of its own endpoint stuck past
  `ENDING` and `CLAIM` still holding the camera after it handed the kept files on is misread until it lets go. While
  split the window tries no claim of its own (as a refused auto-connect was never retried before stage 5a): it hosts
  once its camera is connected (the user's Connect, a replug's auto-connect), and every 30 s it looks at its endpoint
  (`x5desk/look`: a host there that holds the camera or is a window's is asked as at first); with the other process gone
  and nobody connecting, it stays split (its agents get a headless host of its endpoint, which can connect the camera,
  whereupon the window takes over). On Linux with one XDG_CONFIG_HOME and two XDG_RUNTIME_DIRs the window's attach first
  waits `HANDOVER` (15 s) for the kept files the other host holds, then refuses. Bound with nobody there before (no
  socket, not even a stale one), the window's first refused connect decides: a host that ended on its own and removed
  its socket just before the window started, its USB claim still going, so reads as a split until its camera is
  connected. `uses`' "the Camera place shows" is set in UI frames only: hidden there, the window keeps the agents'
  `camera_release` from disconnecting until it shows again. `encoding` counts the RTMP stream and the user's video
  exports (not OBS, Syphon or the PipeWire camera, which encode nothing, nor stills and frame grabs). `--gpu=<pick>`
  goes to the render worker only while the window runs on its pick (on Automatic after the pick failed: none), and a GPU
  the window avoids because it was lost last time (`gpu::Lost`) can still be the worker's Automatic one. The attached
  host keeps the newest 32 thumbnails the window's worker sends (up to about 6.4 MB, shared with nothing once the
  window's textures took them) for an `album_thumbnail` that may never come, also with every tier off; a tee's copy of a
  thumbnail costs no pixels (`Up::Thumb` holds an `Arc<Vec<u8>>`, the decoded buffer moved in). Processes on one
  `mcp-sim-dir=<dir>` share one fake card since stage 6 (`sim::ALBUM`). While split, the window's look at a live
  endpoint is a connection of that host's (its log's `endpoint N connected` and `gone` every 30 s). A lost device here
  ends the window by egui's renderer panicking before the lost GPU alert shows (`gpu-lose`): the App's drop ends the
  hosting (the window `lost` test: an agent's export settled as the window's close), but no restart follows (as before
  stage 5). The alert's restart is tested through `lostfile=` with a lost GPU that is not here (the hook's `lost=again`
  prints instead of `exec`; on this one-GPU Mac its button is off, the hook chooses all the same; a window started next
  takes over). `Info::held` is cleared when a Wi-Fi connect begins too, untested (that test would open a network
  connection). Not covered by a test: a real logout reaching `on_exit` (stage 7a's `reroute` sends the window a logout's
  quit event, which does; Cmd-Q's key itself, pressed through the menu item by `askquit=`), a window covered or on
  another Space while it hosts, App Nap (stage 9's runs; a minimised one is stage 7a's `hidden`), the split's
  detection on a real X5 (nusb's `Busy` behind `link::Error::in_use`: `nusb::Error` has no public constructor, so
  `link::tests::in_use` covers the simulated camera's `ResourceBusy` only; stage 9: two processes, one holding the X5,
  the second's connect gives `Info::held` on macOS, `kIOReturnExclusiveAccess` 0xe00002c5, and on Linux, `EBUSY`, and
  a window on a split endpoint refuses to host; run
  by S9's real-X5 run, its case `x5held`, `X5_CAMERA_WINDOW=<scratch dir> X5_WINDOW_CASES=x5held cargo test -p app
  --test window`; macOS done on 2026-12-13: the real X5's text "could not open interface for exclusive access (error
  0xe00002c5)", the window hosted nobody, and after the release its Connect connected and it hosted in 0.6 s; Linux's
  EBUSY not run), the
  end of the window's claim loop at `CLAIM` under a steady stream of other reports (by reading: the deadline is checked
  before each wait), and no claim sent after `CLAIM` when the loop's wait wakes late (by reading: the send checks the
  bound; `claim_late` would see one, but a late wake cannot be made at will).
- [ ] **M4 stage 6 left open** (the switch tests, the shared fake card, the yielded proxy started again). The proxy's
  start again is unix-only (the takeover is too). On macOS (`current_exe`, a path) an X5Desk replaced since the process
  started (an update during an agent's session) is not exec'd: said, and the process goes on in process with its device
  as after a failed exec, until its client starts it again; Linux's `/proc/self/exe` starts the running inode, replaced
  or not. A hand-over the new image cannot read (`cli::HANDOVER`'s version, a file cut short) ends it with exit 1, so
  the client starts the server again. A failed `exec` (said on stderr; the `noexec` window test, `mcp-noexec`) leaves
  the process in process as before stage 6: its device kept, its idle memory freed after the next election. No start
  again either while the engine may have a thread in the driver for good (a lane wedged, or a probe or trim still
  running 5 s after the host ended: `Agent::stays`), as an exec would wait for it; a GPU start still under way after
  those 5 s is restarted all the same (it is not known to be stuck, and it may open the device after), so a start hung
  in the driver could hold the exec on Linux. A signal is looked at once the yielded host shut down and again once
  everything the client was sent is written; one that comes in the microseconds after that (the hand-over file, the
  descriptors' flags) is lost (the new image never sees it). Before the `exec` the protocol's writer is waited for as
  long as it takes (a client that reads nothing more but keeps its end open, and sends no signal, keeps the process
  waiting there instead of proxying). stdin's reader now waits in `poll` and reads under its lock (every headless
  `x5desk mcp`; no idle wake-ups; a non-blocking stdin is read on at EAGAIN, where its first EAGAIN ended the session
  before); a stdin poll(2) cannot wait on (macOS's devices: `/dev/tty`, `/dev/null`) is read as before stage 6 and that
  process never starts again (its device kept after a yield, as before). The `X5DESK_MCP_AGAIN` variable stays in the
  new image's environment (removing it needs `unsafe` with other threads possibly running); it counts only in the
  process with its pid, so a child that inherits it starts afresh. Descriptors the process inherited are kept at the
  exec (an AppImage's keepalive pipe and mount dir: from the runtime's design; no AppImage was run here). The shared
  card's first connect on a new dir writes the card's initial files (about 4.2 MB under `album/`); a late capture state
  from `Capt::lag` (in-process tests only) is written at the session's next request; a file whose bytes did not read at
  a connect stays listed (and on disk) even when that process deletes it from the card. `natural`'s export must still
  run at the window's first ask (here 19 of its 360 frames were done 0.2 s after the window's start); a machine many
  times faster would fail it there, not pass it wrongly. Not covered: the window lease variant with SIGSTOP (a stopped
  window keeps its USB claim, so the host's reconnect at the lapse is refused "in use", as the stage 3 item says of a
  client window), a 2026-07-28 client's `subscriptions/listen` again after a switch (the merged design's "B's
  re-listen"), and, on Linux, the device checks of `proxygpu` and `noexec` where a software Vulkan opens no device
  file (skipped, said; on the Radeon the switch tests passed whole on 2026-12-21, `window.rs`' `devices` reading
  `/proc/<pid>/fd`).
- [ ] **M4 stage 7a left open** (the window's `logic` pass, its inbox, the quit question, macOS's Quit rerouted). The
  question shows only while the window draws (a covered window is raised by `Focus`, which an X11 window manager may
  refuse; Wayland cannot un-minimise a window, so there it shows once the user brings the window back; on macOS a hidden
  app is unhidden and the app activated, and a restored window focused again once it shows), and the window test's cases
  for it pass on Linux through XWayland only (2026-12-21; the test removes `WAYLAND_DISPLAY`), so native Wayland is
  untried. Stage 9 by hand on macOS (2026-12-13), an agent's export running: the Dock's Quit on a hidden X5Desk (Cmd-H)
  asked by itself; on a minimised one, another app in front, it did nothing until the user restored the window (the
  question then showed at once). egui never hears of a minimise the user makes on macOS (egui-winit reads AppKit's state
  at the start alone, emilk/egui#3494), so the pass held the close up but never restored the window, and winit's `Focus`
  does nothing for a miniaturised one (Cmd-Q on a minimised window with X5Desk in front did the same, as `quitmin`
  showed without the fix). Fixed in stage S9d: while work is unfinished the Quit handlers restore the window and
  activate the app before they ask (`finder::close`), and the pass takes AppKit's answer on whether the window is
  minimised (`App::logic`); window cases `quitmin` and `minidle`. The checks by hand with the fix: the stage 9d item
  below. A logout: the stage 3 item above; restart and shutdown not tried (the same reasons' path, `finder::ends`).
  A quit event from another process is tested only where sending one needs no consent prompt (here it would:
  `AEDeterminePermissionToAutomateTarget` -1744), so the `reroute` case sends the window its own by pid from its main
  thread's run loop (`aequit=`, through the Apple event manager); Cmd-Q's key is stood in for by the menu item's own
  action (`askquit=`, pressed from the run loop as the key's is). A plain quit event is answered at once (the question
  comes later), so a script's `quit` returns as if X5Desk quit; kAEQuitAll counts as the session's end (the header lists
  it with the session's reasons), an unknown reason asks. Without a test: the handler's fallback for an event sent from
  another thread of the process (the close asked, AppKit untouched; nothing sends one now); the screen under the
  question taking no keys (no hook types into the window); `x5desk: quit: answered` said after the answer took effect
  (the race it closes is too short to show). `uses`' Camera-place flag is still set in UI frames only (the pass could
  keep it current; unchanged). The occlusion probe's move into `logic` is checked by the passes' reads while the window
  was hidden (`hidden`), not by what AppKit reports, which a locked screen leaves at "all covered". Stage 9's checks by
  hand settled part of a change while eframe draws nothing: a window covered by another app's or on another Space was
  seen as not shown (the stage 8b item), and the Dock's Quit on a hidden X5Desk (Cmd-H) asked; still by hand: a playing
  file's pace behind another app's window, and the live outputs' pace. A close within about 12 s of a file showing waits
  in the teardown for the player's first RAFT stitch (burn tuning its kernels; `gpu::live` names `raft`) and can pass
  the exit's bound (`_exit(1)`, "teardown still runs (raft)"): seen in stage 7a's `quitrtmp`, which now asks only once
  the Library is idle (`reroute`'s logout too waits for that); the teardown and the RAFT worker are as before (not tried
  at the base). An untimed agent recording at Quit when done or Quit now is stopped by the window's end
  (`host::WINDOW_STOPPING`, 3 s), as at any close; a timed one whose stop keeps failing past its timer is waited for
  `quit::GRACE` (10 s), then left to that end too. `hiddenwd` shows Quit when done's close made by a hidden window's
  logic pass, not the 250 ms look alone: the simulated camera's worker wakes the hidden window about once a second
  anyway, so a wait without the look closed as fast there. Help has the question since stage 7b (Activity's Quitting).
- [ ] **M4 stage 7b left open** (what the window shows and asks while it hosts agents: Activity's Agents header,
  Stop agents' jobs, the Disconnect question, the Camera, Capture and Library labels, Settings' card on
  `config::Watch::host` with Take over now and Retry; `press=`, `mslow=`, `shotgate=`). Stage 8 (M4b) done: the player
  tier and its tools (mcp's side and R7's warning on the card: stage 8a), `open_file` through the inbox and the
  Viewer's "Opened by an agent" (stage 8b; their leftovers below). Stage 9 by hand: Show log on a desktop (under the
  hook it only says the path; Finder or `xdg-open` never ran in a test; macOS done on 2026-12-13: Activity's Agents
  filter, Show log opened Finder with `mcp.log` selected; Linux's `xdg-open` still open), the Disconnect question and
  Stop agents' jobs
  with a real X5 recording (stage 9's opt-in run; run by S9's real-X5 run, its case `x5disc`, `X5_CAMERA_WINDOW=<scratch
  dir> X5_WINDOW_CASES=x5disc cargo test -p app --test window`; passed on 2026-12-13 with real recordings, and so did
  `x5quit`, Cmd-Q's question with an agent's recording, Quit now), the header and the questions on Linux (type-checked
  only here; the window cases run under `DISPLAY`), the Disconnect question withdrawn by an unplug (`… withdrawn: the
  camera is not connected`: no window case unplugs the simulated camera of a window; `discend` covers the recording's
  own end; done by hand on macOS on 2026-12-13: with an agent's recording on the window's camera Disconnect asked,
  unplugging the X5 withdrew the question, the camera went on recording on its own until the user stopped it at its
  shutter, the window reconnected by itself after the replug (auto-connect), and the agent's clips were deleted
  afterwards). Pause, Stop agents' jobs and the recent calls are the window's own host's: while another process hosts
  the header shows that host's line, Take over now while it waits, and Show log (the agents' log is that host's too).
  `stop_own` runs one at a time within each caller's own bound: the window's end gives up on a stop of Stop agents' jobs
  or the Disconnect question still waiting for the camera past `host::WINDOW_STOPPING` and logs that the recording may
  still run (that stop goes on on its thread until the process exits; `attached::stop_end`). Retry is offered only while
  the takeover's task runs (`Hosting::can_retry`): after its panic and after the served host ended with the window's
  camera worker the failure shows without it, until the window starts again. The wait texts' recording time is the busy
  host's last answer's (asked every 5 s), so it steps; the window repaints as the hosting's state changes
  (`Hosting::on_change`), not when a panic of the takeover's task sets its failure (Activity and Settings look each
  second, the Camera place does not show failures). The Camera place's "An agent is deleting N files" counts the files
  the delete asked for, not those left (the worker's passes report no progress to the host). The Library's note is the
  window's host's `card_open` (`Host::opened`) only: a card an agent opened through a headless host before the window
  took over has none. The Settings card keeps every tier name it does not know at the `tiers` line's end, `all` and
  typos too (an older X5Desk's strict reading, before M4a, enables nothing for such a line, as before). Stop agents'
  jobs and the Disconnect question leave agents paused until Resume. When the recording ends while the Disconnect
  question shows, the window disconnects at once, so an agent's own `capture_record stop` answers only once its look for
  the clip in the album ran out (10 s, `in_album` false). The window's re-check of the state before Take over now and
  Retry (`App::agents_acts`) has no test of its own (the race it closes is one pass long); mcp's side, `take_now`
  forcing only while waiting and `force` dropped as the state leaves it, has (`window::tests::wraps`, `force_kept`; the
  interleaving itself, a press between the driver's look and its store, is closed by both being under the state's lock,
  not shown by a test). `card_open` counts its card seen on the first report of it after the call (`State::opened`); a
  report of that card the worker sent before it processed the window's earlier pick, still unread by the host's pump
  when the call came, would count early (a window of the pump's lag, not the worker's queue: `attached::opened_late`
  covers the queue). The questions take Escape and clicks, no other keys (the screen under them takes none). Nothing
  checks the header's layout at the Activity place's narrowest width beyond the screenshot at 1600 × 900.
- [ ] **M4 stage 8a left open** (the player tier and the six tools on mcp's side, against a fake player; the Settings
  card's Player row and R7's warning). What it left to stage 8b (the app's `mcp::player::Player`, the Viewer's label,
  the window cases) is done: "M4 stage 8b left open" below.
  Not in 8a: `view_frame` takes no `blur` (frames are the picture without the user's privacy preview; a blurred still
  is `render_still`'s); its name has the stem of the file playing (the `.lrv`'s while the proxy plays); `x5desk mcp
  enable --tiers player` in a terminal does not warn about older `x5desk mcp`s (only the card does); the worker's
  descriptor cleanup marks descriptors up to the highest open one plus 1024 (`child::ROOM`) where it loops with
  `fcntl` (no `close_range`): one made at a number above that between its look and the fork (an explicit `dup2` there,
  a burst of over 1024) would still go with it (`remote::tests::cloexec_fallback` shows it; `close_range` has no top).
  The host's bounds on player calls (fix round 1) answer the agent, but a call past its bound stays on its blocking
  thread until the app returns: a window whose player is stuck for good keeps up to `server::player::CALLS` (4) such
  threads, after which every player tool answers busy until one returns (fix round 2), so 8b's implementation must
  still never wait for the window's frame (the GATE after a failed configure).
  `open_file` hands the app the files it checked, canonical; one replaced by a link out of the root between the check
  and the open is still opened (the same race as `file_info`'s and `render_still`'s checks). `status` stays in the read
  tier (fix round 3): a client with `player` alone, which the card allows, has the six tools but no `status`; the
  instructions say it is in the read tier, and the texts that point to it name `view_frame` beside it.
  Stage 9 on Linux: both paths of `child::cloexec_above` ran on 2026-12-21 on Linux 7.3.8 (Arch), `cargo test -p
  mcp --lib remote::`, 44 passed. `close_range(CLOSE_RANGE_CLOEXEC)` is the one taken there (5.11 and later):
  `remote::tests::cloexec_range` starts a shell through the cleanup with inheritable pipe ends open, one kept, one
  not, a copy far up under the loop's bound, and one made past that bound after it was taken; only stdio and the kept
  one reach the shell, not even the last of the others, which the `fcntl` loop would leave (no strace on this host:
  that descriptor tells the paths apart). The `fcntl` loop, the path before 5.11, runs in
  `remote::tests::cloexec_fallback` through a `close_range` that fails with ENOSYS (`child::keeping_by`): the same,
  but for the one past the bound, which reaches the child as the item above says. Mutation-checked: the loop marking
  nothing, stopping at 200, or the failing `close_range` ignored fails `cloexec_fallback`; a `close_range` that fails
  (EINVAL) fails `cloexec_range`. Both hold `cli`'s descriptor lock and raise the soft `RLIMIT_NOFILE` to 65536
  (within the hard limit) for room past the bound.
  The window started from an AppImage with an agent's render, checked on 2026-12-22 with the draft v0.1.0's (e6b2621,
  through XWayland): the render worker inherits the runtime's keepalive pipe and mount dir and nothing else of the
  window's (`/proc/<pid>/fd` and `fdinfo`); the window closed, worker and mount are gone; the window killed during an
  agent's export, the worker ended 0.05 s later and the mount lasted as long as it did.
  Left: the Player row and the six tools there.
- [ ] **M4 stage 8b left open** (the app's player for agents, `library::agent::Viewer`, `Library::open_agent`, the
  Viewer's "Opened by an agent"; window cases `player`, `playermin`, `playerlib`, `playerout`). Stage 9 by hand on
  macOS (2026-12-13): fully covered by another app's window, and on another Space (neither minimised nor hidden),
  `status` said `window.shown: false` (AppKit's occlusion, which winit hands eframe), `play` was refused, and `seek`,
  `set_view` and `view_frame` worked (their frames checked); so `play` is refused for a covered window too, not played
  unseen, and its refusal now says so ("X5Desk's window is not on screen (minimised, hidden, covered or on another
  Space)", stage S9d). Still by hand: on Linux minimised, obscured on X11 and hidden on Wayland (the open's pass there
  comes about 250 ms after its ask; winit reports no occlusion on Wayland, nor egui-winit a minimise, so `play` would
  be let on there, as its description's "while the system reports" allows); the first
  stitch on a cold kernel cache on a slower GPU (`open_file` settles 20 s and then answers with its note, `view_frame`
  waits 30 s: here 12 to 15 s for synth on this Mac); real X5
  recordings (H.265, the trailer's size, the proxy the player switches to when the full resolution falls behind while an
  agent plays it, a pair opened by its `.lrv` alone; run by S9's real-X5 run, its case `x5player`, `X5_CAMERA_WINDOW=
  <scratch dir> X5_WINDOW_CASES=x5player cargo test -p app --test window`, but for the proxy switch while playing; run
  on 2026-12-13 on its own 3 s clip: hvc1, 3840 × 1920, 2:1 from the trailer's [1920,1920]; `open_file` took 12.2 s,
  slow: the run's dirs were new, so most likely the first RAFT stitch on a cold kernel cache as above, while the
  Library fetched 38 thumbnails over the same USB link, 141.8 MB in 7.15 s (the logs do not say which weighed more);
  its sound silent, the clip's 4-channel AAC (Player, "Four-channel AAC"); then its second seek, 1 s, fell past the
  clip's end, which held 0.868 s (S9b: the seeks fit the clip, and the timed clip holds its seconds), so the `.lrv`
  alone was not reached: a rerun is due); the
  four window cases on Linux under `DISPLAY`; an agent's `seek`
  or `set_view` showing at once on a shown, paused Viewer (`Player::wake` asks for one pass: the unit test sees the
  request, no case looks at the screen); Syphon stopped with its card on and an agent's `open_file` then
  (`Live::streams` counts it only while live; unit-tested, and in `live::tests::syphon`). `camera_release` keeps stage
  5's reading of the outputs (`Live::now`, as the output thread published them; fix round 3 undid round 1's change
  there, pinned by `live::tests::running_now` and `picked`): an output on the Preview keeps the camera only once its
  thread runs it, not from the pass that pressed Go live as the Stream place's header and `Live::streams` count it, and
  Syphon's servers kept across Stop with the card on still keep it; counting them as the header does (`live::running`)
  would change the shared camera's decision, so it is the user's call. Decided here, not tested beyond the cases: an
  agent's open of the file already open opens it again (paused at its start, the user's place in it lost); one whose
  trailer or lens calibration does not open is refused with the user's file kept (`Player::check`), one that fails past
  that (its decoders) leaves the Viewer empty with the error, as the user's own open does; under the hook the first file
  opened takes the hook's tokens whoever opens it; a Grab still counts as a run on the Viewer while its job runs and the
  player it grabbed from shows (opening another does not end its job, R3 counts it all the same); a call waits for GATE
  2 s at most (past that, behind a surface configure the window retries, `settle` answers not settled and mcp steps on
  within its bound, `frame` fails "call again"; unit-tested with a lock of the Viewer's own held in GATE's place,
  `Viewer::gated`, never met in a window). The app's refusals are unit-tested (`agent::tests::refusals`,
  `library::tests::agent_open`: an output streaming the Viewer, at the open and under the player's lock for `seek`,
  `play`, `pause` and `view`; the read roots gone, a file outside them; a tracking run, auto framing's analysis and the
  Grab still of the player shown, one of another recording not; `live::tests::picked`: only outputs on the player's
  source stream the Viewer); only the race between mcp's check from `state` and the app's under the player's lock (an
  output or a run beginning in between) has no test. A change reaches only the player the slot still names under that
  lock (`Viewer::change_on`: another open since the call read the slot refuses it), and only if that player plays the
  file mcp read: the other order (mcp's `changing` reads file A, the user opens B, then the agent's `seek`, `play`,
  `pause` or `set_view` reaches B) is now refused too. The trait's change methods carry the `Open::path` mcp checked
  (`seek(on, t)`, `play(on)`, `pause(on)`, `view(on, aim)`), and `change_on` compares it under the player's lock with
  the recording's files (its first main file or its `.lrv`, so a proxy switch meanwhile still counts as the same
  recording): another file answers `Error::Failed` with `mcp::player::ANOTHER`, the existing "shows another file now
  …; call again", nothing changed. Tested: mcp's `server::player::tests::changed_meanwhile` (the fake's Viewer swapped
  to B right after `changing`'s read: each of the four refused, made and B untouched) and the app's
  `library::tests::agent_open` (each of the four naming another file while one is open: refused, nothing changed);
  each fails with the comparison dropped (mcp: the fake's check removed, or `changing`'s path replaced by a fresh
  read's; app: `change_on`'s check removed). Not caught: the user opening A again (a new player of the same file)
  between the read and the change, which then lands on that file, as asked.
  Nothing measures that `view_frame` keeps the player's lock off during its readback (it reads back after the lock,
  `player::Drawn`). synth's lens pictures are one grey each, which the stitch's colour fit evens out into one grey all
  round; the `player` and `playermin` cases (and `x5player`'s dry run) now open synth's patterned recording
  (`export::synth::insv_as` with `Look::Pattern`: lens 0's grey in bands 8 rows high, lens 1's in 8 × 8 squares, the
  other grey 100 levels away; `Look::Grey`, `insv` and `damaged` write what they wrote before, `video::check::flat`
  now `picture` of one level), so the window test's `striped` patch of its I_PCM samples is gone. Tested by export's
  `synth_pattern` (GPU, through the stitch with colour matching on): a 60° view ahead shows bands (steps one way
  only, 3.6 a pixel against 0.2), one behind squares (3.7 both ways), the two 50 levels apart; the grey look's two
  views are flat and alike (0 apart; 100 with colour matching off). It fails with the lenses' patterns swapped, with
  both lenses banded, with `Pattern` drawn grey and with `insv` patterned. `player` and `playermin` pass on
  the patterned recording under a display too (2026-12-21, the Radeon), the RAFT stitch and the turned equirect's
  `d4 < 4` with them.
- [ ] **M4 stage 9a left open** (the opt-in real-X5 run of the window hosting agents, app's `tests/window/x5.rs`; its
  dry run on the simulated camera, `X5_WINDOW_CASES=x5`). Written and dry-run only: never run against the X5 in stage
  9a. To be run by S9's real-X5 run on macOS, the X5 plugged in, Android App chosen on its USB menu, idle in plain Video
  or Photo, 360, at least 150 s of video left, no other app connected to it: `X5_CAMERA_WINDOW=<new or empty absolute
  dir> cargo test -p app --test window` (about 10 minutes, 15 at most; `X5_WINDOW_CASES=x5held,…` narrows it). It
  answers the items marked "run by S9's real-X5 run" above and the merged design's §8 Real X5 list (the USB hand-over,
  lending while a host renders, a capture through the window's preview, the clock, a download resumed on the lane,
  Cmd-Q with an agent recording). Not in it: the Linux run (the code builds there; its refusal text is taken to hold
  "busy", nusb's EBUSY, unverified; no Cmd-Q, the close button instead), App Nap, a logout, covered windows and other
  Spaces (the last three by hand on macOS since: the stage 3, 7a and 8b items), the player's proxy switch while an agent
  plays, the count of delete notifications (8279) during a long delete.
  The headless hosts' `mcp-dir=` hook is checked by its unit test only (`cli::tests::hook_dirs`): an `x5desk mcp`
  without `--sim` was kept out of this stage's runs, so the real run is its first use in a process. What the dry run
  cannot show and the real run's checks take instead: the clock (whole-second `clock_offset_s` before and after agents'
  connects, and their connect notes without "camera clock set to"; through the window's host also no "connected by
  X5Desk's window" line and no new note of a connect with the clock; the window's own connect has just set the clock to
  the Mac's, so a set to the same time would not show in the offset: the notes and the session are the evidence), the
  preview (the hook's `capture: preview` lines; the simulated camera streams none), H.265 and the trailer's size (an
  H.264 recording reads "not reached"; synth's trailer has no size), a real `.lrv` alone (the dry run opens a link to
  synth named as one), and the resumed download's evidence on the X5 (no request log there: each file's sidecar never
  says less of it than at the takeover, its bytes through the window's host never below A's, and the same bytes as a
  second, uninterrupted download; the dry run cuts the simulated card's own 1 MB recording mid-file and checks the
  window's GETs, which catch a lane that starts over). A capture a failure leaves pending whose recording still runs
  with no host's stop line is stopped and claimed only when the camera's capture time puts its start at the run's
  start call (the dry run's `x5crash` shows it: a window SIGKILLed with the run's recording, the simulated camera's
  capture time kept on its shared card); on the X5 a recording of unknown start is left running and counted wrong at
  the end, and while a capture of the run's is unsettled the cases left read "not run" (one capture pending at a
  time). `x5resume` needs the download to outlast the takeover: its clip is as long as the measured rate asks for 12 s
  of download (5 to 30 s), doubled once, else "not reached" (the dry run's first try ends first on purpose, so the
  retry runs there; it runs the rate probe too, its value unused); on the X5 a takeover between the clip's files (no
  file cut mid-way, so no partial file resumed) counts the same way. A failed case's downloads are forgotten, not
  resumed (the run's agents' dir only): mcp refuses a delete whose items a kept download still wants, so the end could
  not delete them otherwise; the end also tries a refused delete again an item at a time, and sets the mode and white
  balance back before it. The run ends its processes in order, also past a bound (a window by its `close=` file, up to
  15 s, before any SIGKILL, which may leave the X5 to fall back to its disk mode after about 15 s); it waits for app
  mode again, saying so, up to 60 s at each case's first connect. The 15 minutes keep about 6 for what may follow
  each case (its overrun, the clean-up and the end, each with theirs), so if the cases run long the last ones read
  "not run": run them narrowed (`X5_WINDOW_CASES`). With `X5_CAMERA_WINDOW` set, arguments that leave the test out,
  no display, or an `X5_WINDOW_CASES` naming anything but its cases (a typo, `x5guards`, a window case) fail the run
  rather than pass it.
  Run on 2026-12-13 (S9's run: the X5 on firmware v1.13.21 over USB on this Mac, f1fe365's binaries, the user
  present): 10 of 12 passed in 212 s, `x5resume` and `x5player` failed; the end left the camera as it began (8 items
  made and 8 deleted, VIDEO_NORMAL, white balance 2400, idle, released, all 26 processes ended). `x5handover`: each step
  within 2.6 s. `x5held`: the stage 5 item above. `x5clock`: the X5 reports no `clock_offset_s` (null), so the evidence
  is the connects' notes: no agent's connect set the clock. `x5lend`: lent at 4 of 360 frames, the window connected
  0.7 s later, A yielded once its export was done. `x5capture`: the photo's call took 16.6 s after the switch to
  PHOTO_SINGLE (1.95 s), the 3 s clip was taken, the preview still showed pictures. `x5quit` and `x5disc`: passed on
  real recordings. `x5player`: the stage 8b item above. `x5resume`: the window's lane finished both files (A had 4096 B
  at the takeover), then it failed on the album's size: right after the stop the X5 listed the clip at 54,362,894 B
  and served 65,982,815 B, exactly its Insta360 trailer (11,619,921 B) more; likewise 7,935,270 B listed, 19,583,326 B
  served (trailer 11,648,056 B). The run also showed agents' timed clips short by the camera's start: 3 s held 0.868 s
  of video, 12 s held 8.976 s (mcp counted `seconds` from the start's call; the X5 answered starts after 3 to 5 s).
  Fixed in S9b: the timed clip (mcp's own fix, M4 stage 9b below); `x5resume` checks each file against the size the
  camera served it at and the main file against a fresh listing after the downloads (a listing under the file is said, a
  file under the listing fails), says the probe clip's listed size at its answer and 2, 5 and 10 s after, and takes its
  rate from the bytes served and the video they hold; `x5player`'s seeks fit the clip however short; on the X5 a timed
  clip of the run's must hold its seconds within 0.5 s (`x5resume`'s and `x5player`'s). Rerun on 2026-12-13 on 9bc87da's
  binaries (the user present, the camera's 360° audio on): 12 of 12 passed in 198 s; the end left the camera as it began
  (7 items made and 7 deleted, VIDEO_NORMAL, white balance 2400, idle, released, all 24 processes ended). Timed clips
  now hold their seconds: the probe's 3 s held 3.136 s of video, the main clip's 14 s 14.248 s (427 frames). The listing
  never catches up: the probe's `.insv` was listed at 14,692,247 B at its answer and 2.8, 5.7 and 11.3 s after, and a
  fresh listing after the main clip's download was still 11,953,543 B (its trailer, exactly) under the 69,390,690 B
  served. `x5delete`: alone 1271 and 926 ms, 5 items (10 files) in one request 1944 ms, about 887 ms a request and 106
  ms a file.
- [x] **M4 stage 9b left open** (fixes from S9's real-X5 run: a timed clip's `seconds` counted from the camera's capture
  start, `host::Rec::until`; the run's size, length and seek checks). Settled by the rerun above (2026-12-13): the timed
  clips held their seconds plus 0.136 and 0.248 s, and the X5's listing leaves a video's trailer out for good, so
  `album_list`'s description says so (M4 stage 9c); the Library's sizes of camera items stay the trailer short, display
  only, and the thumbnail caches never fetch again for it. On the X5 the clip should hold about its seconds plus half a
  second to a second: S9's evidence puts the first frame about half a second before the host saw the camera capturing,
  and the stop's own way (a status read, then the stop) adds to it; if a camera's first frame came well after its
  capture state says it records, a clip would fall short by the difference (the run's check allows 0.5 s). The camera's
  capture time (`elapsed`) is taken as whole seconds, as everywhere; a bad one could only move the count to the camera's
  answer to the start, no earlier. A just-recorded clip's listed size: right after its stop the X5 lists its `.insv`
  without the Insta360 trailer (exactly); whether a later listing includes it, the rerun's prints say (a fresh listing
  2, 5 and 10 s after the answer, and after the download). Meanwhile nothing X5Desk does goes by a listed size:
  downloads take the size the camera serves (the job's totals and progress, link's sidecar), the verified-copy check of
  `camera_delete` compares with the bytes the camera sent (`job::File::size`), what counts as downloaded goes by name
  (mcp's `local`, the app's `have`), deletes count files, and no free-space check reads album sizes (an export's
  estimate reads the source file). What shows it: `album_list`'s `size_bytes` (capture answers name no size) and the
  Library's tile and Files sizes of a camera item not downloaded, each the trailer short; and the thumbnail caches
  (cam's `album::Cache`, the Library's search entries, `library::find::thumbed`), keyed by the listed size too, would
  fetch an item's thumbnail again (about 3.7 MB from an X5 clip's trailer) once a listing gives its full size.
- [ ] **M4 stage 9d left open** (from S9's checks by hand on macOS: a plain Quit on a minimised window, `finder::close`
  and `App::logic`'s read of AppKit's minimise, window cases `quitmin`, `minidle` and `quithand`; `play`'s refusal text;
  the results recorded in the stage 3, 7a, 7b and 8b items above). By hand since (the menus' stage 3, below): the Dock's
  own Quit on a minimised X5Desk with another app in front brings it back, in front, and asks. A real Cmd-M before Cmd-Q
  is open. A plain Quit (the Dock's, Cmd-Q, a script's `quit`) with nothing unfinished closes the window unseen, as
  before S9d (fix round 2: the handler shows the window only while agents' renders or recording, read at the quit, or
  the user's exports, as the window's pass saw them last, are unfinished, and since the menus' stage 1 also while a live
  output runs or the project has unsaved changes; `minidle` checks it); a user's export that ended since the last pass
  would still show the window for a moment (not tested). `quitmin`'s three rounds, its two checks that the app is active
  included, passed on an unlocked screen on 2026-12-14 (S9d's verification run, on fix round 1's code). Since fix round
  2 every other check of `quitmin`, `minidle` and `reroute` is a plain one, which a locked screen does not skip, and the
  pass's half and egui's stale flag were shown failing on a locked screen (`quitmin` at its first round's `status`,
  `minidle` at its restore). Fix round 3's `quithand` checks the handler's effects with the pass's own restore left out
  (the hook's `norestore`): it fails without the handler's `deminiaturize:` (`status` not shown again) and with
  `finder::ASKS` never stored (`nothing unfinished`; S9d's `EXPORTS`, renamed and widened in the menus' stage 1); its
  unhide fails the case only with its activation out too, as activating a hidden app unhides it. The final code passed
  `quitmin`, `minidle` and `reroute` whole on an unlocked screen on 2026-12-20 (the whole window test on branch
  `macos-menu`), `quithand` all but its check that the app is active. Still to see there: the pass's half taken out
  failing at `quitmin`'s `askclose=` round. macOS's cooperative activation refuses `quithand`'s quit event there, the
  app's own (`aequit=`), so its check that the app is active is "not reached" (`reached_or`, never a failure) and no
  case fails without the handler's activation: that stays a check by hand. `reroute`'s minimised logout catches a
  session's end that shows the window through `finder::close` (its line), not restore code put elsewhere: AppKit's
  restore and activation take effect after the process has ended (a temporary restore before `terminate:` left AppKit
  saying minimised and inactive), and winit closes the windows before `on_exit`. `quitmin`'s other app in front is the
  hook's hide and unhide without activation (`deactivate` left the app active here), not a click on another app's
  window, and its quit event the window's own. Linux is unchanged (egui-winit reads the minimised state there at each
  pass; the window cases are type-checked only here). Still open from S9's list: the logout's end and the time
  applicationWillTerminate is given (the stage 3 item), restart and shutdown, App Nap, Linux's checks by hand (Show
  log's `xdg-open`, the header and the questions, a minimised, obscured or hidden window and its player, a session's
  end), the first stitch on a slower GPU, the player's proxy switch while an agent plays, and a Mac with two GPUs (Host,
  below).
- [ ] **Menus, stage 1** (branch `macos-menu`, design `.claude/notes/menu/design.md` §6 stage 1: a close asks before it
  ends a stream or drops an unsaved project). Settled: a running live output counts as work (`quit::Work::live`, Go live
  on): the quit question lists "Live outputs: they stop" and, with only those running, offers Quit now and Cancel (Quit
  when done never waits for them); the unsaved project's question (`unsaved.rs`, the user's decision "ask everywhere"):
  Save, Don't Save or Cancel before the editor's New and Open… and before every close (the close button, Alt-F4, macOS's
  Cmd-Q and the Dock's Quit), the quit question following while work runs; not asked at the session's end (macOS's
  logout, restart or shutdown: the changes lost, as decided) nor at the lost GPU alert's restart; a failed save cancels;
  Don't Save on a close drops the changes for that close only (`Editor::dropped`, cleared by a new project and by a
  cancelled close); a close while the question is up for New or Open… takes it over; S9d's gate word renamed
  `finder::ASKS` and widened to a live output and an unsaved project, so a minimised or hidden X5Desk shows the
  question; `askclose=` repeatable; window case `unsaved`. Fix round 1: the quit question's Quit when done offered or
  not as it first shows, so its buttons stay put while the work changes; its own close (Quit now, Quit when done's wait
  over) asks the unsaved question first about changes made under it (`App::quit_close`), and a close while it is up
  raises no second question; Save As's pick for the question taken whatever place shows; Save As and Open… after the
  question refused, saying why, while another of the editor's file dialogs is up; the Project popup's New and Open…
  disabled while the question is up. Fix round 2: Open…'s pick asks the question first, the file held and loaded once it
  goes on, when the project got changes not saved since the dialog opened (Linux and Windows leave the window usable
  under it); the test hook's `pedit=` changes the project, so case `unsaved` now checks the quit question's own closes
  reading the project and a close under it raising no second question, and New disabled under the question. Fix round 3:
  the hook's `pedit=` change is made by the next UI pass (none while the window is minimised), as the user's edits are,
  so `logic`'s asks touch no project and `finder::ASKS` misses no edit (case `unsaved` checks it on macOS); the Project
  popup's New and Open… go through one `Editor::want` (unit-tested), and Open… has a press name, `project-open`: case
  `unsaved` checks that it asks and that it is disabled under the question. `App.modified` reads `Editor::modified` once
  a UI pass: on a synthetic 300-clip project (156 KB of JSON) a call took 2.6 ms in a debug build and 0.6 ms in a
  release one, 100 clips 0.9 and 0.2 ms; a generation counter in `Editor` is the follow-up should a real project show a
  cost. Left by hand: `ed.modified()` timed once on a long real project in the running app; with nothing else running or
  unsaved, an agent's job that ends while the window is minimised, then the Dock's Quit: `nothing unfinished`, the
  window left as it is (agents stay out of `ASKS` by `quit::pass_would_ask`'s signature and the store in `App::logic`,
  which no test reaches); the questions by hand on macOS from the Project popup's New and Open…, and Go live then Cmd-Q
  (done 2026-12-16: Cmd-Q, the close button and the Dock's Quit with unsaved changes, Save on an untitled project
  through Save As then on to the close); a real change under the quit question (a saved project, the user's export
  running, a tracking run in the editor ending while the question shows), then Quit now or Quit when done's end: the
  unsaved question, not a close (the window case changes the project by the hook's `pedit=`); Open… on Linux and
  Windows: its dialog up, an edit in the window, then a pick: the question first, Don't Save loading the file, Cancel
  keeping the project; Alt-F4 on Linux (the window case passed there, stage 4) and all of it on Windows by hand; and
  whether their session's end reaches the window as an ordinary close, which would hold a logout up with the question,
  against the user's decision: that goes back to the user. Case `unsaved`'s key step (the screens' keys under the
  question, `keys=s`) came with stage 2's `keys=`.
- [ ] **Menus, stage 2** (branch `macos-menu`, design `.claude/notes/menu/design.md` §6 stage 2: one command table for
  the shortcuts, on every OS). Settled: `menu.rs`'s table (`menu::BAR`: every menu and item, its keys per OS, its rules
  over the published `menu::State`, its kind) and the keymap, which takes the table's Ctrl keys on Linux and Windows
  and, while no menu bar of ours is up, its Cmd keys on macOS (winit's menu keeps Cmd-Q, Cmd-H and Option-Cmd-H): exact
  modifiers, the place digits by position first, a disabled command's key taken, a focused text field's Undo, Redo and
  (off macOS) Ctrl+W left to it, Cut, Copy, Paste and Select All always egui's, F10 taken; egui's own keyboard zoom and
  Cmd/Ctrl+Q off; the editor's Cmd-Z and Cmd-Y code gone; the screens' plain keys only with no widget focused, no popup
  open and no Cmd or Ctrl held; commands run in `ui` (`App.due`), Mark Highlight in `logic`; the hooks `menu=`,
  `menudump=` (the table's side), `keys=` (one spec a line, egui's layer) and `menubar=off`; Help's Edit card and Menu
  commands card from the table; en-GB's "Minimise". New keys on every OS: Settings (Cmd/Ctrl+,), New Project (N), Open…
  (O), Close Window (W), Save Project (S), Save Project As… (Shift+S), Export… (E), the places (1 to 5), Refresh (R; F5
  off macOS), Control-Cmd-F or F11 for full screen, Cmd-? or F1 for Help; Cmd/Ctrl+Plus, Minus, 0 and Ctrl+Q are the
  table's now. Since the merge with the Windows port (2026-12-20) the app type-checks for Windows from the Mac too, the
  menus without a warning (`rc.exe` as a stand-in for `llvm-rc`, Windows port above); they have not been run there, so
  the keys and the popup stay by hand (stage 4). Left by hand: the keys on real keyboards on Linux (the window cases
  passed there, stage 4) and Windows (stage 4), Ctrl+W in a Linux text field, the digit rule on French AZERTY (Ctrl+4
  reaching Stream) and Swiss German (Ctrl+Shift+1 zooming in) layouts, and the keypad with Num Lock off (Ctrl+keypad-4 a
  word back in a text field, no place; Ctrl+keypad-5 is still Stream on Linux, whose Begin key egui-winit gives as the
  digit, and none on Windows, whose Clear it names); on macOS before the bar, what a real Cmd-? (Cmd-Shift-/) and
  Cmd-Plus give egui as their logical key (stage 3 checks them on the bar by hand). Follow-ups the table leaves out
  (design §2.13): Start and Stop Live Preview, built as the shutter's press is, and Webcam Mode (Linux, the popup's) as
  items; Loop Playback, Go to Beginning and Go to End, new keys no screen has; Undo and Redo named by their step, which
  the editor's history does not name; Add X5Desk to an Agent…, an app-menu item after Settings… once Settings can scroll
  to AI agents once.
- [ ] **Menus, stage 3** (branch `macos-menu`, design `.claude/notes/menu/design.md` §6 stage 3: macOS's full menu
  bar). Settled: the table is the whole bar (`menu/mac.rs`: X5Desk, File, Edit, View, Playback, Clip, Camera, Window,
  Help; Services; Quit rerouted as before), built once in the app creator; the Edit responder between winit's view and
  the window; the plain keys shown only while their menu is open; Window and Help registered (Help's search field);
  window tabbing off; the Edit extras off in the registration domain; the bar retitled when the language changes; Help's
  Menu commands card with Hide, Hide Others and Minimize and with the bar's keys as AppKit shows them; `finder::front`
  split from S9d's `close` (the gate in `close` only); the hooks `menu=`, `menudump=` and `keys=` through the bar, and
  `setlang=`; window cases `menubar`, `menuplaces`, `menutext`, `menuedit`, `menumin`, `menumodal`, `menugb`,
  `menushutterbar` and `unsavedbar` (cases 11 and 12 through the bar) and `reroute`'s Quit through it. The spike (design
  §5.3, 2026-12-14; automated on a locked screen, then by hand with the user and unlocked reruns): real key presses
  behave as CGEvents made in the process, not as hand-built `NSEvent.keyEvent` ones, so a disabled item does not take
  its key (winit's view, so egui, gets it; no table command runs of it with the bar up, the keymap being off), ('z',
  Shift-Cmd) matches a real Shift-Cmd-Z, and hidden items fire (Cmd-Y, Cmd-=); window cases build their keys that way
  (`menu::mac::cg_key`, for a US ANSI layout: with another keyboard layout, which the window says, the bar's cases are
  not reached). Cmd-? runs X5Desk Help on German, Austrian, French and Swedish layouts; on US the system's Show Help
  menu takes it (the Help menu's search opens) and AppKit then blanks the item's key, sometimes before any Cmd-? (Help's
  row says so, the dump does not count it). French AZERTY: AppKit relabels Actual Size Cmd-À and Cmd-1 to Cmd-5 Cmd-& É
  " ' ( and takes them on the digit row unshifted (Help's card reads the installed keys where only their characters
  changed); AppKit also localises the hidden second keys (Zoom In's Cmd-= becomes Cmd-* on Austrian, Cmd-` on Swedish
  Pro), which Help's card lists so too; German and Swedish Shift-Cmd-0 (their "=") matches no item and reaches egui,
  which runs nothing (both have an unshifted + for Cmd-+). Display-only plain keys held by hand (shown at once, arrows
  still move between menus, Space and Return pick the highlighted item, letters type-select, a closed menu matches
  none), though Apple's NSMenu.h asks for no item changed in `menuWillOpen:` and `menuDidClose:`: check them again on
  each new macOS. The three registered defaults leave no Edit extras (AutoFill's key is undocumented); an Emoji palette
  pick never reached egui's focused field; Writing Tools is unavailable on this Mac (its default is registered all the
  same). The Undo responder needs the content view's slot (the window's loses `undo:` to NSWindow). A video plays on
  while a menu is open. The Dock's real Quit (unsaved project, window minimised, another app in front) restored the
  window, activated X5Desk and asked; the window case `quithand`'s own quit event (`aequit=`, the app's own) is refused
  activation by macOS's cooperative activation on an unlocked screen, so that one check is "not reached" there
  (`reached_or`, never a failure: the activation is by hand). Found while building: `setServicesMenu:` changes nothing
  after the first menu given (winit's), so the bar's Services takes that menu over. By hand with the user on the built
  bar (2026-12-16, macOS 27.2, a US layout on a keyboard with no Fn key): every menu as designed in en-US, no extras in
  Edit, View or Window, the plain keys shown; Cmd-Z, Shift-Cmd-Z, Cmd-A, Cmd-X and Cmd-V in the search field, Cmd-Z,
  Shift-Cmd-Z and Cmd-Y on the Edit place; the sizes; Control-Cmd-F; Cmd-1 under Add Recording… runs nothing; Cmd-? the
  Help menu's search; Cmd-H; Settings… on the minimised window and the Dock's Quit on it with another app in front bring
  X5Desk to the front; Cmd-Q. It found five faults, fixed since: the Library's search field drew its text too high
  (centred in it now); the full-screen item showed Fn-F (AppKit's doing for an item of `toggleFullScreen:`; the item is
  ours now, AppKit's stands hidden for Fn-F); no dot in the close button for changes not saved (`menu::mac::unsaved`);
  the Library's header moved under the search field as its first letter was typed (the kinds keep their place now, every
  control its width); selected text hardly showed (`theme::SELECTED`). Left by hand: en-GB's menus by eye (window case
  `menugb`); a real Control-Cmd-F on the item as it is now, held for a second too (on, and it stays on); a real Fn-F on
  a keyboard that has the key; the French relabels on the built bar and on Help's Keys page; Austrian's Cmd-*
  (Shift-Cmd-+) and Swedish Pro's Cmd-` as Zoom In, as Help's card lists them (no real press of either tried); Ctrl-F2
  and VoiceOver through the bar; Writing Tools where it is available.
- [ ] **Menus, stage 4** (branch `macos-menu`, the menus' design §6 stage 4: the menus from the logo on Linux and
  Windows). Settled: the logo is a button there and the rail's first Tab stop, and a click or F10 opens the table's
  menus as a popup (`menu/popup.rs`: File, Edit, View, Playback, Clip, Camera and Help as submenus, About X5Desk,
  Settings… and Quit X5Desk at the foot), with the keys, rules, titles and checkmark of the one table; the focus goes
  back in the pass after it closes, Edit's items following the text field it was taken from, whose selection comes back
  with it; a Ctrl key or a function key typed while it is open closes it and acts as without it (Ctrl alone closes
  nothing), and so does the focus going elsewhere; its nodes for screen readers; Help's row "F10: Open the menu"; the
  press names `logo`, `menu-<menu id>` and `menu-<item id>`, which `menu=` uses wherever no bar of the table's is up (so
  off macOS no command goes through the inbox any more: `inbox::Ask::Menu` is macOS's bar's alone); window case `popup`,
  and `menukeys`, `menushutter` and `unsaved` through it. On macOS all of it runs only under the hook's `menubar=off`;
  there the cases pass, on a locked screen too. First run on Linux 2026-12-25 (the Radeon, X11 on an Xvfb of its own
  with Mesa's software presentation, `MESA_VK_WSI_DEBUG=sw`): every window case passes, `popup` (its Ctrl+W step runs
  there only), `menukeys`, `menushutter`, `unsaved` and `discmenu` (whose Disconnect goes through the popup there)
  included, and the app's 416 unit and MCP tests. `hidden`, `hiddenwd` and `playermin` need a window manager there (a
  small one that maps, minimises and restores). `popup` failed once at the end of its first window, the machine at a
  load of 40 and the kernel caches cold: the RAFT stitch still loading at the close passed the exit's bound. Known, not
  run into: the hook's press that opens a submenu does not hold it against egui's hover rule, so a pointer resting on
  another entry of the popup's first level can fail `menuextras` on X11 (`menu-file.recent.<n>: not shown`);
  `Event::PointerGone` injected as the hook opens the popup would mend it. Left by hand on Linux (Wayland and X11): the
  logo clicked, the submenus by hovering and clicking, F10 and the arrows; a pick with a text field focused (Undo, Cut,
  Copy and Paste with a word selected, Select All on the Library's search); F10 held; Ctrl+W in a field and with none;
  Alt-F4 and Ctrl+Q through the questions; Orca reading the logo, the entries, their keys and the checked place. On
  Windows, which no test here reaches: the same with Narrator, Ctrl alone stopping its speech with the menu left open,
  the logo and a submenu opened and closed by Narrator's own command (scan mode: AccessKit's Expand and Collapse there);
  that F10 reaches the window at all and opens no system menu; Ctrl+4 on French AZERTY reaching Stream, Ctrl+Shift+1 on
  Swiss German zooming in, AltGr (Ctrl+Alt) typing its character and running nothing; whether "Quit X5Desk" should read
  "Exit" there (one title on every OS for now). Known and left: text selected in a label loses its selection at a click
  anywhere else (egui), so Edit › Copy has it only through F10 and the arrows; an arrow typed within two passes of the
  popup closing still moves the focus on from the text field that has it again, as egui does within one of a click into
  it; F10 and Escape in one pass (a slow frame) leave a text field without the focus, as Escape alone does; a screen
  reader's Collapse on a submenu that has the focus goes to its first entry instead, and only a second one closes it
  (egui takes the click so); under about 425 points of window height the rail's places overlap (under 390 before the
  small logo).
- [ ] **Menus, stage 5** (branch `macos-menu`, the menus' design §6 stage 5: Open Recent, Find and a Stream menu).
  Settled: File › Open Recent after Add Recording…, as the design orders it (the Library's recent list, the user's opens
  and never an agent's, newest first; each file by its name, two of one name told apart by their folders' as macOS's
  apps do, `menu::recent_titles`; a gone file's item off, as the Library greys it; then Clear Menu, alone and off with
  no file), built on macOS in its `menuNeedsUpdate:` from the entries each UI pass publishes once they change
  (`menu::publish_recents`), in the popup as a submenu of File's; an item opens the file it showed, wherever the list
  has it by then, or nothing (`Cmd::Recent(n, mark)`, `Library::open_recent`; nothing too while the Library's last look
  finds the file gone, the menu drawn before it), and shows a minimised or hidden window first; Clear Menu empties the
  list and its file, and with them the Library's Recent source; the Edit place's media keep theirs (the user's decision,
  2026-12-20: a list of its own, `<config>/x5desk/media`, which takes over the recents it lacks at each start, so all of
  them on the first one with it; a file leaves it only once 20 newer ones were opened). Edit › Find… with Cmd/Ctrl+F (a
  new key on every OS, in a text field too: no field of egui's uses it; macOS's Control+F stays TextEdit's): the
  Library's browser with its search field focused, after a popup's pick has given the focus back, in the command's pass
  only (a later visit to the browser takes nothing over), and no use of the field: the picture search starts at the
  first word typed. A Stream menu between Camera and Window: Go Live (enabled as the Stream place's Go live button is,
  `Live::can_go`) and Stop Streaming, no keys, both the place's own buttons' code (`Live::go_live`, `Live::stop`),
  handed to the output thread at once; stopping still asks nothing, as the button does not. Hook lines `menu:
  file.recent.<n>: opens <path>`, `… changed` and `… gone`, `library: shows: <path>|none`, `library: picture search:
  running|done`, the bar's dump's `menu: dump: file.recent items: …` (Open Recent's items in order as AppKit holds them,
  a mismatch where it holds anything else); press names `menu-file.recent`, `menu-file.recent.<n>`,
  `menu-file.recent.clear`; window case `menuextras` (through the bar on macOS, then with `menubar=off` through the
  popup), which passed on Linux on 2026-12-25, as the unit tests did (stage 4). By hand with the user on the built bar
  (2026-12-20, macOS 27.2), all as designed: Open Recent's titles (two files of one name, a file gone greyed), an item
  opened, one on the minimised window brought back for it, Find… from the Edit place and typing at once, Stop Streaming
  ending a real RTMP stream (to a local ffmpeg), Clear Menu with the Edit place's media kept. Left by hand on macOS: Go
  Live from the bar (the user went live by the Stream place's button; the window case and a trial run performed the
  item, the stream arriving), Cmd-F while the search field has the focus and under File › Open… or Add Recording… (the
  panel keeps it, AppKit disabling our items in its modal session), VoiceOver and Help's search reaching Open Recent's
  files. On Linux and Windows: the popup's Open Recent by pointer and keys, Ctrl+F in a text field and with none, Orca
  and Narrator reading the new submenu and Find…'s key. Not done: `CFBundleLocalizations` (the design's optional item:
  AppKit's own items in en-GB on a British system), left out until conventions §12's test 5 is run. Seen, not this
  stage's: a close within seconds of the first word typed in the search field (a click into it before this stage too)
  waits for the picture search's GPU work (its models loading, burn's kernels) and can pass the exit's bound
  (`_exit(1)`), as the RAFT stitch's can (above); `menuextras` and `menukeys` wait for the search (`library: picture
  search: done`). The cases that need the app active (`quitmin`, `quithand`, `unsavedbar`, `menushutterbar`,
  `menuplaces` with full screen, `menutext`, `menuedit`, `menumin`, `menumodal`) and `menuextras` passed on an unlocked
  screen (2026-12-20), `quithand`'s activation by the handler alone not reached, as macOS refuses the test's own quit
  (the Dock's real Quit is checked by hand, stage 3). Seen once, in a full run on 2026-12-25: after `quithand`'s first
  quit the handler had restored the window, but no UI pass followed and its question was not drawn within 30 s; in 7
  runs of the case alone it came. Fixed on the way: `live::tests::both` compared Syphon's last frame
  with the plugin's before the plugin's last few had arrived (failed 6 of 25 runs, then 0 of 20).
- [x] **Plain keys under the camera's questions** (found by reading in the review of 2026-12-20; older than the menus;
  fixed 2026-12-20). With the Album's Delete question up, a recording opened from Finder or dropped on the window shows
  under it, and Space and the arrows played and stepped it: the camera's and Bluetooth's questions are drawn in the
  screen, so `asks` (`App::ui`) cannot take the pass's keys without taking theirs. `menu::busy` now also knows a
  question, any modal layer of the last pass (`Memory::top_modal_layer`); window case `disc`, its run without an
  agent's recording (`disc-none`), has Sync time…'s over a recording opened meanwhile.
- [x] **`server::render::tests::polls` was flaky under load** (found in M4 stage 3's review, the same at its base
  7137e6c; fixed 2026-12-15): the poller trimmed once early and the count read 2. Not before the first export (the
  poller starts with the first job) but between the test's own jobs: after the first export the test makes a 3200 ×
  1600 JPEG, and the still that follows can live and end between two of the poller's looks, so the poller saw one idle
  spell from the export's end to past the still's preview, longer than the test-only `TRIM` (1 s) under load. The test
  now counts the trims the log shows before its last job is cancelled (each is logged as it is made, none while a job
  is unfinished) and wants exactly one more. With 5 parallel runs, 5 full lib runs and 40 CPU burners it failed 42 of
  50 runs before and 0 of 50 after. `host::tests::taken` ("let go") failed under that load too: a child another
  test was starting held a copy of the queue lock's descriptor from its fork until past its exec. The test now starts
  no child while `kept` has the lock open (`remote::no_forks`; fixed 2026-12-16). With the `remote::` and `cli::`
  tests shuffled, 8 at once beside 40 burners, it failed 4 of 400 before and 0 of 400 after (waiting for the children
  being started only after `kept` returned still failed 1 of 400); full lib runs, 5 at once: 1 of 120 before, 0 of 80
  after.
- [ ] **Two older mcp tests failed once each while committing M4 stage 7b** (five full `cargo test -p mcp` runs on
  macOS; both passed alone and in the other runs): `endpoint::unix::tests::client_only` and `election` together ("a
  stale socket": a closed listener still took connections, as when a child spawned by another test at that moment
  inherited it; macOS std sets CLOEXEC after `socket()`; fixed in stage 8a: their own children, the render worker and
  the `gpu-check` children of the headless host and the worker get their stdio only and what the process inherited,
  `remote::stdio_only`, `remote::tests::stdio_alone`, `inherited_stay`, which ends a copy that outlived the exec; a
  child still holds one from its fork to its exec, so mcp's tests start every child under a shared hold of
  `remote::FORKS` and close the checked descriptors under it alone, fix round 3: `remote:: endpoint::` failed 9 of 10
  runs without the hold, none of 15 with it), and `tests/tools.rs` `held_up` (its download not done within `job_wait`'s
  50 s, on a busy Mac; not reproduced here, see the next item). The window's other children (ffmpeg probes, `lsof`,
  `open` or `xdg-open`, `plutil`, `ditto`), which still started with whatever was open, so that on macOS a socket
  another thread made just then (the endpoint's listener, a client's connection) went with them for their short lives,
  start so too (fixed 2026-12-21): the cleanup moved into a crate of its own, `child` (`stdio_only`, `inherit`, and
  `Only::stdio_only` for a command built in one chain; mcp re-exports both as before; `keeping_by` with its injectable
  `close_range`, `Range`, too), and every `Command::new` of the app, mcp, export and live crates goes through it, the
  tests' too: the window's (`open` / `xdg-open` / `explorer`, `plutil`, `ditto`, `lsappinfo`, `pgrep`, the gpu-check
  child, the lost-GPU restart's exec), the app's unit and process tests' (ffmpeg, `lsof`, `ps`, `ioreg`, `footprint`,
  X5Desk itself), export's and live's (ffmpeg, ffprobe, `lsof`, `pw-dump`, `gst-launch-1.0`). Left as they are: mcp's
  `exec_again` (it marks its own before the exec, `cli::closing`), the render worker's command (`Remote` applies it),
  commands never started (`export::tests::host_env`) and `build.rs`. `remote::tests::cloexec_range` and
  `cloexec_fallback` stay in mcp (they hold `cli::tests::FDS` apart from `cli::closing`) and call `child::keeping_by`.
  New test `child::tests::other_thread`: a thread makes a socket without close-on-exec and holds it so while this
  thread starts a child that counts its sockets, three times; the plain child gets it (the setup's check), the one
  through `stdio_only` does not. Mutations: `stdio_only` returning the command untouched fails it (1 socket); the
  close_range that `keeping` passes failing (the `fcntl` loop macOS runs) passes, and fails with the loop's range
  emptied too; that loop marking nothing still fails `cloexec_fallback`.
  Run: `child`, the full `cargo test -p mcp`, the app's `export::agent::tests::kid*`, `host_env`, `restart_args`,
  `tests/mcp.rs` `again_afresh`, `again_refused`, `nohup`, live's `tests/rtmp.rs`; clippy on the five crates. Only a
  macOS run can show: the macOS-only call sites build (`live/plugin.rs`, `reveal`'s `open`, the Syphon and `obs_mac`
  tests: not compiled here), the `fcntl` loop doing on macOS what it did here, and whether `client_only` and
  `election` stay green over repeated full `cargo test -p mcp` runs and the app's suites.
- [x] **mcp's window-hosting tests failed under heavy load** (OBSERVED 2026-12-16; fixed 2026-12-21). `cargo test -p
  mcp --lib window:: remote::` beside 24 busy-loop threads, other workers' jobs on the machine too (load average 115 to
  180 on its 32 threads), failed 6 of 12 runs, and once without the burners at a load average of 60. None was a fault
  of the takeover itself; one product race turned up beside them:
  - `restarts` and `claim_again` shared one test dir (`Dir::new("again")`): run at once, each removed the other's
    socket and files. `claim_again`'s is `claim` now, and `Dir::new` panics on a name another test took.
  - `deferred`, `split_here`, `claim_again` (and `split`) read the window's camera through the test's own thread that
    drains the worker's reports, which load holds back: Off while the window had seen it On and served. They read what
    the window decided on now (`seen`, its `Me::info`), then wait for the test's copy and for the clock, which the
    connect sends after it says On. `lent_then_now` waits the same way for its host's status, `claim_again` for the
    test's count of the worker's tries.
  - `end_in_answer` ("nothing bound": the socket's file still there) and `drive_panics`: a listener's drop removes
    its file only under the election's lock, without waiting for it, and a child another test was starting held a
    copy of that lock from its fork to its exec (the given-up takeover can still hold it, too). Their listeners close
    under `remote::no_forks`; `end_in_answer` checks that nobody listens rather than that the file is gone.
  - `remote::tests::stuck` read the log as soon as the job finished and the worker was gone: the probe's lines come
    once it answers (under load after the run was settled at its grace's end), the worker's end once it is reaped. It
    waits for both lines.
  - `restarted_submit` and `release_none`: a GPU worker with the test's short idle period can end idle before its
    first request reaches it, which goes to the next one (`leave_race`): one worker more than counted.
    `restarted_submit`'s worker for the submit has the default idle period, and both count from the moment the first
    ended.
  - Product race, found by `can_retry`: `Hosting::can_retry` said yes from the moment the state said Hosting until the
    takeover's task had ended. It is false once the host serves; `served_no_retry` shows it.

  `held_up` (from the item above): its second host downloads at 8 MB/s a connection, and the resumed download took 0.6
  to 0.8 s at a load average of 150; the first host's 0.4 MB/s is only the part it must not finish. 20 runs alone and
  10 of the whole `tests/tools.rs` at that load passed. Its failure now prints the hosts' log, for the next Mac run.
  It failed once in another spot, in a full run at a load average of 60 to 85: "the old worker kept off" found the
  `.part` one 128 KiB chunk longer (2 655 360 to 2 786 432 bytes, the second connection's range) between the next
  host's start and 12 s after the ask, no GET opened meanwhile. Not explained yet: the first host's end had told the
  transfer to stop, and the link's I/O thread checks that after each message it handles.
  Checked: 20 consecutive runs of `window:: remote::` beside the 24 burners at a load average of 124 to 146, each of
  the tests above passing all 20 (an earlier round at 118 to 183 too, before `claim_again`'s count of tries, which
  failed it once); the full `cargo test -p mcp` at the machine's own load of 60 to 135, four runs: the lib passed in
  all four, `tests/tools.rs` in two of the three that got to it. Mutations: the old dir name (`restarts` panics),
  `can_retry` without the fix (`served_no_retry` fails), no claim before serving (`deferred` fails at "connected
  before it serves"), the fake host's listener kept (`end_in_answer` fails), the worker's end not said (`stuck`
  fails). Left, each failing once or twice in 60 runs under that load: `hand_back_waiting` (1.06 s against a 1 s
  bound), `hold_tries` (the lock held 2.1 s against 1 s), `leave_race`, and `encoder`, `encoder_idle`, `hand_back`,
  `lost_submitting`, `lost_submit_window`, `lost_beside`, `wedged_waits`, `remote::tests::tools` (the test build's
  1 s stuck watchdog fired on a healthy render); `end_in_runtime` (its socket's file, as `end_in_answer`'s), and
  about 15 more `!d.sock().exists()` checks after an end can meet the same held lock. Outside the lib, in the full
  runs: `tests/attached.rs` `asks_across_hosts` failed 2 of 4 (a host attached a moment before says the window's
  connected camera is not connected), `tests/render.rs` 2 of 3 (`cancel`: a run not there yet; `blur_status`,
  `backend_panics`).

  The rest, second round (t_dc0de3f7, 2026-12-21): each was looked at for test timing or a product race.
  - Product race, `leave_race` (and `encoder_idle`, `release_none`, which failed the same way, "ended (exit code
    0)"): a worker's end was told 500 ms after its exit was seen, its reader done or not; a reader held up that long
    missed the idle exit's `bye`, so the call it left unread failed instead of going to the next worker. Once the exit
    is seen, `remote::Gated` ends the reader when it read the pipe empty (a grandchild may still hold it), and the
    wait is a 5 s backstop for a reader stuck in a line. `bye_late` (the reader held 1.5 s in the line before the
    `bye`) and `reader_ends` (a grandchild holding the pipe: the reader ends at once, not at the backstop) show it.
  - Product race, `asks_across_hosts`: the window's camera worker puts its newest report into a new tee before it
    acks the lane, but an attached host read it only once its pump got to it; a call right after the attach saw the
    default, "not connected". `Host::launch` applies what the tee holds before the host serves (`attach_sees_camera`).
  - Product race, `held_up`'s late chunk: the link's I/O thread looked at a cancel only after each message, so the
    message that came next (one 128 KiB chunk, up to a heartbeat after the cancel) was still written, after the
    host's end had handed the download on. Data for a cancelled transfer now fails it unwritten (`link`
    `cancel_waiting`). The late bytes were the file's own at their offset, so a resume read them right (reasoned from
    the code; not tested).
  - Test timing, the 1 s watchdog: under load a healthy render went a second without a step its host saw (whole runs
    failed together with it, at load averages of 85 to 100). Renders are watched at the app's periods in the test
    build too; a test that means a run to stall marks that job for 1 s (`Shared::watch_quick`).
  - Test timing, the socket's file after an end (`end_in_runtime` and the other `!d.sock().exists()` checks): a
    listener's drop now holds `remote::no_forks` in this crate's tests, so no other test's child holds the election's
    lock then (`drop_waits_forks`); the hand-made holds in `end_in_answer`, `drive_panics` and `stale` are gone.
  - Test timing, bounds of wall time: `hand_back_waiting` checks the log has no wind-down line (the waiting export was
    settled by the sweep) and the end within `END`; `hold_tries` that the elector got in while the takeover went on;
    render.rs `cancel` waits for the fake's submit to begin (the cancel had come before it, so the job never reached
    its lane: correct, and no run(2)); `blur_status` checks the rate is the frames' over the run's time less the pass
    (the fake ran at 31 fps against `> 55`; no GPU is used, so the Radeon lock is not the cause); `backend_panics`
    renders 30 frames held until the job failed, not 300 against a 10 s wait. Beside them in the render loop:
    `refusals` counted a second start of a GPU that was already up (a job reserved as the first start ended), which
    the trait's start answers at once: the fake does too now; `timed` accepts the refusal said while the camera has
    not begun yet.
  Checked, beside 24 busy loops: `window:: remote::` 30 runs at a load average of 54 to 99, every named test passed
  all 30 (one run failed on `lent_then_now`, `lease_at_answer`, `lease_from_answer`, `split_here`; main failed 7 of
  60 such runs, those among them); `tests/render.rs` 20 runs at 44 to 112, `cancel`, `blur_status` and
  `backend_panics` all 20 (`refusals` 3 and `timed` 1; after their fixes 20 more at 56 to 128, all passed);
  `tests/attached.rs` 20 runs at 101 to 132, all passed; `held_up` alone 20 runs at 118 to 131, all passed; the full
  `cargo test -p mcp` at the machine's own load of 74 to 95 and `-p link --features sim` passed. Mutations: the
  500 ms back (`bye_late` fails), the reader not ending at the exit (`reader_ends`), no pre-read of the tee
  (`attach_sees_camera`), the drop without the hold (`drop_waits_forks`), the sweep leaving waiting exports
  (`hand_back_waiting`), the lock not let go at `HOLD` (`hold_tries`), the quick period ignored (`stuck`,
  `stuck_timed`, `wedged_waits`, `lost_beside`, `watchdog`, `blur_runs`), the link's check removed (`cancel_waiting`,
  5 of 5), the rate over the run's time (`blur_status`), no cancel of a run whose submit returned after the cancel
  (`cancel`); `refusals` and `timed` changed only what they accept, not mutation-checked. Left: the window's lease
  tests under load (t_4a21b8db).

  Final check (t_d269facb, 2026-12-21), on main 054feb3, which has the three items below (`Seen::Silent`, the lease
  tests on the host's deadline, the rare flakes): `cargo test -p mcp --lib -- window:: remote::` beside 24 busy loops
  passed 120 of 120 consecutive runs (logs `target/scratch/logs/final-*.log`), 11 to 12 s each. The load average
  was 30 to 34 once the burners had warmed up (12 to 30 in the first 15 runs): the machine was otherwise quiet, well
  under the 85 to 180 at which the flakes above were seen, so this shows no regression rather than that a load of
  100 or more is safe. The full `cargo test -p mcp` without burners at a load average of 3 to 5 passed (246 unit,
  attached 31, camera 2, capture 19, render 28, tools 11) in 2 min 32 s wall, against main 9b6ef58's 3 min 20 s at
  about 80: the suite's binaries run one after another and their times are mostly fixed waits (capture alone 61 s).
  Left: a run at a load of 100 or more, when the machine is that busy again.
- [x] **A split window made an idle headless host yield for nothing when the host answered slowly** (found by
  `split_here` under load; fixed 2026-12-21). `window::tests::split_here` failed 2 of 90 runs of `window:: remote::`
  beside 24 burners (load average 65 and 98; logs `mcp-load-flakes-2/target/scratch/logs/{base-48,new-19}.log`). The
  test's `camera_connect` got "X5Desk moves into its window; call again in a few seconds", which means the host had
  been asked to yield before the call began, while it held no camera. Verdict: a product race, not test timing. A
  split window looks at its endpoint every `AGAIN` (`endpoint::seen`), and a host that did not answer within `SEEN`
  (2 s) counted as one that cannot say, like an older `x5desk mcp`. So the window asked it to yield as at first. A
  yield then gets `ANSWER` (20 s; 3 s in tests), and an idle headless host gave it: its agents' calls were refused,
  its downloads stopped, and the window then found the camera still another process's and split again. On a machine
  slow enough this could repeat every `AGAIN`, against the split's rule of no yield for nothing. Now a look nobody
  answers in time is `Seen::Silent` and is looked at again at the next `AGAIN`; only an older host
  (METHOD_NOT_FOUND) or one that closes the connection is still asked. A wedged host that holds the camera is now
  shown as split ("in use by another process") rather than "did not answer"; the window doesn't host either way.
  The lease and `RETRY` timing is not involved: an idle host yields at once (no `Busy`, no lease). The lease tests
  failed in the same two runs only because the same stall hit them. Checked: a 3.5 s stall of the test's runtime
  right after the headless host starts (all four workers blocked) failed `split_here` in 6 of 6 runs before (the
  look `Unknown` after 2.08 s, the window then took over) and passed 3 of 3 after. The new `split_slow`, a host
  that answers the look 0.5 s past `SEEN`, gets no yield. Mutations: `Seen::Silent` not waited on in `looks`, and
  `seen` mapping silence to `Unknown`; each fails `split_slow` with "only looked at: [look, yield]". Under load:
  `split_here`, `split_slow` and `split` passed all 30 consecutive runs of `window:: remote::` beside 24 burners
  (load average 62 to 129, other workers' burners too). Three other tests failed there once each and belong to
  sibling cards: `remote::tests::idle`, `timed_unbegun` and `lent_then_now`. The unfixed branch had passed
  `split_here` in 60 of 60 such runs (load average 81 to 131), so the flake is too rare to show the fix by
  counting. The deterministic stall above is the evidence.
- [x] **The window's wait to take over a busy host lapsed in tests under load** (OBSERVED 2026-12-21; fixed
  2026-12-21). `window::tests::lent_then_now` ("still lent": the host's camera Connecting), `lease_from_answer` and
  `lease_at_answer` ("no longer waits" in the host's log) failed in 4 of 60 runs of `window:: remote::` beside 24
  busy loops at a load average of 85 to 98 on main, and together in 1 of 30 on `kanban/mcp-load-flakes-2`. Probes in
  the host's yield and the window's ask loop, 29 runs at a load average of 84 to 131, decided each:
  - All three: test timing. `lent_then_now`'s window asked every 1.0 to 1.1 s (1.4 s of the test build's 2.5 s
    wait to spare); the other two ask a fixed `RETRY` after the host's answer (1.5 s to spare). In the failed run on
    the branch the host logged each test's ask connecting, then 2 s later the lapse and the answer, all three in the
    same second: the whole test process stalled longer than the wait left, the asks already in hand. The test
    build's `host::LEASE` is 4 s now (3 s to spare; the app's 15 s leave 10). `lease_from_answer` and
    `lease_at_answer` check the host's deadline instead of racing it (LEASE after the held write was let go; at least
    `ACT` past the wait's start after a lend that gave up) and ask again at once; `lent_then_now` waits for the asks
    to carry the wait a whole `LEASE` past the end it had, not a 3 x `LEASE` sleep.
  - Product race beside them, in `lent_refused`'s asks: after a lend the window tried its own connect for up to the
    host's `retry`, then slept a whole `retry`, so its next ask came two `retry`s after the answer the wait counts
    from (0.48 to 0.50 s of 2.5 s to spare in every run; in the app 5 of 15 s). A delay past that lapses the wait
    while the window waits: the host takes the camera back and connects under it. The window now waits only the rest
    of the `retry` after the claim. `lent_asks_on_time` (claim refused for the whole `retry`) reads the steps of the
    host's deadline: under two `retry`s.

  Checked: the four tests passed all 40 consecutive runs of `window:: remote::` beside 24 busy loops, other workers'
  jobs on the machine too, at a load average of 49 to 130 (one run failed in `remote::tests::dies_at_once` and
  `encoder_idle`, outside this item). Mutations: no renewal at the answer (`lease_at_answer` fails), nor at the lend
  (`lease_from_answer` fails), an ask that keeps the wait's end (`lent_then_now` fails at "still lent"), the
  window's sleep a whole `retry` after the claim (`lent_asks_on_time` fails, 2.00 s, 3 of 3). Not done: a stall of
  the test process longer than 3 s would still lapse a wait; the app's 10 s margin was not tested under load.
- [x] **Rare mcp load flakes on main** (seen once each in 60 runs of `window:: remote::` beside 24 burners on bafa497,
  none in 30 on `kanban/mcp-load-flakes-2`; fixed 2026-12-21 on `kanban/mcp-rare-flakes`, first on that branch, then
  rebased onto main once main had it). Verdicts: (a) fixed by `kanban/mcp-load-flakes-2`, (b) test timing, (c) a
  product race. None was (c).

  | Test (`window::` but last)   | Failure on bafa497                         | Verdict  | Change                     |
  |-------------------------------|--------------------------------------------|----------|----------------------------|
  | `lent_again`                  | "tried again while it waits"               | (b)      | `Sim::refuse`              |
  | `split`                       | not hosting 10 s after the user's Connect  | (b)      | 30 s wait, more said       |
  | `unplugged`                   | `assert!(done)` after `end(hs, END)`       | (b)      | `end(hs, ENDS)`; watched   |
  | `yield_stuck`                 | `assert!(done)` after `end(hs, END)`       | (b)      | `end(hs, ENDS)`            |
  | `end_in_attach`               | "the socket went with the attach" (1 s)    | (a), (b) | 10 s wait; end in END      |
  | `timed_unbegun`               | Busy, recording since 8.05 s, until 119.95 | (b)      | sim capture's `held`       |
  | `remote::tests::dies_at_once` | `retry_in` 1.32 s, not over `RETRY[0]`     | (b)      | checked against time since |

  - `lent_again`: the test lifted the sim's claim after a 400 ms sleep, under load after the lend's claim (the host's
    1 s `RETRY`) and its last plain connect had gone; a lend is claimed once, by design. `Sim::refuse` refuses the
    next n connects instead: the first claim is refused, the next goes through, whenever they come.
  - `split`, `unplugged`, `yield_stuck`: all in run 60, with `encoder_idle` and `lost_submit_window`, whose fake
    renders went 3 to 8 times slow then. `end_blocking` kept its bound (the helper's 10 s check passed); only the end
    task was not done within END's 7 s, and `yield_stuck`'s end has nothing to wait for (the takeover aborted, no
    host): its runtime did not get to run, no end deadline was overrun. The two end with `ENDS` (30 s; the end has to
    finish, END's bound is not what they test), the helper allows 10 s past any bound, and `split` waits 30 s for
    Hosting, as the file's other waits do, printing the camera's state and notes if not.
  - `unplugged`, too (in review, once, at a load of 90 to 120): after a fixed `RETRY * 3` sleep it asserted one look at
    `Waiting { !lent }`, but a re-ask past `endpoint::ANSWER` (3 s) under load leaves the window `Client { "did not
    answer within 3 s" }` until its next ask after `AGAIN`, which is ordinary behaviour. The test now watches the whole
    `RETRY * 3`: each look is `Waiting { !lent }` or that `Client`, the host's lease is never lent, and the host's and
    window's connections stay `(On, Off)`. Take over now counts only while `Waiting`, so it is pressed again until the
    window hosts.
  - `end_in_attach`: a listener's drop left the socket's file for good when a fork held a copy of the election's lock
    (034a9b1 waits for forks now), or 1 s was short. The kept files stay locked meanwhile, so 10 s still fails an
    attach that waits for them; its end is bounded by END, not 1 s.
  - `timed_unbegun`: the fake camera began at its fixed 8 s lag before the busy answer came (the start's 5 s wait, then
    3 s), and the host counted correctly from the begin. cam's `sim::Capt::held` lets the camera begin when the test
    says; the check allows for `host::LATE`, past which `until_s` shortens.
  - `dies_at_once`: `retry_in` counts down, and was read 1.7 s after the second failure. The check is that `retry_in`
    and the time since the second check began add up to at least `RETRY[1]`.

  Checked: the 7 tests (`--exact`) 60 runs beside 24 burners at a load average of 109 to 134 (other workers' jobs
  too), all passed; 15 runs of all of `window:: remote::` at 112 to 131 passed too, with a probe in the tests' scope
  that saw no wake 300 ms late, and no end in them took over 1.6 s, so that stall was not reproduced. Mutations, each
  failing its test: a lend's claim not tried again (`lent_again`), an unbegun recording counted from its ask
  (`timed_unbegun`), the sim's `held` ignored (`timed_unbegun`, capturing at once), the second failure scheduled at
  `RETRY[0]` (`dies_at_once`), the window asking with `want_camera: true` (`unplugged`: caught by its state check, and
  by "never lent" with the state check disabled). After the rebase onto main 9b6ef58, the 7 tests 60 runs beside 24
  burners (load 32 to 52) and 60 beside 48 (35 to 57; the machine was otherwise quieter than before), all passed.
  Left: what slowed run 60 is not known; other `assert!(done)` after
  `end(hs, END)` in `window/tests.rs` share that exposure.
- [x] **A headless host never cancelled the run of a submit under way at a device loss** (found in M4 stage 4b's fix
  round, the same since M3; fixed 2026-12-15): `Shared::lost` marked the job, so it was settled failed with the loss
  `GRACE` after, but no cancel reached the run its submit then returned (the runs already on their lanes are
  cancelled); after a false loss (a probe that timed out) it rendered on into a `.part` that was removed.
  `server::render::submit` now cancels the run it gets back when its `Live` carries a mark: on a job being submitted
  only `Shared::lost` puts one (headless; the watchdog marks runs only), so the run ends cancelled and the job is
  settled failed with the loss at the poller's next look. A window's host is unchanged. `submit_lost` checks the
  fake's run is stopped; it failed before the fix.
- [x] **Activity listed jobs of one ms in record order** (M4 stage 4b's fix round 2; fixed in stage 5b):
  `activity::host::read` sorts by `(at, job::seq)` as `job_list` does (`activity::tests::read_order`).
- [x] **Link idle timeout 30 s against the app's 10 s USB watchdog:** a camera that takes data but sends nothing was
  given up after 30 s (`IDLE`). 10 s since 2026-12-16 (the user's choice), for the link (no inbound byte; the camera
  heartbeats about once a second) and for a transfer that gets nothing (`link::io`). The simulated camera
  (`link::sim`) now answers each of the link's heartbeats with one, as the X5 heartbeats too: without it cam's
  `silent_time`, whose muted clock write leaves the link with nothing inbound, lost its link at 10 s.
- [x] **The header said Wi-Fi** between the bus reporting the camera gone and its session's end (2026-12-06). The
  header's line, the rail's chip and Activity's download rows took the link from the bus (app mode: USB, else Wi-Fi);
  the camera worker now keeps the session's own link (`Info::net`, set when a connection starts) and the three read it
  (`camera::tests::link_named`). Since the dead-link fix the simulated unplug ends the session 7 ms after the bus
  report, so the plain `cdrop=` stall no longer shows it; a build with the bus reported 3 s early showed Wi-Fi before
  and USB after (`target/small-scratch`).
- [x] **Library panic when the album emptied** (2026-12-04). A debug build on the user's other machine panicked (index
  out of bounds in `Browse::key`) on switching from Settings to the Library after the camera's link was lost: the
  details panel read the tiles, which index the album, before the grid made them again, and the camera's tick had
  emptied the album since (also with the Library showing, or an album relisted shorter). The tiles are now made at the
  top of `Library::browse`; `library::tests::album_gone` panicked before the fix.

- [x] **Hook runs and the real X5** (the user, 2026-12-01: build it). An app run under `X5DESK_TEST` with `camera=` and
  no `replay=` used to follow the real USB bus and auto-connect (the stage-1 screenshots of 2026-11-29 connected to the
  plugged-in X5 and set its clock). Now a hook run reaches a real camera only with the token `realcam`: without it the
  app follows no USB bus (also when `replay=`'s simulator fails to open), connects nothing over USB or Wi-Fi, opens no
  Bluetooth adapter and no Webcam Mode UVC device, and says on stderr what its tokens asked for; `x5desk mcp` under
  `X5DESK_TEST` without `--sim` likewise (no bus, mount table or connect). `replay=`, `ble=sim|sta`, `webcam=<file>`,
  `mount=<dir>` and `--sim` stand in as before; the cargo tests with `X5_CAMERA*` are unchanged. Since 2026-12-02
  `realcam` reads the mount table too (`main::disks`), so the X5 in U-disk mode shows.
- [x] **Station mode** (the camera on the user's network): removed 2026-12-27. A real X5 answered 505 while
  it switched its Wi-Fi, reported a join and then no station connection, and at its address there took connections and
  never answered a sync (0 bytes in 30 s). Its own network works.
- [ ] **Connect over Wi-Fi** (one click, 2026-12-27). Works with the real X5 on macOS 27.2.1 (the user, 2027-01-01): the
  live preview started by itself, Disconnect brought the network before back, and white balance set from X5Desk worked
  in 360° Live. His first try that day had failed to join, -3900 "tmpErr": without the Location permission macOS names
  no network, so X5Desk asks for it now. Left: try it on Linux with NetworkManager, where only the simulated camera and
  a stand-in for this computer's Wi-Fi ran. No test joins the camera's own access point: it can take this machine
  offline. Windows joins no network itself yet (`ble::wlan::CAN`).
- [x] **Activation.** Dropped (the user, 2026-11-29): X5Desk does no camera activation. The question was how the
  firmware reacts to setting 19 = 0 or 100 (`WRITE_SETTINGS[19]`).
- [x] **Untried settings** (2026-11-29, fw v1.13.21; logs in `target/cam-scratch/logs`). The Insta360 app writes none
  of 14 (mute), 76 (flicker), 88 (language), 66 (video encoding), 17 (button press) for the X5 (mute and language have
  no callers; flicker and button mode are on no X5 page; the encode write is another lens type's dialog), so none was
  written. Read only: 14 true while clips record audio (not the recording mute), 17 {0,0,0,0}, 66 0 (H.264) while the
  clips are HEVC (not the codec), 76 0 (auto), 88 0.
- [x] **Self-timer** (2026-11-29). No double delay: with the timer stored at 5 the camera takes the photo when the
  shutter comes, as with 0 (shutter to capture 1.96 s against 1.40 / 1.50 s, at 1/4 s in the dark), and never reports
  a self-timer state. The app counts down itself too and sends TAKE_PICTURE without the timer.
- [ ] **Unconfirmed on X5 firmware** (checked 2026-11-29). Settled:
  - Highlight marks (record 10): see "Highlight marks in auto edit"; `insv::marks`, `Trailer::marks`.
  - Records 18 (editing) and 26 (APEI): absent on all 24 X5 videos on hand and the new clips; `GET_FILE_EXTRA` 26
    answers 400. Guess: APEI comes only after the camera's idle analysis (option 181) ran on a file.
  - AEB: the X5 merges nothing; AEB 3 / 7 gives 3 / 7 pairs of unstitched `.insp` + `.dng` under one timestamp, #26
    group type 4 (PHOTO_HDR), index 0, 2, 4…, identify the first `.insp`; #74 0 (EXTERNAL) on the `.insp`, 3
    (EXTERNAL_V2) on the `.dng`. HDR on: stitched `.jpg` + `.dng`, #74 1 (INNER); off: `.jpg`, #74 2. The TAKE_PHOTO
    answer names the last bracket only, after 21.5 s (3) and 45.9 s (7) at 72 MP: the link's photo wait is 90 s now
    (was 30). The listing's metadata carries #26: `album::group` joins a shot's brackets into one item (kind 4, one
    identify, one directory; bracket order; key, metadata and thumbnail of the first, the EV 0 one), cards and folders
    alike from their trailers; `capture_photo` answers every bracket's files from a listing begun after its answer
    (2026-11-29: AEB 3 on the X5, six files, listed, downloaded and deleted as one item; the user's choice, with
    `capture_photo` returning the whole group). Not joined (the Insta360 app joins them): burst, interval, starlapse,
    AEB night, star trails, loop and dash-cam recordings, split files.
  - Favourites: reading (201) works; setting (176) answers 400 on and off, with the album URI and with the camera's
    own path, so it stays behind `untested`. After deleting marked test files the camera kept their 7 entries.
  - Audio mode (#61): 9 is AI wind reduction (every two-channel X5 file on hand), 10 the 360° audio setting
    ("Four-channel AAC", above). `/CONF` has no audio key and the app writes no audio setting (it parses option 109,
    wind reduction, and never writes it). Open: 11, from the camera's own audio setting on its screen, a short clip
    (the user).
- [x] **Firmware file.** Dropped (the user, 2026-11-29): X5Desk does no firmware updates. Left unread: the X5 `.bin`'s
  format and signature checks; request 235 exists, but an upload goes to `/upload_fw` with no control message before it.

## Host

- [x] **Exit race: GPU workers outlived `main`** (2026-12-04). A debug build on the user's other machine (Radeon 780M,
  validation layer installed) died with SIGSEGV as the user quit: the RAFT still worker dropped its stitcher's
  pipelines while libc's exit handlers tore the validation layer down. Every thread that owns GPU state now starts
  through `gpu::spawn` (21 threads); `main` waits for them after `run_native` returns (`gpu::settle`), then for burn's
  queue (`stitch::sync`); the window's close stops the editor's and the lab's runs (`on_exit`); a panic on the window
  thread waits the same way. Bounded: 5 s after the close, `_exit(1)` (no exit handlers), restarting first if the
  lost-GPU alert asked. Shown on the Radeon by closing during a RAFT still (raft dropped its state 46 ms after
  `run_native` returned; with the fix `main` waits for it); `gpu::tests::exit_order` fails without the count. Open: a
  run with the validation layer; the MCP host's cubecl tail (its lanes are static, never dropped); the `AGAIN` restart
  not run.
- [ ] **RTX 4090 PCIe link.** Thousands of link replays; training stalls in `cuStreamSynchronize`, and a crop dump
  lost the device on 2026-11-10 (Xid 32 in ffmpeg's decoder). Cap the link at Gen3, or change the OcuLink cable or
  adapter. At gen 3 (2026-11-23, `target/level-scratch/unlevel`): ten track footage runs of 57–2117 s under the stall
  watchdog, NVDEC decode, none stalled or lost the device; the replay counter stayed at 18,558 (5,015 rollovers) from
  23:08 to 23:44 over the longest of them.
- [ ] **GPU fallback gaps.** Since 2026-11-29 the app and the MCP host take the Radeon when the 4090's device doesn't
  open, the host also when it fails its self-test with an error (`video::Gpu::first`; hooks `gpu-open-fail`,
  `gpu-check-fail`, `target/gpu-scratch`). Since 2026-12-01 the host does the same when its self-test child crashes or
  hangs on it: the child names each adapter before touching it, and the host skips that one for the process and runs the
  child again at once (`Agent::kid`; hooks `gpu-check-crash`, `gpu-check-hang`, `target/gpu2-scratch`; checked with both
  GPUs listed, the 4090 never opened). Changed: an adapter that crashed is not tried again in that process while another
  is tried, even one failing only with errors. Since 2026-12-02 the window remembers a lost device (the user: "pop up an
  alert and let the user decide"): wgpu's device-lost callback (in the window replacing cubecl's) writes `gpu-lost`
  beside the settings file (name, vendor, device, driver, when, how), and so does an error the policy sees first (it
  polls once); a start without `--gpu` that would take it (Automatic's, or the Settings pick, also when that pick is
  missing) comes up on another adapter and asks: keep for now (asks again), always use this one (GPU to use; marker
  cleared), try the lost one again (marker cleared, restarts with the same arguments); only one adapter: no alert,
  Graphics notes it once (hooks `gpu-lose`, `lost=`; `target/lost-scratch`; simulated with `Device::destroy` on the
  Radeon, the 4090 only listed). Found: wgpu-core calls the callback synchronously when it first sees a loss, before any
  error; DeviceLost errors reach no handler; after a loss the window ends on egui-wgpu's renderer panic, not on the
  policy. Since 2026-12-06 a child that ends with a non-zero code and no answer after naming an adapter (a driver's
  `exit()`, an abort turned into a code) counts as a crash on it (hook `gpu-check-exit`, `target/small-scratch`; on
  the Radeon alone and with both GPUs listed, the 4090 never opened); one that exits 0 that way still counts as an
  error. Since 2026-12-16 the window runs the same check at every start (the user: "Do the test on every
  start."), in a child before its device opens (`export::agent::Check`, awaited at `gpu::open`'s first `take`, the
  window's adapter listing hidden behind it): on Automatic's adapter; or the Settings pick alone, then Automatic's order
  without it; or `--gpu`'s alone. The GPU lost last time is `--skip`ped. An adapter that fails is passed over for the
  process as on the host (Settings' Passed over, stderr). With none passing (one adapter alone too), the window starts
  anyway on what it would have taken, less adapters a child crashed or hung on while another is left, and Graphics
  says "GPU check failed" (`gpu::CHECK`). `--gpu`'s failure is said, never switched. No marker: the next start's check
  finds it again. Since 2026-12-17 a failed start check also shows an alert, the lost GPU's in its place and style
  (`settings::alerts`, `ask`; the user: "yes to the alert"). When the check passed over the GPU the start would have
  taken, the alert names it and the check's words, says which GPU runs now, and offers Keep using this one for now (it
  checks again at the next start) or Always use this one (the Settings pick). With none passing, or `--gpu`'s failing,
  it says X5Desk runs on that GPU anyway and video may not decode or show right, with OK alone. No Try again: no marker
  keeps the failed GPU out, so the next start tries it first anyway. Once per start (`settings::Check::chose`); a lost
  GPU's alert first, the check's once that is answered, none after Try the lost one again. Hook `check=keep|always`
  (`settings::tests::check_alert`, no GPU; `agent::tests::window_failed`). The app's tests on the Radeon after the
  reboot (2026-12-17, main e2a3a50, with the sample clips): 305 unit tests passed, 3 ignored, and `tests/mcp.rs`'s 31.
  In a real window 2026-12-20 (release 212b0cb, COSMIC, `target/window-scratch/alert.sh`, screenshots in its `shots`):
  each alert's texts and buttons, Keep, Always (the pick written), the lost GPU's alert first and the check's after its
  Keep; "another GPU" with the Radeon listed twice (two copies of its ICD manifest), so the NVIDIA driver never loaded.
  Hooks `gpu-check-*` drive it (`agent::tests::window_check`, fake children; `target/startcheck-scratch`).
  On the Radeon +57 ms a start (median; check 67 ms, about 10 ms hidden; the child's 50 ms poll made it 101 ms, now
  5 ms). A child that hangs holds the window's start up to `CHILD` (20 s) before the next adapter is tried. In real
  windows 2026-12-20 the start waited 30 ms for it (median of 10, the first 169 ms), and 20 s for a hung one. Not run:
  the 4090, macOS. On macOS (2026-12-04) wgpu's Metal backend reports vendor 0,
  device 0 and no driver for every adapter, so one skipped adapter skipped them all and the host could open one its
  child passed over: the host now tells adapters apart by name too, and burn's cache dir adds the name where both ids
  are 0 (`0000-0000-Apple-M4`); a start whose every adapter crashed, hung or ended without an answer (one alone: every
  Apple-silicon Mac) fails with those and no step, not step 1's "no GPU to try" (`gpu-check-crash` on the M4;
  `gpu-check-exit` not run on macOS yet). A Mac with two GPUs not tried.

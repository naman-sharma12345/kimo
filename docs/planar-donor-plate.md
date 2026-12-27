# Measured planar clean donor assembly

`assemble_planar_donor_plate` is a native, read-only plate-output command.
It does not paint, generate, inpaint, remove arbitrary objects, infer
occlusion, or mutate a project. It uses 2–8 distinct, artist-reviewed donor
pictures from the same actual lossless shot. Explicit visibility allows
each donor to be incomplete so long as at least two agree wherever the
target selection and its one-pixel clean collar require coverage.

1. Prepare a zero-origin, project-rate, native-size, video-only FFV1 MKV.
   Use a current managed scene-linear project and disable frame blending,
   legacy decoder HDR tone mapping and automatic color retagging
   (`frame_blend_conform=false`, `hdr_tonemap=false`,
   `color_tag_sanity=false`). Declare the source gamut and transfer explicitly.
   Place its head untrimmed, at unit speed, without any effects or drivers.
2. Measure a positively oriented planar region with `track_features` and
   `fit_track_homography`. Review raw feature identity, plane validity and
   held-out residuals. The command uses the track ROI as its support domain,
   not an extrapolation outside measured reference geometry.
3. Author an opaque registered KIMOPX01 binary region mask in the target
   frame, and one independently authored visibility mask per donor frame.
   Exactly RGB=(0,0,0) or (1,1,1), A=1. For the target, 1 is replacement;
   for donors, 1 is visible/eligible material. No partially valid pixels or
   inferred visibility. SHA256 each exact mask and retain its provenance.

Example request (IDs, paths and hashes must be replaced with actual ones):

```json
{"fit_id":"fit1","expect_source_sha256":"<full source digest>","target_frame":0,
 "region":{"path":"region.kimopx","sha256":"<full digest>"},
 "donors":[{"frame":1,"visibility":{"path":"visible-1.kimopx","sha256":"<full digest>"}},
           {"frame":2,"visibility":{"path":"visible-2.kimopx","sha256":"<full digest>"}}],
 "min_visible_donors":2,"min_heldout":6,"max_heldout_p95_px":0.25,
 "max_disagreement":0.15,"path":"new-clean-plate.exr"}
```

The original tracked file and project/source state must still match the
full-byte fit binding. The command verifies the actual self-contained
FFV1 demuxer, native canvas, video-only stream and decoded zero-origin CFR
timestamps, rather than trusting filename/rate metadata. Sequential
original-only checkout matches the fit's decoded clock. Distinct donor
frame numbers and distinct decoded raster hashes are required; this is
not proof of statistical independence or physical ground truth.

For every required target center, evaluate H_donor × inverse(H_target)
in KLT's integer sample-center coordinates. The target cell and all
nonzero bilinear donor tap footprints must be inside the measured plane;
each tap must also lie in the original raster and have visibility=1.
Do not clamp a missing sample or renormalize a partially visible footprint.
The selected region must leave a clean 8-neighbor one-pixel collar.

All visible mapped RGB triples must agree in every channel within
`max_disagreement` (absolute working-space linear units). Collar
samples must additionally agree with the *existing target* pixel.
After these checks, choose the whole RGB triple minimizing total L1
distance to the others (earliest actual donor frame breaks a tie).
Preserve signed RGB and over-unity radiance. All nonselected FLOAT RGBA
samples are retained bit-for-bit, including the collar. No output is
published until every check succeeds, the scene-linear FLOAT RGBA EXR
reopens sample-exactly, and the original source and mask hashes are
rechecked. The no-clobber hard-link publication refuses an occupied
destination. Returned fit rows/digests and donor selection counts support
audit; source files and project history remain unchanged.

Bounded scope: first 512 source frames; at most 120 sequential decode
positions from the first tracked frame; 524,288 selected and 1,048,576
region/collar pixels; eight donor frames; configured process/session
memory plus an explicit 1 GiB retained allocation ceiling. Require real
opaque finite working RGB; no proxies, retimes, rolling shutter, animated
exposure correction, moving geometry, transparent foreground/background
separation, automatic masks, or arbitrary unaligned formats. Validating
agreement after a shared fit cannot prove true physical correspondence,
so independently inspect the plate and its surrounding geometry.

For controlled real-stock evidence (official OpenEXR SDK, NumPy, Pillow and
FFmpeg required), run
`python3 tools/validation/planar_donor_stock_proof.py KIMO_MCP SPEEDBOAT_WEBM NEW_OUT`.
The script verifies the CC0 original SHA1, lossless raw RGB16 codec round-trip,
four actual translated/obstructed source pictures, different incomplete
donor masks, known plane translation independently measured on the selection,
unchanged 0.25px fit and 0.15 RGB admission thresholds, actual EXR output and
exact exterior. A separate native process renders the withheld original
stock frame, which was never imported into the assembly session. MSE
improvement is only for this deliberately controlled fixture. Do not cite
it as arbitrary real-world inpainting accuracy.

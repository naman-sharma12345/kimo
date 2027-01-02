# Reviewed rectified stereo integer disparity utility

`measure_verified_rectified_stereo_depth_sequence` measures sparse/dense
**conditional integer patch correspondence** from actual synchronized
reviewed stereo plates. It does not manufacture a complete beauty Z AOV.
It produces a numerical utility and a directly compositable matte in one
atomic output package. Use it for deriving a known depth-band mask, routing
verified numerical depth channels, evaluating stereo plate alignment, and
identifying gaps that require further review, not recovering unseen imagery.

## Inputs and calibration

Provide four distinct canonical, hash-pinned verified sequences: left,
right, left validity and right validity. All must be original straight
FLOAT32 EXR in exactly the same raster, gamut, white reference, frame
identities and exact rational clock. The two per-view validity plates
must have RGB exactly 0 or 1 with A=1. Only valid picture samples must be
opaque and each RGB channel in [-64,64]. Invalid picture samples can retain
finite signed HDR and partial/zero alpha; they never influence a match.
The tool also pins every actual source manifest and frame's native physical
file identity across all roles (Unix device/inode; Windows full native 128-bit FILE_ID_INFO,
with unsupported or zero identifiers refused instead of a legacy fallback). It
refuses two paths to the same physical file via hardlinks; independently
authored distinct physical files with identical bytes remain valid. Each
actual handle remains held across the bounded transaction, with identities
checked at admission, checkout and final original verification.
Mark disocclusions, mixed-surface discontinuity support and other unreviewed
pixels invalid in each actual camera's separate validity plate.

Declare `rectification_profile:`
`"parallel_common_focal_equal_principal_point_horizontal"`, exact integer
`rate_num/rate_den`, positive `common_focal_px` and physical
`baseline_meters`. The two plates are already rectified and registered
under parallel cameras, equal principal point and common focal length.
The engine neither infers nor authenticates acquisition calibration;
the caller is responsible for reviewing it. Left x maps to right x-d
with positive integer disparity d. These assumptions and a genuine
correspondence yield camera-axis Z=f*baseline/d, not ray length.

Choose a bounded disparity range (1..128, 2..64 candidates) and window
radius 1..5. Declare actual photometric residual, min horizontal patch
texture, min center horizontal texture, uniqueness margin and ratio,
minimum accepted fraction and depth interval. The separate center gate
is the minimum of both immediate horizontal center-to-neighbor mean
absolute RGB differences, independently in each actual camera. This
refuses a flat center whose surrounding patch borrows contrast from a
neighboring edge. It does not guarantee scene geometry: mixed-depth
patches, repeating structures, non-Lambertian surfaces and unreviewed
occlusion can give convincing but incorrect integer correspondence.
Review boundaries and use the utility conditionally; no hidden-data
inference, interpolation, optical flow, subpixel claim, calibration
recovery or confidence probability is provided.

A left or right center is qualified only with complete valid support for
every candidate, not merely the best one. The entire candidate footprint
must be present and reviewed. True horizontal patch texture is the mean
of horizontal adjacent absolute RGB differences inside the window.
Photometric cost is actual mean absolute RGB difference across the
registered pair's patch. A single reused disparity integral stores
nonnegative RGB differences and exact support counts; independently
choose left and right best disparity. Arithmetic envelopes conservatively
bound summed-area cancellation. The incumbent's upper cost must pass the
residual limit and beat the lower bound of **every** other candidate by
the supplied margin and ratio, rather than just the nominal runner-up.
Both actual center and patch texture are required. An exact reciprocal
integer match at the actual right index is mandatory. Remaining pixels
are UNKNOWN, not filled in. The explicit minimum accepted fraction can
fail the complete transaction; zero permits a fully unknown output.

## Output

The absent destination receives one atomic, no-clobber directory:

- `frame_XXXXXXXX.exr`: left-indexed full-float **raw non-color** named
  channels `Z,D,VALID,COST,MARGIN,MATTE`. No scene-color tags. Z is
  positive conditional camera-axis meters, D integer px, VALID=1
  signifies accepted photometric correspondence, COST is nominal mean
  RGB SAD, MARGIN is nominal runner-up cost minus winner cost, MATTE=1
  exactly when the **unrounded binary64** derived Z=f*baseline/d is within
  the inclusive authored depth band, before separately rounding Z to
  FLOAT32. A stored Z that rounds onto an interval endpoint is not by
  itself sufficient to infer MATTE membership.
  UNKNOWN is six exact +0 words, including VALID=0. Do not interpret
  numeric Z=0 as camera depth; carry validity alongside Z. Acceptance
  is conditional photometric evidence, **not** certified true geometry.
  Downstream named-data extraction can route `Z` and `VALID` as a
  numerical utility without a color transform.
- `manifest.json`: deliberately distinct schema
  `kimo.verified_rectified_stereo_utility.1` with exact image/frame/clock,
  reviewed raw SHA256, and canonical interleaved little-endian FLOAT32
  hash order Z,D,VALID,COST,MARGIN,MATTE. Not a verified picture sequence.
- `band_matte/`: ordinary native verified straight FLOAT32 RGBA
  sequence with RGB=MATTE and A=VALID. Unknown is transparent zero,
  accepted outside-band opaque black, accepted in-band opaque white.
  This known-valid mask is directly ingested/replayed as an ordinary
  straight matte. It is not original beauty or a depth map.
- `provenance.json`: exact reviewed original role manifests/hashes,
  calibration/gates, frame-specific source decoded word hashes, raw and
  matte hashes, separately accounted support, outer texture, center
  texture, residual, uniqueness and reciprocity unknown reasons, coverage,
  accepted disparity extent, conservative texture/margin, cost and work.

Source originals are verified before staging, at checkout, and again
before the final staged-output verification at publication. The potentially
long live-source rehash runs first; the complete child and parent staged
physical files are then fully rehashed against their exact producer
receipts, and both exact member/type sets and file stamps are rechecked
just before one outer no-clobber commit. The stage is private; this is not
a filesystem-wide lock against a malicious same-UID process after the
last check. Failures remove private stage and neither mutate the
project nor overwrite an existing destination.

Bounded CPU/working-memory profile: maximum 2,097,152 pixels/frame,
128 million streamed candidate-pixel work units/frame and 640 million
aggregate; work accounts for disparity sweep plus two patch/center
texture passes in each view. At most 32 million output texel-frames,
160 million source/raw/matte role-pixel visits, 8 GiB reviewed original
bytes and active process resource limits. No dense disparity cube is
retained. The external validity/source structure is essential.

## Reproducible stock test

`tools/validation/verified_rectified_stereo_depth_stock_proof.py`
authors actual CC0 stock-derived controlled rectified stereo views with
separate visible foreground/background, true independent camera support,
deliberate flat/repeated texture, signed HDR and invalid hidden/partial-alpha
words. It uses the official OpenEXR SDK to author and read full F32 files
and a separate brute-window RGB SAD oracle for every disparity in each
actual view (no native summed-area implementation). It reports the
negative control without center-local texture, including actual wrong
mixed-depth patch correspondences, then independently checks the stricter
center gate and a separate externally reviewed boundary-validity fixture.
It never claims these controlled derivatives are real photographed
stereo acquisition or that the gate resolves every possible scene.
It verifies exact unknown words and actual metric disparities, independent
source/clock/coverage, no fake depth on fully unknown input, direct named
raw-data routing, matte timeline ingest/replay, same-stat and late consumed
source pin races, physical hardlink aliases, a FLOAT32 rounding-boundary
witness, actual late staged output mutation and extra-member races during
final source rehash, typed refusal and atomic no-clobber publication.

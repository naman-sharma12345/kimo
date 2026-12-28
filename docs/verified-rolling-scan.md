# Calibrated rolling-shutter scanline rectification and matchback

The native `warp_verified_rolling_scan_sequence` tool turns a reviewed
FLOAT32 scene-linear EXR shot into an associated-alpha picture package.
It accepts authored calibration and projected planar motion, not an
estimated camera or optical flow. The same map is available in both
directions so a VFX insert made at a common reference time can be
rendered with the plate's declared rolling line timing.

## Declared acquisition model

Supply the source directory and complete reviewed manifest SHA256, a new
destination directory, the exact source frame clock `rate_num/rate_den`,
a positive reduced exact rational `readout_seconds` (no greater than a
frame period), a reduced `reference_fraction` of readout in [0,1], the
`scan_direction` (`top_to_bottom` or `bottom_to_top`), and one exact
ordered frame entry with `source_frame`, two-vector
`velocity_px_per_second`, and `acceleration_px_per_second2`.
The requested clock and each source frame identity must agree with the
reviewed package. This is an instantaneous exposure-at-row specification.

Raster coordinates run from edge 0 to edge W or H, with pixel centers at
half-integers. For observed y, the relative time is

- top to bottom: dt = (y/H - reference_fraction) * readout_seconds;
- bottom to top: dt = (1 - y/H - reference_fraction) * readout_seconds.

The numerator and denominator are calculated exactly as integers before
the f64 conversion. At each actual row-center knot and the two raster
edges, define d(dt) = velocity * dt + acceleration * dt²/2. The observed
point q = (x,y) corresponds to the ideal reference point p = q - d(dt).
The explicit model between knots is piecewise affine, **not** evaluation
of an unreviewed sub-line exposure trajectory. Negative x/y are allowed;
actual source support is clipped, not extended beyond the raster.

`operation: "rectify"` maps observed rolling footage to the reference
raster. `operation: "matchback"` uses the exact inverse of the declared
piecewise-affine scan map on a reference-time image to synthesize
matching line skew. The inverse is derived strip by strip from the
*same* calibrated knots, rather than changing a sign in a new motion
model. Continuous quadratic derivative bounds and positive monotone
strip scales prevent folds and multiple interpretations of row timing;
rectification vertical scale must remain in [1/16,16], absolute
horizontal shear no greater than 16. Forward/inverse checkpoints are
audited. Both input and output use the same reviewed raster size.

## Rendering and refusal contract

The engine integrates the actual sample-centered bilinear picture
reconstruction within each source cell, affine strip and destination
pixel. Nonnegative degree-2 integration weights and the source's
associated signed/HDR RGB and physical alpha are accumulated in f64,
then converted to FLOAT32. Source edge reconstruction is clamped only
inside actual geometric support. Missing support contributes
transparent zero, not edge padding, fabricated scene content, or
opaque black. Independently, an oriented strip-union exterior boundary
Green integral measures each output pixel's geometric support, detects
internal coverage inconsistencies, and reports integrated area, full,
partial and unsupported pixel counts. A request with
`require_full_coverage: true` refuses real unsupported raster geometry.
Geometric support is independent of source opacity.

Zero motion is still **area reconstruction**, not original point
samples or a bit-exact pass-through. In exact arithmetic it agrees with
the ordinary identity mesh area reconstruction; different f64
accumulation orders may give a different last F32 bit.

The profile supports up to 4096 in either raster dimension, 4,194,304
texels in one frame, 120 ordered frames, 32 million reviewed source
texel-frames, up to 360 million charged raster operations per frame and
1.8 billion aggregate. Current engine resource limits may impose a
lower cap. Strip layout validation is linear in row count; there is no
pairwise strip-intersection search. Non-finite, folded, excessive,
under-resolved or otherwise unsupported geometry and resource overages
are refused. Source files are fully hash-verified before sampling and
again before atomic package publication. The output is independently
decoded/hash-verified during publication; no prior destination may be
overwritten and no partial visible package is published. No project
mutation is required. Ordinary verified EXR ingestion can then use the
output receipt.

This profile does **not** infer motion, calibration, scene geometry or
depth; handle arbitrary 3D motion, parallax, occlusion or nonrigid
subjects; recover light integrated over a nonzero within-line shutter;
estimate hidden image detail; or restore a photographed plate's
original pre-resampling samples. It does not claim a real camera was
used to capture the controlled rolling test fixtures.

## Independent proof

Run `tools/validation/verified_rolling_scan_stock_proof.py <native-mcp-binary>
<stock-folder> <new-output-folder>`, with the official OpenEXR Python
SDK and the reviewed CC0 footage used by neighboring native proofs.
The script authors genuinely distinct controlled rolling derivatives of
speedboat and mountain stock using independently evaluated rational row
timing, then requests native correction and matchback in both scan
directions. Its destination-first oracle horizontally integrates the
source tent antiderivative and splits each output-row integral at actual
source y knots, support edges and all half-integer horizontal offset
crossings. Two-point Gauss is exact for each resulting cubic interval.
This is independent of the native source-cell polygon clipping kernel.
The full decoded associated RGBA FLOAT32 arrays, geometry coverage,
exterior zeros, landmarks and reported boundary and inverse audits are
checked. Straight HDR line references overlay the stock to independently
measure before/after line skew, alongside signed values and partial
alpha. The proof also exercises neutral-area agreement, verified EXR
ingestion, clock/identity/source pins, invalid alpha and folded/full
coverage/occupied destination refusals. The comparison preview is only
a display transform over the actual native proof outputs; it does not
alter EXRs.

**Measured final native checkpoint `b08da3a87071`**
([portable proof receipt and original stock attribution](assets/verified-rolling-scan-proof-b08da3a8.json)).
The official OpenEXR SDK 3.5.5 reopened all 12 native 160×96 images.
The destination-first polynomial oracle matched 736,698/737,280
associated FLOAT32 words exactly, with maximum absolute error
5.96046e-8. The 5,574 unsupported-geometry pixels remained exact
transparent zero RGBA. Maximum native independent boundary discrepancy
was 4.30212e-15 pixel area and calibrated forward/inverse discrepancy
1.42109e-14 px. Actual controlled stock reference-line RMS error fell
from 5.67607 px to 0.007159 px across both scan directions. Neutral
area agreement with the ordinary static mesh implementation matched
61,342/61,440 words exactly, maximum error 5.96046e-8; the two
rolling-scan neutral implementations were identical. No original
point-sample identity is claimed. All 15 typed malformed, folded,
unsupported, stale-source and occupied-destination requests refused
without project or package mutation; three new native EXRs independently
ingested as verified originals. Independent SDK reads of the earlier
and final candidate images matched all 737,280 complete associated
FLOAT32 words exactly. This proves the declared controlled projected
scan model, not an unknown physical camera or real sensor calibration.

![Actual CC0 controlled rolling-scan derivatives, native rectified plates and inverse matching skew.](assets/verified-rolling-scan-stock-w37.png)

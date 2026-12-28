# Reviewed capture-calibrated refractive backing turnover

`replace_verified_refractive_backing_sequence` extends **spatial**
compositing beyond the same-pixel model of
[multi-backing extraction](multi-backing-extract.md). It measures a
single *shared* displaced backing coordinate for each image sample from
controlled registered capture pairs, along with additive foreground
radiance and separate RGB transmission factors. It then evaluates that
reviewed model on a separately verified target backing. Examples include
a controlled pane, optical distortion element, or thin glass with
color-dependent absorption and an opaque frame.

It does not recover scene geometry, refraction direction in 3D, lens
dispersion, arbitrary scattering, caustics/reillumination of a changing
environment, or a general operator across multiple rays. A measured
point-remap is valid only for the reviewed backing/capture setup. Multiple
arbitrary response functions can agree on a finite heldout set; passing a
single heldout capture is **not** proof of physical independence or of a
universally correct optical response.

## Input and exact registration

Supply these named `inputs` with distinct actual canonical directories,
each an existing `kimo.verified-exr-sequence.1` manifest and its exact
lowercase SHA256:

- `black_backing`, `white_backing`, `x_ramp_backing`, `y_ramp_backing`
- `black_capture`, `white_capture`, `x_ramp_capture`, `y_ramp_capture`
- `heldout_backing`, `heldout_capture`
- `target_backing`

Every role is a physically registered, controlled original opaque
scene-linear FLOAT32 RGBA sequence with exact matching raster, frame
numbering, rational rate, gamut, white luminance and alpha=1. Do not
normalize incompatible inputs into apparent agreement. Upstream camera
alignment, equal exposure, stable lighting, and backing registration must
be established by the operator. Alpha is not an optical coefficient here.
The output is ordinary straight opaque RGBA, not a reusable scalar matte
or RGB-coded data/STMap file. Each target is newly composited from the
reviewed pairs.

The four training references are exact monochrome patterns:
`black=0`, `white=1`, `x_ramp=x / next_power_of_two(width)`, and
`y_ramp=y / next_power_of_two(height)` at zero-indexed sample centers.
These dyadic sample values are exactly representable as FLOAT32 words.
The engine checks every actual RGB word (not just the path or request
description). Every backing is a different decoded raster; a heldout
backing must have genuine non-affine sample texture along both axes.

## Radiometric fit and evidence

For each output sample, the bounded model is

```
C_k = P + T * B_k(q)     // independent RGB multiplication
P = C_black
T = C_white - P          // each channel in [0,1]
q_x = next_power_of_two(width) * dot(T, C_x_ramp - P) / dot(T,T)
q_y = next_power_of_two(height) * dot(T, C_y_ramp - P) / dot(T,T)
```

Use a single shared coordinate q and explicit positive bilinear
reconstruction of the reviewed backing at its original pixel centers.
Do not extrapolate, clamp missing ray footprints or independently
choose a coordinate per channel. All nonzero transmissions must satisfy
the explicit reviewed minimum. If all channels are exactly opaque,
the model is the measured P, with no background dependency. A signed
or HDR foreground is legitimate, including opaque contributions and
nonzero light in a fully transmissive channel; no invented scalar alpha.
Coordinate admission is strict even at boundaries. Unsupported
subpixel footprints or underidentified positive transmission refuse.

The fit is computed in f64; the actual P,T,q model used to render
is explicitly encoded in FLOAT32. All training roles must pass the
reviewed max absolute residual using the original fitted model, the
encoded model, and the encoded model's actual FLOAT32 picture rounding.
The encoded coordinate must remain inside its supporting centers and
within 1/1024 pixel of the fitted coordinate (encoding bound only).
For each axis, derive a conservative coordinate interval radius from
positive transmission, training mismatch and neighboring FLOAT32 half-ULP
uncertainty in the captured black/white/ramp words. At least one active
channel per axis must resolve 1/16 pixel or better even with these rounding
errors. Very large additive HDR can otherwise erase the measured spatial
signal. This does not estimate or certify camera/photon noise.
The independently withheld capture must then pass the same checks with
its *actual* textured reference at q. It never selects coefficients,
repairs a fit or relaxes the threshold. Its prediction must differ from
all four training predictions by at least the explicit reviewed separation
for each transmitting output pixel. Exact zero-throughput channels do not
escape response checks; only completely opaque pixels bypass the
spatial-informativeness requirement. Additionally, at each transmitting coordinate, test all fully
supported positive/negative half-pixel perturbations along each axis. Both
the fitted and encoded model must resolve a local transmitted response by
at least the heldout separation on each axis. Texture elsewhere cannot
stand in for missing evidence where the refraction actually looks. No scattered-ray approximation or
nearest-color fallback. Learned coordinate and throughput precision are
limited by the actual reviewed FLOAT32 measurements.

Explicit bounds for required numeric gates:

- `min_transmission`: 1e-4..1 (each positive channel).
- `max_training_residual`, `max_holdout_residual`: 1e-7..0.01 absolute
  working-light units.
- `min_holdout_separation`: 1e-5..1 working-light units, strictly greater
  than both twice the allowed heldout residual and the sum of the
  training + heldout residual gates. The heldout backing also requires
  at least that much measured non-affine second-difference texture on each
  raster axis, rather than another flat color or calibration ramp.

Strict identity P=0, T=1, q=the same original target center copies all
target pixel words, including signed zero. The final render uses the
validated encoded model and a separately reviewed target. It preserves
signed/HDR values without a transfer, gamut, exposure or display transform.

## Execution and transactional guarantees

The command reads one exact numbered frame per role from bounded private
SHA256-verified snapshots. It checks all 11 actual originals before work
and again before atomic publication, comparing reviewed full bytes rather
than timestamps. The new directory must not exist. No input, project,
project history or existing destination is modified. Failed validation
abandons staging rather than publishing partially processed frames.

Limits: 1..16 exact matched frames; each axis 3..4096, up to 8,388,608
pixels; 220 million aggregate decoded frame-role pixel visits subject
to tighter session `max_samples`; up to 8 GiB total encoded inputs;
finite input RGB magnitude ≤1e6; checked session/process memory permits
the live decoded roles and bounded output. At most seven decoded input
pictures plus output are retained; source references are checked and
released individually. The scoped CPU implementation is O(role-pixels),
not an all-pairs registration search. All ordinary EXR output members
reopen with the existing normal verified sequence reader and match their
producer word SHA. Original exact frame numbers, rational rate and color
registration persist for ordinary `ingest_verified_exr_sequence`.

## Reproduce the independent stock proof

`python3 tools/validation/calibrated_refractive_backing_stock_proof.py KIMO_MCP STOCK_DIR NEW_OUT`

Requires ffmpeg, NumPy, Pillow, the official OpenEXR Python SDK and the
reviewed CC0 originals `speedboat.webm` and `mthood.webm` with digests
defined in the driver. The calibration pairs are independently generated
from *known controlled* fractional common coordinates, RGB attenuation,
signed/HDR foreground and an opaque rim. The actual novel target uses
licensed stock; its full native pixels are compared to a separately
evaluated direct bilinear reference. Exterior identity and ordinary
native EXR reingest are verified. The withheld textured capture includes
a deliberately distinct HDR measurement chart on separate stock. A
two-lobe optical response is constructed so all four affine calibration
captures match **exactly**, but independent withheld texture differs;
the native operation must refuse the whole package. Other explicit
negative cases exercise duplicate roles/backings, incorrect exact
calibration pattern, low transmission, chromatic coordinate disagreement,
unsupported footprint, noninformative heldout, stale equal-size and
same-mtime source original, late nonopaque input and occupied output.
The comparison panel uses actual native pictures versus a same-pixel
no-warp control and the new target; the PNG transform is display only.

**Measured checkpoint `cbad4f82fdc4`** ([portable proof and source
attribution](assets/calibrated-refractive-proof-cbad4f82.json)):
the official OpenEXR 3.5.5 SDK reopened two native originals. All
122,880/122,880 output words matched the independent direct transport
oracle exactly, with 20,258 protected identity pixels and 16 typed
refusals. The intentionally wrong two-lobe model shared all four affine
calibration captures but missed the withheld textured response by
0.18381 in signed working-light units. It refused the whole package.
Both the globally textured but locally flat heldout and the HDR capture
whose rounding admitted an 8.258-pixel coordinate uncertainty were
also refused. The accepted maximum encoded-coordinate error was zero
and the maximum capture-rounding bound was 0.00001711 pixel.

![Actual native outputs, novel target and same-pixel control.](assets/calibrated-refractive-stock-w33.png)

**Larger native study**: run
`python3 tools/validation/calibrated_refractive_loupe_study.py KIMO_MCP STOCK_DIR NEW_OUT`.
A 960×540 front optic with explicitly authored curvature-like remapping,
tinted transmission, thin rim and additive HDR glints was independently
calibrated and composited on actual CC0 coastal stock. All
2,073,600/2,073,600 output words matched the independent target oracle,
with 375,138 specifically protected exterior pixels exact; measured
maximum displacement 47.09 pixels. This is an authored calibration
showcase, not a claim of captured optical hardware or physical 3D glass.

![Native calibrated loupe on actual CC0 footage (display-only sRGB PNG).](assets/calibrated-refractive-loupe-w33.png)

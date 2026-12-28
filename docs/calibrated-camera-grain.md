# Reviewed measured camera-grain matching

`match_verified_camera_grain_sequence` adds a controlled, measured noise
workflow for integrating clean VFX composites with a calibrated camera/plate
noise profile. Existing creative grain remains unchanged. This command
does not invent a film-stock model from one noisy still, remove existing
grain, reconstruct lens geometry, estimate arbitrary captured camera
electronics or infer noise from a textured subject. Its target should
already be the reviewed clean or appropriately degrained composite.

## Review the actual measurement setup

Inputs are five distinct reviewed `kimo.verified-exr-sequence.1` package
directories, each with the exact manifest SHA256:

- `low_flat`, `high_flat`: 8..16 independent full-frame neutral uniform
  acquisitions at separately known low and high linear-light RGB levels.
- `heldout_flat`: 8..16 independent acquisitions at a separate intermediate
  neutral level, **never used to fit** the model.
- `target`: the new opaque scene-linear composite (1..16 exact frames).
- `amplitude_mask`: matching opaque EXR frames of exact grayscale noise
  amplitude [0,1]. Zero copies the target word-for-word; 1 applies the
  full measured profile. Fractional values scale the added stochastic
  amplitude, not geometric alpha or a color grade.

All roles use the same pixel raster, linear Rec.709 gamut, reference
white luminance, rational frame rate and explicit opaque FLOAT32 RGBA
picture contract. The target and mask additionally have identical exact
frame numbering. Training and heldout acquisition frame numbers are not
assumed to represent the same scene at the same time: they are reviewed
distinct captures, and duplicate decoded calibration raster identities
are refused even under differently numbered EXRs.

Declare low/high linear measured levels in [0,16] with a separation
at least 0.05, and heldout strictly separated within the interior
10%..90% of that interval. A physically meaningful measurement requires
uniform neutral illumination and unchanged acquisition/optical setup
including exposure mechanism, processing, sensor mode and sampling
geometry. Those conditions must be reviewed by the operator; identical
headers, unique byte identities and matching finite statistics cannot
authenticate a physical acquisition. No gamma/display normalization or
resampling is performed.

## Measured bounded noise model

For every neutral calibration exposure subtract the declared scalar
linear RGB level. Stream the actual residuals in f64, keeping the full
3×3 RGB covariance and marginal third/fourth moments. Also measure
full-channel cross-covariances at spatial offsets
(1,0), (0,1), (1,1), (-1,1), (2,0), (0,2), (3,0), (0,3),
and temporal lags one and two actual calibration frames. Compare each
quadrant's covariance and each actual frame's covariance to the pooled
covariance to refuse obvious spatial heterogeneity and alternating
variance. Evaluate per-frame mean discrepancies in absolute scene units
and relative to their own measured channel scales (at most 0.15 standard
deviation). Compare covariance of the per-pixel temporal-mean residual
multiplied by the frame count to pooled covariance; this detects
persistent fixed patterns or temporal persistence inconsistent with the
independent-frame noise model. Check marginal kurtosis against a reviewed
Gaussian-like gate. These are finite measured diagnostics, not proof that
all unmeasured moments and offsets match a camera.

Fit the affine RGB covariance **only on the two training levels**:

```
S = (C_high - C_low) / (high - low)
R = C_low - low*S
C(s) = R + s*S
```

Both read covariance R and signal-dependent covariance S must be
strictly positive-definite by a checked Cholesky factorization with
resolved positive pivots; an unphysical/ill-conditioned estimate refuses,
never projected to the nearest PSD matrix. Measured marginal training and
heldout variances must be 1e-10..1 in scene-linear squared units, and
calibration residual magnitude ≤4. Fit shared horizontal and vertical
lag-one correlations by normalized full-matrix least squares over the
training values; each coefficient must lie within [-0.49,0.49].
For each axis, choose normalized real two-tap weights a,b satisfying
a²+b²=1 and a*b=rho. The separable kernel predicts the observed horizontal,
vertical and diagonal correlations and zero beyond one pixel on either
axis; compare all measured cross-channel matrices, including negative
diagonal direction and farther lags. No learned cross-channel spatial
kernels, long-range noise, nonstationarity or temporal correlation.
The withheld stack must independently pass covariance predicted at its
actual measured level and all diagnostics. It never chooses coefficients,
seeds, clipping, acceptance tolerances, or the new target.

Explicit gates (no defaults): `max_frame_mean` 1e-6..0.1 in
scene-linear units; `max_covariance_error`, `max_spatial_error`,
`max_temporal_error` 0.005..0.25; `max_fixed_pattern_error`
0.02..0.5; `max_stationarity_error` 0.025..0.4;
`max_kurtosis_error` 0.05..1 absolute deviation from three.
Matrix errors are maximum absolute element discrepancy normalized by the
corresponding marginal standard-deviation product. Gates are checked
against both training and heldout where applicable.

## Native deterministic application

Determine target signal from its actual scene-linear Rec.709
luminance (0.2126 R + 0.7152 G + 0.0722 B). Every *active* pixel must
lie within the calibrated levels; no extrapolation, brightness clamp or
negative-luma guess. Signed RGB channels and HDR remain permitted where
their luminance is in range. Exact zero mask bypasses the signal model
and retains all target words, including signed zero and untouched HDR.

Synthesize spatially white RGB innovations by independently keyed
24-bit midpoint uniforms, summed in groups of twelve, centered and
standardized to unit variance. This gives a bounded Gaussian-like
innovation with marginal kurtosis approximately 2.9, not an exact
Gaussian, Poisson counting process or physical emulsion simulation.
Filter with the calibrated separable two-tap weights, using a truly
stationary one-pixel negative-coordinate halo (no clamp at image
edges). Apply the Cholesky factor of C(s) to the three filtered
innovations, scale by reviewed amplitude, and add it to target
scene-linear RGB in f64 prior to the final FLOAT32 cast. Preserve
opaque alpha and signed/HDR outputs without display clipping, no
renormalization of each random frame and no target-dependent fitting.

An exact unsigned 64-bit `seed` encoded as 16 lowercase hexadecimal digits
(including leading zeros), exact source frame identity,
pixel coordinate, and channel form domain-separated deterministic
counter keys. No mutable random stream, render-order dependence or
frame-local reset. The arithmetic distribution is deterministic under
the implementation; this is not a claim that distinct platforms or
future math implementations have already been certified bitwise.
Repeated execution with exact sources and seed must reproduce the
same picture words; a different seed produces fresh noise while
zero mask remains identical.

## Atomic turnover and resource bounds

All inputs open as bounded private SHA-reviewed original snapshots;
every manifest and original member is rechecked before processing and
again before publication. Only the new, absent destination directory is
published, after all ordinary output EXRs independently reopen with
the exact expected producer FLOAT32 word hashes. Failures at any frame
remove staging rather than publishing partial work, or modifying the
project and its history. Resulting package is standard opaque straight
scene-linear EXR and can be ingested normally.

Each sampled flat role has 8..16 independent captures and at least
32,768 actual pixels across captures; all roles have exact registered
16..4096 raster axes, at most 8,388,608 pixels; aggregate calibration
pixel samples at most six million, all decoded role-pixels within
the configured session budget, and eight GiB total encoded inputs.
Calibration work is bounded by the fixed set of spatial/temporal lag
matrices and moments; keep only the current and prior two residual
frames and per-pixel mean accumulator instead of a whole shot.
Synthesis needs two innovation rows and one target/output frame.
Output uses checked memory/pixel allocation and cancellation.

## Independent real-stock reproduction

`python3 tools/validation/calibrated_camera_grain_stock_proof.py KIMO_MCP STOCK_DIR NEW_OUT`

Requires NumPy, Pillow, ffmpeg, official OpenEXR SDK and the reviewed
CC0 speedboat and Mount Hood originals. Independent NumPy Gaussian
innovations generate known controlled flat acquisitions with true
read/shot covariance and independent separable correlations, including
the separately generated withheld intermediate level. This fixture is
not a claim of measured real camera sensor noise: actual stock is the
new composite, flat calibration is controlled synthetic radiometry.

The script independently computes *all measured matrix moments* from
the calibration arrays and compares them to native receipts. It also
checks the fitted R/S and lag factors against known truth. The actual
SDK-reopened new scene-linear stock frames, authored flat witnesses and
signed/HDR graphics are compared statistically after whitening residuals
by the known theoretical covariance, including spatial and temporal
lag covariance, mean and kurtosis. All protected target words are exact.
Same-seed rerender and changed independent heldout both reproduce
the native output exactly; changed seed changes active pixels only.
Native verified ingest reopens and pins output originals. Negatives
exercise repeated calibration capture, wrong neutral level, nonphysical
PSD, heldout covariance mismatch, nonshared/longer spatial lags, temporal
correlation, fixed pattern, frame/region variance nonstationarity, source
hash substitution, wrong clock, bad late mask/alpha, active target
outside calibration and an occupied destination. The panel displays
native output and amplified measured difference; this does not change
original FLOAT output data.

**Measured final production checkpoint `ac0082ee8ff4`**
([portable measured proof, receipt hashes and source attribution](assets/calibrated-camera-grain-proof-ac0082ee.json)).
Official OpenEXR 3.5.5 reopened the native real-stock target frames.
Training/heldout independently measured NumPy full-matrix moments matched
the native observations; true read and shot covariance normalized errors
were 0.00555 and 0.00604 and fitted lag-factor error was 0.0008524.
Whitened measured output covariance, spatial lag and temporal lag
normalized errors were 0.00906, 0.01754 and 0.01683, respectively.
All 10,264 protected pixels were exact. A same-seed rerender and an
independently changed admitted heldout each reproduced all
163,840/163,840 output FLOAT32 words exactly. Changing the seed affected
only active pixels. Nineteen invalid requests refused without staging
publication or project changes; four actual output EXRs were ingested
natively and independently verified. These are measured bounded
statistical checks; no learned correspondence to a real camera's entire
noise distribution is claimed.

![Actual native stock grain match and measured residual, with intentionally protected rectangle and edges.](assets/calibrated-camera-grain-stock-w34.png)

**Larger selective-grain study on the same final executable**:
`python3 tools/validation/calibrated_camera_grain_study.py KIMO_MCP STOCK_DIR NEW_OUT`.
A separate controlled lower-noise flat calibration, using smaller
actual-read/shot noise covariance rather than relaxed gates, generates
three actual native 480×270 stock pictures. All 1,555,200 native FLOAT32
words were analyzed statistically; 31,608 protected outside pixels
match exact target words. Independent normalized covariance, spatial
and temporal lag errors were 0.00698, 0.00342 and 0.00406. The comparison
shows actual output and exact 4x nearest-neighbor grain detail crop.

![Larger native selective grain study with exact 4x detail.](assets/calibrated-camera-grain-study-w34.png)

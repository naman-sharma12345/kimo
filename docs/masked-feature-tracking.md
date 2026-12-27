# Explicit visibility-masked planar feature tracking

`track_features_masked` estimates a shared planar motion from *only*
explicitly visible source samples. It does not auto-segment objects,
recover occluded features, prove physical point identity or modify a
project. Unlike masking out measurements after a conventional tracker,
the mask controls feature detection, pyramid construction, all gradient
and interpolation inputs, and each candidate LK update.

Input is an isolated single current-managed native-size/rate, untrimmed
forward unit-speed FFV1 Matroska video-only clip with exact zero-origin
CFR timestamps. No proxies, legacy HDR tone mapping, automatic retagging,
frame blending, spatial/temporal effects or source drivers. The source
encoding must use full-resolution gray or RGB samples, not chroma-subsampled
YUV (which can bleed hidden colors into visible pixels during decode).
Explicit non-square pixels, display matrices/rotation and interlacing are
refused. Visible pixels must actually be opaque. Provide its
reviewed full SHA256 and a positively oriented reference ROI. Each
consecutive clip-local frame from `start` through inclusive `end` must
have exactly one original SHA-pinned KIMOPX01 binary visibility mask at
the project raster: RGB=(1,1,1), A=1 means visible; RGB=(0,0,0), A=1 means
hidden. The same static reviewed mask may be explicitly reused in several
frames. No grayscale uncertainties, resizing, mask interpolation or
inferred visibility.

Example (replace IDs, paths, hashes and profile values as appropriate):

```json
{"clip_id":"clip3","expect_source_sha256":"<full digest>","start":0,"end":1,
 "roi":[0.1,0.1,0.9,0.1,0.9,0.9,0.1,0.9],
 "masks":[{"frame":0,"visibility":{"path":"visibility-0.kimopx","sha256":"<digest>"}},
          {"frame":1,"visibility":{"path":"visibility-1.kimopx","sha256":"<digest>"}}],
 "max_features":200,"min_distance":4,"window":5,"levels":2,"fb_threshold_px":0.12,
 "holdout_every":4,"min_train":12,"min_heldout":6,
 "min_train_hull_fraction":0.10,"min_heldout_hull_fraction":0.05,"max_heldout_p95_px":0.25}
```

The hidden grayscale plane is zeroed before any pyramid/gradient
operation. A coarse cell is visible iff all four child samples are
visible (2×2 AND); otherwise its gray value is zero regardless of hidden
input content. The first-frame Shi-Tomasi scores require visible gradient
support and safe KLT footprints at every actual pyramid level. The
separate KLT implementation refuses clamped or hidden samples using
summed-area invisible-pixel checks of every full gradient/bilinear patch,
including each iterative search displacement and the actual returned
position. No partially masked renormalization or artificial boundary
corner. A loss is permanent; the report records first frame and typed
reason, and a dead track keeps its last position without silently
reacquiring.

The existing unmasked `track_features` and KLT implementation retain
their exact arithmetic. Masked tracks have fixed train/held-out roles.
Every frame reports count and **reference convex-hull area / declared
ROI area** separately for surviving train and held-out features, plus
visibility count per pyramid level. A diagnostic track can report
`ready_for_fit:false` if insufficient survivors or coverage; it cannot
be fitted, carried, or applied as if measured. Even admitted tracks
require sufficient current observations and a valid finite homography,
strict measured held-out p95 and nonfolding reviewed ROI at fit time.
The source binding and exact mask hashes are revalidated for fitting,
pin/matte rehearsal/application and native donor assembly. Unmasked ECC
and direct-anchor LK remeasurement of a masked fit are refused rather
than making inconsistent measurements. Diagnostic error-field images
also black out hidden input samples. Existing projective matte/pin apply
uses the reviewed concrete geometry; these session-only masks are not
persisted as live file references in an already baked graph.

Scope limits: 512-frame native prefix, at most 120 consecutive measured
frames, 400 features, 1–5 levels and half-window 3–15, 8,388,608 pixels,
4 GiB aggregate mask bytes and explicit bounded detector/LK work plus
ordinary process/session memory limits. Strict footprints can reduce
feature count near borders/occlusions; narrow the ROI, use fewer levels
or smaller windows where physically justified. Do not weaken visibility
gates or infer hidden content to meet coverage. Low residuals remain
measured agreement, not independently established camera/scene truth.

For controlled real-stock evidence run
`python3 tools/validation/masked_tracking_stock_proof.py KIMO_MCP SPEEDBOAT_WEBM NEW_OUT`
with FFmpeg, official OpenEXR SDK, NumPy and Pillow. The script verifies
the CC0 original, encodes two exact lossless source variants, and proves
the native decoded visible FLOAT pixels match while hidden RGB differs.
It requires exact equality of native feature/status/permanent loss
records and fit homographies, and independently compares the measured
motion to the authored translations. The panel displays actual source
EXRs with a display-only overlay of the actual measurements.

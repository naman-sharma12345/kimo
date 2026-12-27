# Source-bound camera resection from reviewed surveyed landmarks

`solve_surveyed_camera` solves metric absolute world-to-camera poses from
**caller-supplied** fixed 3D landmarks and their measured/artist-reviewed 2D
positions on explicit native source frame ordinals. It complements, rather
than changes, the automatic `solve_camera` feature-track/SfM workflow. It is
for surveyed camera match-move and VFX turnover where set world coordinates
and camera calibration are known; it does not infer geometry or feature
identity from an image. The unit is the actual unit of the supplied survey,
not an arbitrary reconstructed baseline scale. No project changes are made.

Use an isolated untrimmed forward single-video FFV1 Matroska original at its
exact native raster/clock (full-resolution RGB or gray, no display matrix or
non-square pixels); import it at native size/rate. Supply its reviewed full
lowercase SHA256, checked uncached before and after the solve. The actual
original decoded prefix is inspected for contiguous zero-origin native CFR
frame timestamps with an unambiguous time base. Legacy retime, source effects,
transformed/trimmed/nested sources and ambiguous geometry are not substituted.
There is no pixel tracking in this command, so the file/hash/clock binding is
not a claim that caller-supplied matches were correctly observed on its pixels.

Example request shape (landmarks/frames shown schematically, supply the full
set):

```json
{"clip_id":"clip3","expect_source_sha256":"<reviewed original hash>",
 "world_unit":"meters",
 "lens":{"focal_px":210,"cx_px":157.2,"cy_px":88.3,
         "k1":-0.18,"k2":0.06,"p1":0.014,"p2":-0.009},
 "certified_radius":1.5,
 "gates":{"ransac_iterations":192,"inlier_threshold_px":0.25,
          "min_train_inlier_fraction":0.75,"max_train_rms_px":0.05,
          "max_heldout_px":0.08,"min_train_hull_fraction":0.06,
          "min_heldout_hull_fraction":0.03},
 "landmarks":[{"id":"p00","world":[-2,-1,5],"role":"heldout"},
              {"id":"p01","world":[1,2,4],"role":"train"}],
 "frames":[{"source_frame":0,"observations":[{"id":"p00","pixel":[70.3,42.1]},
                                              {"id":"p01","pixel":[210.5,140.1]}]}]}
```

A fixed disjoint role is attached to each unique landmark ID across the whole
request. Every frame needs ≥12 training and ≥6 heldout observations, genuinely
volumetric rather than coplanar geometry in each group, and a meaningful 2D
convex hull. Duplicate or near-coincident observations/landmarks, inadequate
consensus, unsupported source geometry and invisible/behind-camera or
out-of-declared-ray-domain 3D projections refuse. The declared static
Brown-Conrady lens uses the verified reversible lens map's continuous
nonfolding Jacobian/inverse existence certificate; training observations are
inverted using its residual-bounded inverse, not the legacy fixed iteration.

The solver conditions 3D coordinates from training only, uses independent
per-hypothesis 3D/2D normalization, checks the DLT homogeneous null-space
spectral gap, and projects the calibrated linear camera onto proper SO(3).
A deterministic bounded RANSAC ranks training consensus count then capped
squared reprojection error; bounded local improvement and stable inlier
refinement use the *actual distorted pixel* model with a consistent left
rigid perturbation of both R and t. Every accepted local step reduces the
training objective. Membership must stabilize and the final undamped 6×6
pose normal matrix must have minimum/maximum eigenvalue ratio ≥1e-6 in
normalized-world perturbation units. Inlier and heldout covariance eigenvalue
ratios must each be ≥1e-4. These are local conditioning and evidence gates,
not a global uniqueness or physical accuracy claim. Heldout values do not
fit, condition, seed, rank or select a pose: require their maximum residual
(all of them, not just a percentile) below the reviewed bound or refuse the
whole request. No nearest/stale/carried pose, temporal smoothing, invented
landmark or train/heldout role changes.

Returned row-major R,t use right-handed CV world-to-camera convention
`X_camera=R X_world+t`, x right, y down, z forward; center is `-Rᵀt`.
`ideal_projection_matrix_row_major` is `K[R|t]`, retaining the explicit
possibly off-axis principal point. It is an ideal pinhole matrix: Brown-
Conrady distortion must be applied separately (polynomial coefficients and
certified radius returned). Full-world pose and matrix projections are
rechecked against normalized fit coordinates within 0.00001 px. Every row
contains observed and projected distorted coordinates, world position,
positive depth, residual and training acceptance; per-frame RMS, heldout
maximum, image hulls and numerical conditioning recorded. There is **no**
automatic application to the historical centered project camera, no claim of
alignment of that camera for an off-axis principal point, and no interpolation
of unobserved frames. Return pose data is intended for native/third-party
calibrated VFX turnover, not unreviewed automatic scene replacement.

Bounds: 18..256 landmarks, explicit finite 3D coordinates up to 1e9 units,
unique labels and relative separation, 1..64 strictly ordered frame ordinals
0..4095, ≤8192 observed rows and ≤2,000,000 row×RANSAC-iteration product,
96..512 RANSAC samples, 70..100% train consensus, 0.05..8 px train inlier
threshold, reviewed train RMS ≤ threshold, maximum heldout 0.01..2 px,
minimum train/heldout image hull ≥2.5%/1.5% of full canvas. Session/process
resource guards and fixed iteration budgets apply. This strict bounded
workflow is calibrated noncoplanar resection, not rolling-shutter,
anamorphic, zoom, planar PnP, bundle adjustment or uncalibrated SfM.

## Reproducible native real-stock proof

`python3 tools/validation/surveyed_camera_stock_proof.py KIMO_MCP SPEEDBOAT_WEBM NEW_OUT`
requires FFmpeg, NumPy, Pillow and official OpenEXR. It checks the original
CC0 stock SHA1, independently paints known-geometry fiducial rings onto three
stock frames and losslessly encodes/decodes every RGB16 code. An independently
authored off-axis camera trajectory and Brown polynomial supply reviewed
correspondences, including five deliberate false training observations in each
frame. Native scene-linear FLOAT32 source EXRs are compared against all
original RGB codes. Returned rotation, metric camera centers, all 40 projected
landmarks per frame and five additional never-supplied world probes per frame
are compared to independent known camera truth. A controlled subpixel noisy
case, heldout-only perturbation and observation ordering metamorphism, bad
source/geometry/heldout/refusal checks and exact repeated solve follow. The
panel overlays returned native positions on the actual native plate for
explanation only; the solver operates on the explicit reviewed coordinates,
not autodetected source features. No claim is made about the original stock
camera's true geometry.

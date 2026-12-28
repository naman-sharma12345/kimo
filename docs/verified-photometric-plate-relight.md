# Reviewed calibrated diffuse photometric plate relighting

`relight_verified_photometric_plate_sequence` measures common diffuse
surface orientation and RGB reflectance from **actual reviewed
directional illumination captures** of a registered plate. It then
evaluates a new explicitly authored colored directional light setup.
This is a controlled photographic light-stage/plate turnover profile,
distinct from rendering authored geometry/normal maps or applying
creative light effects. It does not claim reconstruction of 3D position,
shadow rays, ambient interreflection changes, lens geometry, arbitrary
material BRDF, specular, translucency or guessed physical acquisition.

## Controlled input and calibration

Supply:

- `ambient`: the actual dark/ambient capture P, a registered reference
  containing the signed/HDR additive contribution that stays fixed.
- `training`: four to six calibrated independent directional neutral
  light captures; every role has known camera-space unit light
  `direction`, positive scalar `irradiance`, independently reviewed
  actual `capture` package and separate reviewed binary `visibility`.
- `heldout`: independently reviewed actual visible capture under a
  separate directional neutral light, its visibility, direction and
  irradiance. It is not used to fit anything.
- `base`: existing registered plate preserved outside the edit.
- `repair_region`: actual binary grayscale opaque mask; 1 relights,
  0 copies the exact original base picture.
- `new_lights`: one to eight new explicitly authored directional
  illuminations, each a camera-space unit direction and nonnegative RGB
  irradiance vector.

All input roles are distinct actual reviewed
`kimo.verified-exr-sequence.1` directories with exact manifest SHA256.
The ambient/capture words must be distinct per processed frame (not a
duplicate capture under a different path/illumination label). Full-frame
coincident responses can thus be refused under this conservative review
profile. Local dark or zero responses are allowed and explicitly
validated. Actual visibility masks must contain exactly RGB=(0,0,0) or
(1,1,1), alpha=1, never estimated from color by the solver. All sources
share exact camera registration, raster, frame identities, rational
clock, working gamut and reference-white registration. All decoded
samples are finite bounded signed/HDR opaque FLOAT32 RGBA.

Directions are unit vectors in a camera-facing coordinate system (+Z
toward the camera); accept only a finite input within 1e-7 chord-norm
error, normalize its representation explicitly, and preserve the
actual normalized values in provenance. Each training/heldout direction
must differ by at least 0.1 unit-vector chord. Known neutral irradiation
levels are bounded 1/256..64, and new per-channel directional energies
[0,64] with at least one positive component per light. This profile
assumes actual unchanged scene, camera, illumination calibration,
constant additive ambient, no hidden specular/interreflection contribution
or exposure inconsistency. Review those acquisition conditions upstream;
neither metadata nor finite measured residuals establish their physical
authenticity. The native solver does not track, register, normalize
exposure, infer light positions or estimate a camera response.

## Measured light-gradient fit and conditioning

The per-pixel diffuse Lambertian model is

```
C_i = P + A_RGB * E_i * max(0, n · l_i)
D_i = C_i - P
```

where P is actual reviewed ambient RGB, A is bounded nonnegative diffuse
reflectance [0,1] per channel, n is one common facing unit normal, E is
known positive neutral irradiance and l is known unit direction.

Classify each **visible** training observation using its actual dark
difference. Reject a negative direct contribution beyond reviewed
capture residual, or ambiguous positive signal between resolved dark
and the explicit minimum lit-signal threshold. A measured dark
observation, satisfying both absolute capture and normalized diffuse
gates, is validation evidence only. A positively observed lit sample
enters the linear fit, not an invisible or guessed-light sample.

For each RGB channel let the three-component unknown light gradient
be g_j=A_j*n. On visible positive rows solve the overdetermined
linear problem D_ij=(E_i*l_i)·g_j by f64 least squares. Require at
least three actual positive observations in a well-conditioned
noncoplanar light subset. Precompute the at-most-64 admitted subsets:
checked SPD directional Gram matrix G, Cholesky solve, inverse and
pseudoinverse closure. With computed inverse X, bound inverse error
using ||I-GX||∞<1 and obtain conservative condition estimate
||G||∞ ||X||∞/(1-||I-GX||∞), including a checked numerical
allowance. Reject unresolved Gram pivots and residual/condition gates;
no arbitrary inversion or regularized fit inventing missing directions.

Form the normal from the vector sum of the three RGB gradients.
Require enough measured signal to resolve it, a physically facing unit
vector, and common rank-one diffuse gradients. Project each gradient
onto the common normal for bounded albedo. Each channel must agree with
the common vector model; do not separately choose chromatic normals,
clamp invalid albedo, fabricate dark-surface orientation or quietly
discard a specular/motion inconsistency. At least one albedo channel must
reach the explicit identifiability threshold; an exactly zero channel
can still be measured as zero, provided other channels identify the
normal. Every fitted and actual encoded rank-one residual is checked.

Actual FLOAT32 encoded normal components and albedo define the output
model. The encoded normal must remain unit within 1e-6 and is explicitly
renormalized in f64 for physical cosine evaluation. Both original f64
fit and actual encoded normal must satisfy the camera-facing gate.

## Precision and withheld evidence

The actual recorded camera values and ambient differencing have
finite FLOAT32 precision. Propagate half the larger adjacent
representable spacing in each capture and ambient sample through the
absolute pseudoinverse weights. Include allowance from the checked
Gram condition and pseudoinverse closure. For the measured gradient
sum s and componentwise uncertainty norm u, the normalized-direction
chord uncertainty is conservatively bounded by 2u/(||s||-u), with
u<||s||/4 required; include actual encoded-normal chord discrepancy.
Bound per-channel albedo error by gradient uncertainty, normal chord
uncertainty and actual encoded albedo rounding. Check individual
visible positive capture half-ULP precision normalized by its actual
irradiance and resolved cosine as well, including the withheld
exposure; a pooled fit cannot hide an underresolved independent
measurement. Dark responses must have sufficient normalized precision
to validate that classification. These are conditional stored-value
arithmetic checks, not calibrated light measurement error bars or
physical sensor uncertainty certificates.

Check **every** visible training capture directly against both original
f64 and actual encoded model, preserving known irradiance, clipping
cosine at zero only for physical back-facing illumination, and testing
actual capture residual (including FLOAT32 prediction) and normalized
diffuse residual independently. Positive training requires actual
resolved dot product at least the declared lit cosine gate. Dark
observations are predicted/verified, not used to choose normal.

The heldout capture must be separately directionally calibrated,
visible and contain resolved positive illumination. Verify it against
the same f64 and encoded models, including its actual positive light
cosine and individual precision; it never chooses the fit, repairs a
rank, changes cutoff or relights an unsupported observation. Passing
finite observations is evidence only for the stated controlled
Lambertian profile; other unknown optical response functions can
coincide on a finite training/heldout set.

Explicit gates, no defaults:

- `min_lit_signal` 1e-5..1 absolute capture units, strictly greater
  than twice the absolute capture residual.
- `min_identifiable_albedo` 1e-4..0.5.
- `min_lit_cos`, `min_view_cos` 0.01..0.5.
- `max_condition` 2..512.
- `max_rank_error`, `max_diffuse_residual` 1e-7..0.02.
- `max_capture_residual` 1e-7..0.01.
- `max_normal_uncertainty`, `max_albedo_uncertainty` 1e-6..0.05,
  conditional FLOAT32 rounding bounds in unit-vector chord and
  diffuse reflectance units respectively.

## Novel physical directional illumination

At each active output sample evaluate the validated encoded model as

```
R = P + A_RGB * Σ [ E_new_RGB * max(0, n · l_new) ]
```

in f64 before final FLOAT32 conversion. Back-facing incoming
illumination contributes exactly zero (no fake light through the
surface). Signed and HDR ambient/output values are preserved; no
display transfer, exposure compensation, clipped highlights, resampling
or generic point-light/BRDF approximation. New-light visibility beyond
the measured surface cosine is not reconstructed; cast shadows and
specular would need separate information/workflows. Ambient remains
the reviewed actual ambient contribution. The result is ordinary
opaque straight scene-linear pictures, not a mislabeled data normal
map; calibrated normal/albedo remain internal to the validated operation.

Exact zero repair mask copies all actual base words including signed
zero. A fully inactive shot refuses with no fabricated relight. Frame
metrics report active/protected pixels, actual positive/dark/excluded
training measurements, smallest lit subset, conditioning/rank/precision
bounds, actual training/heldout errors and number of physically zero
back-facing new-light evaluations.

Every source is loaded using the existing reviewed bounded private
snapshot decoder and all actual original digests/manifests are checked
before work and again before publication. The new absent destination
publishes only after every native ordinary EXR reopens and matches
its producer FLOAT32 word SHA. Failure removes staging and never
modifies the project, source originals or previous destination.
1..16 exact matched frames, at most 17 reviewed role packages,
1..4096 raster axes and 8,388,608 output pixels, 200 million aggregate
decoded role-pixel visits subject to session limits, eight GiB encoded
inputs, checked retained frame memory and cancellation; work is
bounded linear per fixed light-role sample count. Output retains the
base exact registration/clock for ordinary verified EXR ingest.

## Independent real-stock reproduction

`python3 tools/validation/verified_photometric_plate_relight_stock_proof.py KIMO_MCP STOCK_DIR NEW_OUT`

Requires NumPy, Pillow, ffmpeg, official OpenEXR SDK and the reviewed
CC0 speedboat and Mount Hood originals. Actual decoded stock texture
becomes known bounded diffuse albedo in **controlled independently
authored** captures with nontrivial spatial normal fields, signed/HDR
ambient, six neutral lights, separately heldout distinct illumination,
explicitly excluded foreign donor occlusion and actual back-facing
dark observations. The known new colored-light response is evaluated
directly from the controlled normal/albedo field independently of the
native fit. All actual SDK-reopened native output words are compared
against that known physical oracle with FLOAT32 tolerances, and
protected original words are exact. A different independent heldout
capture must leave every output word unchanged; removing a high-energy
fully back-facing new light must likewise change no word.

Specific refusals exercise duplicate actual capture/role, wrong clock,
nonunit or coincident directions, degenerate Gram, unmasked foreign
occluder, non-Lambertian/specular inconsistency, negative/ambiguous
direct response, dark/unidentifiable normals, underresolved actual
training/heldout capture precision, withheld invisibility/dark/
disagreement, late fractional or nonopaque mask, same-stat source
substitution and occupied destination. The native output, actual
neutral training capture and independent novel-light control are
displayed with the same display-only rolloff. This demonstrates the
controlled Lambertian capture profile with real stock texture, not
a claim of photographed sensor normals or real acquired light-stage
calibration.

**Measured final native checkpoint `bcc15d1a99e8`**
([portable measured proof and source attribution](assets/verified-photometric-plate-proof-bcc15d1a.json)).
OpenEXR SDK 3.5.5 reopened three actual native stock picture frames.
All 184,320 FLOAT32 words were compared against the independent direct
known Lambertian scene (max absolute error 2.38419e-7, 152,527 exact).
A separate NumPy SVD pseudoinverse of the actual independently measured
capture words, including encoded normal/albedo evaluation, matched
**184,320/184,320 native words exactly**, including signed-zero bits.
The independent normal chord discrepancy against the known orientation
was at most 1.286e-7 and albedo error 5.961e-8, within the reported native
conditional rounding bounds; true independent Gram condition 6.80431243.
The largest heldout absolute capture error was 1.1921e-7; the largest
rank-one error 7.942e-8. All 11,520 protected pixels retained exact
original base words. The native fit verified 13,200 actually dark
training observations, respected 2,056 explicit excluded observations
and evaluated 46,385 exactly zero back-facing new-light terms.
Changing to a different independently authored heldout direction
and removing a completely back-facing high-energy new light each
retained 184,320/184,320 complete output words. All 22 negative
requests refused without partial destination or project changes,
and three native output frames independently reingested as originals.
The measured results are specific to the declared controlled diffuse
model, not photographic sensor acquisition or unknown scene geometry.

![Actual native controlled stock relight, actual neutral training capture and independent known-light control.](assets/verified-photometric-plate-stock-w36.png)

**Larger native mountain relight on the same exact final executable**:
`python3 tools/validation/verified_photometric_plate_relight_study.py KIMO_MCP STOCK_DIR NEW_OUT`.
The calibrated responses use a controlled diffuse normal field and actual
licensed Mount Hood texture. The independent known new warm/cool
illumination oracle checked all 1,440,000 complete native FLOAT32 words
at 800×450; max absolute error 2.38419e-7, 1,296,664 words exact, and
7,464 specifically protected pixels bit-exact. This separate study
validated 111,439 actual dark training observations, 20,717 explicit
excluded observations and 352,536 exactly zero back-facing new-light
evaluations. The PNG uses identical display rolloff for actual neutral
training capture and actual native novel relight. It is a controlled
diffuse plate study, not a claim of geometry recovered from the
original mountain photograph.

![Larger native measured diffuse mountain plate relight.](assets/verified-photometric-mountain-study-w36.png)

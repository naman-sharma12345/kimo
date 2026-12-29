# Reviewed calibrated linear polarization plates

The native `separate_verified_polarization_plate_sequence` command
provides a measured polarization plate preparation and matchback
profile: remove the declared linearly polarized amplitude from a
registered capture sequence, or synthesize a chosen ideal linear
analyzer angle. It is **not** blind glare removal, a diffuse/specular
decomposition, reconstruction through an occluding reflection, or a
measurement of circular polarization.

## Reviewed acquisition

Supply four separate `training` packages in exact order 0°, 45°, 90°,
135° and **two separate `heldout` packages** at 22.5° and 67.5°.
Each angle requires a distinct capture and an independently reviewed
visibility package, alongside a base picture and scalar repair-region
package. All 14 roles must have different actual canonical directories and
individually reviewed source hashes; analyzer images may naturally
contain identical recorded words. A perfectly unpolarized frame with
equal analyzer responses is physically valid and has zero measured
linear polarization. A copied inconsistent image must fail the actual
heldout response gate, not an arbitrary pixel-difference rule.
The command verifies file/manifest hashes and physically consistent
responses, not whether an actual camera made independent exposures or
whether the supplied calibration is correct.

The 14 reviewed packages must match the exact raster, frame numbers,
reduced rational frame clock, color primaries and reference white.
Require straight FLOAT32 scene-linear RGBA originals, with no automatic
association, display, gamut, color or registration transform.
Every visibility package is canonical opaque RGB=0 or RGB=1. The
repair region is canonical opaque equal RGB coverage in [0,1].
Every active base and analyzer pixel must be precisely opaque and
independently visible in all six observations; do not guess or fill
missing, saturated, occluded or under-resolved analyzer evidence.
Zero-region pixels preserve the base's original finite signed/HDR RGB
words, including hidden straight color, and alpha exactly. The base
alpha remains unchanged on all pixels.

Each analyzer supplies `angle_degrees`, `dark_rgb`, `throughput_rgb`,
`saturation_rgb`, `capture` and `visibility`. Dark, throughput and
saturation are reviewed calibration constants, in the declared
scene-linear RGB channel basis, fixed throughout this shot. This is an
ideal linear analyzer with calibrated per-channel positive throughput,
not a fitted camera sensor response or arbitrary polarization transfer.
Raw analyzer response equals

    raw(theta) = dark + throughput * m(theta)
    m(theta) = 1/2 * [I + Q cos(2 theta) + U sin(2 theta)]

Normalize each measured channel using its own recorded dark and
throughput. Reject values below the calibrated dark or belonging to a
FLOAT32 quantization cell touching the calibrated saturation threshold.
Reject nonphysical or nonfinite data; calibrated intensity is limited
to 1e6 in the same declared native scene-linear units.

## Fit, independent evidence, and precision

Let m0, m45, m90, m135 be the four calibrated observations. The
fixed equally spaced design is full rank and well conditioned.

    I = (m0 + m90 + m45 + m135) / 2
    Q = m0 - m90
    U = m45 - m135
    P = hypot(Q,U)

Opposing pair intensity sums must agree within a bounded reviewed
absolute-plus-relative tolerance. Each of the two actual separate
heldout observations must agree with the fitted model's predicted
intensity at its known angle, under a separately bounded
absolute-plus-relative tolerance. Neither heldout participates in
the fit. Training and heldout comparisons charge a conservative
FLOAT32 half-ULP raw observation uncertainty propagated through
inverse throughput, plus bounded f64 arithmetic allowance.
No physical projection or clipping is performed: require I >= P >= 0
and a measurable nonnegative margin I-P larger than the combined
model uncertainty. This deliberately rejects a nonblack fully polarized
or near-boundary observation whose unpolarized residual is unresolved
at the recorded precision. A special case where **all six actual
normalized measurements are exactly recorded black** encodes zero;
there is no claimed measurable polarization orientation at black.

`max_pair_abs_error`, `max_heldout_abs_error`,
`max_residual_relative`, `max_uncertainty_abs`, and
`max_uncertainty_relative` are explicit strictly bounded gates.
The receipt reports observed and uncertainty-inclusive residuals
separately for the two heldouts, model/output rounding bounds, measured
intensity and polarization, degree, certified physical margin, exact
all-recorded-dark channels and active/protected counts. Calibration
constants are treated as reviewed exact parameters; the bounds
are conditional on that ideal model and supplied calibration, not
unknown optical error, sensor noise or unmeasured registration.

## Targets

Specify `target` with either:

- `{"mode":"remove_measured_linear_component","strength":1.0}`:
  target = I - strength * P, strength in [0,1]. The residual is the
  part of measured intensity left after subtracting the magnitude of
  its measured linear Stokes polarization. Other glare, diffuse,
  specular, circularly polarized contributions or hidden content
  cannot be identified from that scalar. Strength zero yields
  calibrated I, not an implicit bypass or original-word identity.
- `{"mode":"virtual_linear_analyzer","angle_degrees":31.25}`:
  target = m(angle), the normalized ideal analyzer intensity without
  sensor dark/gain. Angles are in [0,180). This is an actual predicted
  radiance, not silently doubled for display brightness.

Blend the target with the original base straight RGB using the
reviewed scalar region in f64, convert once to native FLOAT32, and
reject an unresolved output precision instead of clamping or inventing
detail. The source clock/raster/color metadata and base alpha are
unchanged. Region zero copies the complete base word stream for that
pixel; no recomposition or color correction there.

## Resource and publication contract

Per frame raster at most 2,097,152 pixels (max4096 each axis), up to
120 frames, at most 160 million decoded role-pixel visits and 8 GiB
total reviewed file bytes, subject also to the current engine limits
and exact output resource checks. Only the current frame's source
roles and result are retained; RAM is preflight-reserved against their
checked extent. Work is linear in decoded roles/pixels, not a search
over unreviewed imagery. This version admits full HD within a suitably
bounded job, not an unconditional 4K/8K plate guarantee.
All sources are fully SHA256 checked, snapshotted through the reviewed
native still decoder, and rechecked before destination publication.
The source directories and existing destination remain untouched.
Output is a new ordinary verified straight FLOAT32 EXR sequence,
independently reopened/hash checked before atomic no-replace
publication. Normal verified EXR ingest can use the receipt. This producer explicitly
uses the transparent-straight output transaction with a required exact
producer word digest; other opaque-straight and associated producer
contracts remain unchanged. Stored hidden straight color remains pinned
source data; ordinary compositing appropriately associates it with
alpha before visible picture delivery.

## Reproduce the independent real stock proof

Run `tools/validation/verified_polarization_plate_stock_proof.py
<native-mcp-binary> <reviewed-stock-folder> <new-output-folder>`
with the official OpenEXR Python SDK, NumPy, Pillow and the reviewed
CC0 footage fixtures. The script authors actual distinct calibrated
analyzer captures for known controlled spatially oriented HDR
polarized veil atop real speedboat/mountain footage. A clean known
reference is withheld, and the two heldout analyzer images are
independently authored from the control, not predicted from the four
training recordings. A separate NumPy SVD pseudoinverse of the actual
decoded four-angle 4×3 design checks complete native FLOAT32 removal
and two virtual analyzer outputs, one at an arbitrary new angle and
one at a separately recorded heldout angle. It checks independent
model physicality and true controlled Stokes error, calibrated heldout
residuals, exact alpha/protected signed/HDR/hidden RGB words, exact
recorded black and verified EXR ingest, complete decoded ingest source
digests, independently expected associated timeline replay and an
identical warm replay. The proof also refuses a changed same-stat
pinned original after warm timeline rendering. A separate positive null
polarization fixture authors six distinct same-calibration source
packages with identical recorded analyzer words, checks exact zero
recovered polarized amplitude and full native output against the
decoded unpolarized control. The malformed/unsupported,
stale-source and existing-destination proofs include an actual late
same-stat race: modify the already-read original after its first
native frame is staged, require final source revalidation and atomic
cleanup. The visual panel uses a display-only transform on actual
native proof images. No photographed polarized sensor capture or
generic inference from a single ordinary stock plate is claimed.

**Measured final native checkpoint `ecd1674e2f37`**
([portable measured proof, calibrated source profile and stock attribution](assets/verified-polarization-proof-ecd1674e.json)).
The official OpenEXR 3.5.5 SDK reopened nine complete actual
160×96 native stock frames: removal of the measured linearly
polarized amplitude, an authored 31.25° analyzer, and the independently
recorded 22.5° analyzer angle. All **552,960/552,960 FLOAT32 RGBA
words exactly matched** the independent NumPy design-matrix SVD
oracle of the actual decoded training recordings. Maximum error
against the independently authored true target was 2.38419e-7.
The separately checked true Stokes discrepancy was at most
2.73659e-7 within the reported conditional model uncertainty
5.11751e-7. Independent actual holdout residual max 2.26905e-7;
minimum certified physical cone margin 0.0152589.
Across these nine outputs, 32,400 protected base pixels retained
their exact stored signed/HDR/hidden RGB and alpha words, and all
225 exact recorded-black channels in the removal sequence retained
the admitted zero response. Within the fully selected region, the
known clean-stock RMS discrepancy fell from 0.860055 to
2.24711e-8 under this controlled known-veil model.

Three additional same-calibration, explicitly separately authored
unpolarized source fixtures had identical actual analyzer words
and exactly zero recovered linear polarization amplitude. Their
complete 184,320 native output words matched the independent
decoded control exactly. All 27 typed negative requests refused
transactionally, including an actually modified already-consumed
source during staging and a same-stat mutated pinned output after
warm timeline rendering. Three straight-alpha native picture frames
independently ingested with original decoded-word digests exactly
equal to the SDK-verified output. Subsequent associated timeline
reconstruction matched the independent straight-to-associated
reference with **zero error**, and warm replay retained all 184,320
complete decoded words exactly. No claim of general photographed
glare-free recovery, diffuse/specular separation or hidden data
reconstruction is made.

![Actual controlled CC0 stock with authored polarization veil, native measured removal and virtual analyzer.](assets/verified-polarization-stock-w38.png)

The black square is deliberate exact recorded-black evidence;
the colored and transparent corners deliberately test protected
signed/HDR and hidden/partial-alpha words. The feathered boundary
is the explicitly authored repair-region blend, not a removal
artifact or inferred unobserved content.

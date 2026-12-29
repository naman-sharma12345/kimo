# Reviewed measured lens-emitter optical response matching

Native `match_verified_lens_emitter_response_sequence` provides a
measured, field-dependent, additive optical response for authored
visible emitters in a fixed calibrated setup. This is a distinct
profile from procedural lens flare. It can reproduce measured
ghost/veil/streak or RGB transfer response without inventing a
lens model from a single picture. It is not automatic glare
removal, a reconstruction of clipped or hidden detail, an
estimate of source light positions/visibility, or a model of
unknown nonlinear optics.

**Base semantics are explicit.** The base must already omit
the entire calibrated response being added. The complete
measured optical emitter increment may include the primary
direct emitter image, not merely ghosts. If the base already
contains a rendered direct core, choose only a separately
reviewed `reviewed_flare_only_increment` calibration acquired
or isolated outside this tool. The native engine does not infer
or subtract a direct-vs-glare decomposition. Set
`base_excludes_calibrated_response: true` and declare either
`complete_measured_emitter_increment` or
`reviewed_flare_only_increment`. This is a reviewed acquisition/
compositing declaration, not a claim that native pixels can
prove a real source was absent from a photograph.

## Fixed static calibration and separate evidence

Supply independently reviewed local original packages for:

- one actual static `dark` capture;
- four authored field `corners` of the exact axis-aligned
  rectangle `field_min_xy` / `field_max_xy`, ordered
  (min-x,min-y), (max-x,min-y), (min-x,max-y), (max-x,max-y).
  Each corner includes its exact `position`, three reviewed
  positive `primary_strength_rgb` values, and three distinct
  actual `primary_captures`, one per R/G/B input emitter;
- two separate actual `heldout` mixed-color single-emitter
  captures, each with its known independently reviewed
  `emitter` position and RGB energy;
- one separate actual `simultaneous_pair_capture` with those
  same two known emitters present together, at identical
  positions and strengths;
- the target `base` sequence and its `repair_region`.

There are sixteen original static calibration roles. Require
one exact same static registered picture frame (raster,
rational clock, frame identity, working gamut and reference
white), straight FLOAT32 scene-linear RGBA, fully opaque in
every actual calibration observation. They are separate role
directories and each original is independently hash reviewed.
The base shot and region are exact registered straight FLOAT32
scene-linear RGBA sequences. Their target clock is unchanged
and can differ from the explicitly static calibration clock;
raster, gamut and white reference must match calibration.
No automatic color transformation or image alignment occurs.

The calibrated emitter field is an explicitly authored sensor
coordinate rectangle. Corners/positions may be offscreen
within the bounded field extent [-axis size,2×axis size],
at least one pixel span each axis. Numerical field coordinates
are reviewed exact parameters; no extrapolation. Per input
R/G/B corner primary strengths are bounded [1/256,64].
The heldout emitters must be genuinely separate interior
positions (normalized axes in [1/16,15/16], separation at
least 1/8), each strictly positive mixed RGB with distinguishable
normalized mixtures (not only scalar brightness changes).

## Measured optical response model

For each calibration pixel p and actual output color channel
j, let D(p,j) be the recorded dark response and C(k,c,p,j)
the corresponding recorded primary capture for corner k,
input emitter channel c. Known emitter energy S(k,c) gives

    K(k,c,p,j) = [C(k,c,p,j) - D(p,j)] / S(k,c).

This is a full measured input-to-output RGB cross response, not
a guessed neutral flare tint. Each actual raw recording must
be finite and its FLOAT32 quantization cell must remain below
reviewed per-channel `saturation_rgb`. Negative measured
increment C-D is a typed refusal, not clamped. Exact measured
dark equality is a legitimate zero response; no artificial
raw-picture inequality rule is imposed. Normalized response
and optical output are bounded by the physical calibration
domain and explicit precision gates. Calibration constants
are treated as reviewed exact parameters, not sensor-noise
or calibration-parameter estimates.

For an authored emitter with known visible RGB energy E(c)
at field position (x,y), evaluate convex bilinear weights
W(k,x,y) of the four measured field corners and predict

    response(p,j) = sum_k,c W(k,x,y) * E(c) * K(k,c,p,j).

This is specifically interpolation of measured response images
in field space; it does not assume recovered actual ray paths
or physical ghost geometry at unobserved positions. The two
off-grid heldout actual single-emitter captures provide genuine
independent mixed-color and field interpolation admission.
Their separately recorded simultaneous pair capture must both
agree with the predicted pair response and independently pass

    pair_actual - dark
        ≈ (single_A_actual - dark) + (single_B_actual - dark).

Subtraction of actual dark, finite source precision and model
quantization uncertainty are accounted for in the separate
heldout and actual superposition absolute-plus-relative
residual gates. Holdouts never fit the atlas and their
rasters are retired after admission. This validates the
declared supported model on actual reviewed controls; it
cannot establish the unobserved true optical response of any
physical lens throughout its field.

## Target shot and precision

Declare one exact source-frame entry of `frames` with
0..8 authored visible emitters (positions and nonnegative RGB
energies). Visible emitter strength is supplied by the artist;
there is no native inferred source location, depth, light
visibility or occlusion. Each input-channel energy must be
within the minimum calibration strength of that channel across
all field corners. Aggregate per-channel shot-frame emitter
energy cannot exceed the corresponding actual tested
simultaneous-pair energy. A target's computed combined detector
increment must also remain inside its reviewed unsaturated
calibration range including propagated uncertainty. Stronger
light, unknown spectrum/geometry and extrapolation outside
this bounded model refuse rather than clipping or generating
an unreviewed effect.

The native implementation retains actual twelve F32 primary
capture arrays and dark, preaggregates twelve nonnegative
field/color coefficients per target frame, and accumulates
the predicted additive RGB in f64 directly from actual raw
recorded differences. It includes conservative raw F32
half-ULP/field-coefficient arithmetic uncertainty; no
intermediate normalized response image is rounded to F32.
Gates `max_heldout_abs_error`,
`max_pair_superposition_abs_error`, `max_residual_relative`,
`max_uncertainty_abs` and `max_uncertainty_relative` are
strictly bounded and explicitly authored. Output precision is
checked as well as calibration/validation precision. No
arbitrary display clamp, saturation recovery or guessed
optics are substituted.

Blend only the **additive measured response** by the reviewed
canonical scalar RGB region coverage. With nonzero authored
emitters, the active base must be exactly opaque, avoiding
an ambiguous additive model onto partially covered radiance.
Its signed/HDR RGB is retained and the positive increment is
added without tone clipping, then encoded straight FLOAT32
once. Alpha is never changed. Region-zero pixels copy every
original RGBA word (including hidden RGB, signed values and
signed zero) exactly. Measured exact zero increments preserve
the corresponding original RGB words; a no-emitter/no-energy
frame can be completely exact even if its active source
pixels have partial alpha. No original camera exposure or
unknown underlying clean image is reconstructed.

## Resource and publication contract

At most 2,097,152 pixels per raster (reviewed original axis cap
4096), up to 120 exact ordered target frames; 160 million
decoded calibration/target role-pixel visits and 8 GiB
total reviewed original file bytes, with current engine
memory/sample limits applying. Calibration weighted-term
budget 400 million, target budget 120 million per frame and
1.2 billion aggregate terms. Static calibration retains raw
F32 role rasters, drops the three heldout images before
target rendering, and retains only the current base/region
and output, rather than allocating an enormous duplicate
f64 field-response atlas or buffering an entire target
sequence. All bounded retained raster extent is checked
before staging.

Each exact reviewed original is fully SHA256 checked,
snapshotted and natively decoded. Calibration/target
originals are independently reverified immediately before
atomic no-replace publication. The new ordinary straight
FLOAT32 EXR sequence is reopened with exact producer word
hashes; no previous destination is overwritten or partial
visible package published. Its target clock, region-preserved
straight original words and associated timeline replay remain
verifiable through ordinary pinned EXR ingest.

## Independent actual-stock proof

Run `tools/validation/verified_lens_emitter_response_stock_proof.py
<native-mcp-binary> <reviewed-stock-folder> <new-output-folder>`
with official OpenEXR Python SDK, NumPy and Pillow. The
controlled static optical atlas uses actual authored colored
ghost, veil and streak response maps, dark and three primary
recordings at each field corner. Two independent off-grid
mixed-color actual recordings and a separately authored
simultaneous pair are generated directly from the known
control, not fitted native predictions. This is a controlled
calibration stimulus, not a photographed optical lens or
claim of real sensor authenticity. Actual CC0 speedboat/
mountain target plates contain known direct light cores but
not the independently controlled flare-only increment, with
moving colored emitter records and an exact no-emitter frame.

The independent NumPy tensor oracle normalizes actual
decoded raw primary words by their own reviewed strengths
and contracts full field/color response tensors, instead of
the native aggregate raw-difference coefficient sum. Compare
complete SDK-decoded FLOAT32 output with that independent
oracle and separate known controlled truth, independently
measured single/pair residual and true primary response
uncertainty. An intentionally wrong spatially fixed field
response is a mathematical control, not a commercial software
comparison. Verify exact protected words and alpha, no-emitter
identity, recorded and predicted saturation, nonnegative
response, separate actual heldout and simultaneous-pair
superposition rejection, unsupported field/intensity, clock,
role identity, precision, late invalid target and source
race/atomic publication. Check ordinary exact straight ingest
and associated/warm replay. The display panel uses actual
native output, not synthesized illustrative artwork presented
as an engine result.

**Measured final native checkpoint `f37522c54aa0`**
([portable measured calibration, source attribution and output receipt](assets/verified-lens-emitter-response-proof-f37522c5.json)).
The official OpenEXR SDK 3.5.5 reopened four actual 160×96
stock-derived native response pictures. **All 245,760 FLOAT32
RGBA output words exactly matched** the independent NumPy
full measured RGB response tensor. Maximum discrepancy from
the separately authored known controlled output was 1.19209e-7.
The native fit independently checked 552,960 actual primary
RGB observations, 2,304 exact recorded zero-response channels.
The independently evaluated known primary coefficient discrepancy
was 2.50127e-7, within measured calibrated normalized uncertainty
3.20375e-7. The actual separate mixed heldout single A,
single B and simultaneous pair response residual maxima were
1.65510e-7, 1.59380e-8 and 1.78369e-7 respectively. The **actual
separate simultaneous-pair vs actual two individual recordings**
superposition residual was 8.19564e-8. The active native
increment exceeded display unity (peak2.02024 in signed/HDR
scene-linear data); the deliberately incorrect fixed-field
response control differed from the known field response by
up to 1.04749. This is a controlled mathematical comparison,
not a measured comparison against commercial software.

All 11,712 protected base pixels retained their exact original
RGBA words, all alpha words remained unchanged, and the entire
61,440-word no-emitter frame stayed exact, including partial and
zero alpha within its region. All 31 typed negative requests
refused transactionally, including actual pair-specific
superposition inconsistency, independently predicted detector
saturation at a requested field corner within the otherwise
admitted emitter-energy range, actual recorded clipping, missing
double-add declaration, nonphysical response and an actually
modified already-snapshotted calibration original during
target staging. Four exact-clock straight output frames
independently ingested with exact decoded source digests. Native
associated timeline reconstruction matched the independently
premultiplied output with zero error; warm replay retained all
245,760 words exactly. Independent earlier/final native SDK
reads also matched all 245,760 words exactly.

![Actual stock bases with explicit direct emitter cores, wrong fixed-field response control, measured native residual and independently known optical control.](assets/verified-lens-emitter-response-stock-w41.png)

The controlled test optical response is not an actual photographed
lens calibration, general physical flare model, unknown direct/
ghost separation or recovered hidden scene. Colored corner markers
and transparency are deliberate protected signed/HDR/alpha evidence.

# Verified authored-correspondence 2× plate retime

Native `retime_verified_correspondence_plate_sequence` adds exact
output-clock motion interpolation to a reviewed scene-linear plate
sequence. It is not ordinary frame blending, a guessed optical-flow
retime, a morph-cut transition or a shutter exposure. The admitted
motion is an explicit, separately reviewed shared correspondence
mesh with full actual endpoint support. Both endpoint pictures
are transported to the same intermediate geometry, independently
audited for coverage and compared for actual transported
color/alpha agreement before interpolation.

## Exact clocks, source anchors and registration

Supply `source` and `validity` as distinct actual canonical local
original EXR packages, each with full manifest SHA256 and separately
reviewed complete file hashes. Require straight FLOAT32 scene-linear
RGBA and exact same source raster, frame identities/count, rational
clock, working gamut and white reference. The validity package
is strictly canonical opaque RGB=1 everywhere. This restricted
fixed-full-perimeter profile transports every source sample:
a missing/unreviewed point cannot be replaced by an invented
backing or fake transparency. Source alpha remains physical [0,1],
including actual known zero or partial alpha independent of
validity. There is no color conversion or inferred registration.

Declare `rate_num/rate_den` exactly matching the reviewed source
and `output_rate_num/output_rate_den` exactly twice the rate
without decimal rounding. The existing verified picture manifest
requires canonical supported clocks; this profile admits 25→50,
30→60 and 30000/1001→60000/1001. It explicitly refuses a doubled
rate unsupported by that shared schema (e.g. 24→48), rather than
mislabeling its timebase.

A source anchor at absolute frame i becomes output 2*i. Its exact
original RGBA FLOAT32 words are copied, including hidden straight
RGB, signed values, signed zero and physical alpha. Output EXR
frame-clock and numbering metadata is necessarily re-authored;
this is decoded word identity, not a claim of identical encoded
file bytes. Between every two source frames, output 2*i+1 is the
exact rational half-time. For N originals the output is 2N−1
frames ending at the final actual anchor, with no fabricated
trailing frame or extrapolation. Absolute frame numbering and the
original anchor sample times are preserved; playback duration
between anchors is unchanged. This is picture turnover, not an
audio time-stretch or timeline edit.

## Continuous correspondence certification

Specify `columns` and `rows` in 2..17 and one entry in `frames`
for each exact source frame, with `source_frame` and one finite
source-raster coordinate pair per shared indexed vertex. Raster
edges are [0,W] × [0,H] and sample centers are half-integers.
The outermost indexed vertices must equal the exact fixed regular
source raster perimeter at all anchors. Interior vertices must
lie inside actual raster extent. The shared triangle diagonals
are the regular indexed top-left to bottom-right split, no
unreviewed topology changes. For each interval's linear vertex
trajectory, require globally valid endpoint and actual midpoint
topology, including non-indexed contact and overlap checks.

For a triangle, write the two corresponding edge trajectories as
e(t) = (1-t)e0+t e1 and f(t) = (1-t)f0+t f1. The signed determinant
is a quadratic Bernstein polynomial with control ordinates

    cross(e0,f0)
    (cross(e0,f1)+cross(e1,f0))/2
    cross(e1,f1).

The convex hull of Bernstein ordinates bounds the entire polynomial,
not only sampled times. Bounded adaptive half-subdivision proves
a strictly positive normalized determinant lower bound on every
subinterval, with conservative f64 arithmetic allowance; folds,
degenerate orientation and unresolved interval proofs are refused.
An actual fold between positive endpoint and midpoint orientations
is therefore inadmissible. The fixed simple perimeter and
continuously positive oriented triangle interiors certify the
piecewise-affine full-raster disk by degree one. The explicit
actual sampled midpoint topology is independently checked as well.
The receipt reports the positive interval determinant certificate
lower bound and actual midpoint minimum, not an inferred motion
solution.

The midpoint mesh vertices are exactly the authored linear
half-time interpolation. Each actual endpoint's own source
triangles map to its corresponding triangles on this common
midpoint geometry; the source coordinates are not assumed to
be the original regular grid except when actually authored so.

## Source area transport and two-sided agreement

The shared native mesh accumulator clips each actual source
sample-center bilinear reconstruction patch to its source
triangle, applies the affine mapping, clips to destination pixels,
and integrates nonnegative bilinear weights over the actual
target-pixel area. It independently audits the full raster
boundary and per-pixel area; both endpoint transports must cover
every target pixel with certified unit geometric area, no
exterior/unknown fill. The numerical area residual is normalized
only after the full-coverage independent check; a true hole or
overlap is refused. Legacy mesh output finalization remains
unchanged; this retime keeps both transported associated RGBA
arrays in f64 through the temporal interpolation.

Let p and q denote an output pixel's actually transported
associated RGBA from the open and close originals. Compare
actual integrated endpoint RGB independently per channel:

    |p_c - q_c| <= max_associated_rgb_abs_error
                   + max_associated_rgb_relative_error * max(|p_c|,|q_c|)
    |p_alpha - q_alpha| <= max_alpha_abs_error.

All gates are explicit and strictly bounded (RGB absolute
[1e-7,0.05], relative [0,0.05], alpha absolute [1e-7,0.025]).
These are measured area-picture agreement gates, not a guarantee
that an unobserved real-world motion or visibility is correctly
inferred. Actual provided correspondence and independent full
validity are required. Incompatible source/mesh observations,
unsupported disocclusion or materially different appearance
cannot silently become a ghost-blend or guessed frame. Equal
colors alone do not certify semantic correspondence; the mesh
and support are reviewed evidence and the interpolation remains
conditional on the authored model.

The admitted exact half-time model averages p and q in f64
associated RGBA, unassociates once, then encodes straight FLOAT32
with physical alpha. This avoids separately quantized F32
transport images or straight-RGB blend across transparency.
Reject unrepresentable alpha or straight RGB. A known actual
zero-alpha intermediate encodes zero RGB; no hidden intermediate
color is reconstructed. Original anchors retain exact hidden
input words. No clipping, display transform, exposure inference,
unreviewed optical flow, 3D scene estimation, arbitrary motion
trajectory or real camera capture claim.

## Bounds and atomic delivery

Maximum actual source raster 1,048,576 texels within the reviewed
source axis profile, 2..120 originals and 2..17 shared grid
dimensions; output at most 239 frames and 32 million
output texel-frames. Source and validity input plus output decoded
role-pixel visits at most 64 million and also current engine
resource limits. Only the small bounded certified pair plans,
adjacent source frames, per-anchor validity read, current f64
transports and result are retained. Full topology, Bernstein
certificate, actual patch/pixel transport and blend work
charge an explicit aggregate 1.8 billion operation cap, and each
endpoint transport inherits the shared 160 million analytic cap.
Bernstein certificate subdivision is bounded to 16 levels and
2,048 nodes per triangle. Actual source registration and file
size caps apply. No performance or arbitrary UHD claim is implied.

Both original packages are fully hash checked, each decoded
anchor is snapshotted from the exact reviewed bytes, and both
original sets are rechecked before atomic no-clobber publication.
The explicit straight transparent output contract requires
producer word hashes and independently reopens each authored
frame. The new ordinary verified scene-linear EXR sequence can
be ingested at its exact doubled clock using individual pinned
source files; its source-frame number mapping and absolute time
remain in the receipt.

## Independent actual-stock proof

Run `tools/validation/verified_correspondence_retime_stock_proof.py
<native-mcp-binary> <reviewed-stock-folder> <new-output-folder>`
with official OpenEXR Python SDK, NumPy and Pillow.
The controlled fixture starts with real CC0 speedboat stock,
independently lowpasses that actual texture, adds smooth HDR
reference-line landmarks and actual transparent/signed regions,
and authors separate known deformed source-anchor samples.
The two intermediate target images from the known underlying
control are independently computed and withheld from the tool.
This is not photographed high-frame-rate reference footage,
or a claim of inferred real fixture motion.

The independent destination-first oracle clips each actual
destination triangle to each pixel, then inverse-map source
sample-cell halfplanes cut that polygon. Positive symmetric
degree-two triangle integration applies the actual decoded
endpoint's bilinear picture in f64, independent of the native
source-first patch clipping and analytic basis weights. Compare
full output words and original anchors, actual coverage/endpoint
disagreement, independent exact rational quadratic determinant
minima, signed HDR and zero-alpha handling, and measured actual
midpoint landmark fidelity. Compare fixed-coordinate area-frame
blending versus motion transport against the separate exact
known midpoint controlled image to quantify ghosting without
claiming restoration of unknown unobserved content.

Negative native certificates include a fixed-perimeter mesh pair
whose actual endpoints and midpoint are all positively oriented
but a triangle folds at another time inside the interval; altered
actual photometric/alpha evidence, missing reviewed support,
clock/frame/orientation and limit violations; same-stat original
decoy and actual late source race after an original anchor has
already been staged; existing destination refusal and atomic
cleanup. SDK verifies the output headers/words, independent
full exact-clock source ingest and associated timeline replay with
warm cache. The visual panel is display-only from actual native
outputs, original control and deliberately incorrect frame blend.

**Measured final native checkpoint `4be3f55eb6d4`**
([portable measured receipt, original stock attribution and exact fold control](assets/verified-correspondence-retime-proof-4be3f55e.json)).
The official OpenEXR SDK 3.5.5 reopened five actual 160×96 plates:
three exact retained original anchors and two verified synthesized
midpoints at output 60000/1001 from original 30000/1001.
All **184,320/184,320 original straight FLOAT32 words** remained
exact. The independent destination-first actual-source area oracle
matched **122,840/122,880** native midpoint RGBA words exactly;
worst absolute discrepancy 5.96046e-8. Native independent seam
error was at most 2.84217e-14, and both transports integrated
exact full raster area 15,360 per interval. Minimum certified
continuous determinant lower bound 807.999999994; maximum actual
transported RGB and alpha discrepancies were 0.02158028 and
0.00936190 respectively, within the unchanged reviewed gates.
There were 38 actual zero-alpha midpoint pixels with no hidden
intermediate RGB invented.

Compared to the independent **withheld known** controlled-stock
area midpoint, ordinary fixed-coordinate same-area frame blend
had associated RMS errors 0.08854056 and 0.16161562; native
motion-transport midpoint errors were 0.000606336 and 0.001065399.
Maximum independently measured HDR reference-line displacement
RMS relative to the known midpoint was 0.00248302 pixels.
These are measurements on the declared controlled stock
correspondence model, not a promise of arbitrary footage
restoration or an Adobe comparison.

All 21 typed negative requests refused transactionally. The
actual continuous-fold negative control had independently exact
minimum oriented determinants +125 at open, +57/4 at midpoint
and +41 at close, but triangle [6,12,11] reached −20215/991
at phase 725/991, correctly refused by the full-interval
certificate. Other refusals included genuine transported
RGB/alpha disagreement, unsupported source clock/doubled rate,
missing validity, same-stat source decoy and an actual
already-staged-original source race. Five new native straight
frames independently ingested with exact original decoded
word hashes and exact clock registration. Subsequent associated
timeline replay had zero error; the complete warm replay
matched 307,200 words exactly. Independent earlier/final
SDK reads matched all 307,200 output words exactly.

![Actual controlled stock anchor, ordinary ghosted frame blend, native correspondence midpoint and withheld known midpoint.](assets/verified-correspondence-retime-stock-w40.png)

# Verified coherent continuous-aperture plate defocus

Native `defocus_verified_aperture_plate_sequence` is a calibrated
plate-side optical defocus profile for two separately reviewed,
fixed depth-ordered parallel picture planes. At each common pupil
coordinate, composite the foreground in front of the backing
**before** integrating the aperture. Independent foreground and
background blurs followed by OVER generally give the wrong answer:
when foreground visibility and backing color/alpha correlate across
the pupil, the mean of their product does not equal the product of
their means. The discrepancy appears particularly around defocused
foreground silhouettes and shaped HDR highlights.

This is not an estimator of scene depth or actual camera focus,
a reconstruction through unknown occlusion, arbitrary 3D ray
geometry, a finite sensor pixel-area integration, or a substitute
for a true reviewed backing source.

## Reviewed registration and pupil profile

Supply six different actual canonical reviewed local original
packages: `foreground`, `foreground_validity`, `backing`,
`backing_validity`, `base` and `repair_region`. Each is an
explicit straight FLOAT32 scene-linear RGBA EXR sequence with its
own complete reviewed manifest SHA256 and every original file hash.
All must agree exactly in raster dimensions, frame numbers/count,
reduced rational source clock, channel primaries and white reference.
No automatic registration, alpha association guess or color
conversion occurs.

An independent validity image is canonical opaque RGB=0 or RGB=1.
It says whether actual source samples are provided and reviewed,
**not** whether a source pixel is transparent. The foreground and
backing may each have arbitrary physical straight alpha in [0,1],
including partial coverage and explicitly known transparency.
Do not use a missing source or unreviewed foreground edge as
transparent fill. The backing must actually be provided for every
contributing ray/sensor location, even if the foreground happens
to be opaque there. The base picture and scalar canonical opaque
equal-RGB repair region [0,1] allow a local artist-selected result
with exact protected exterior.

`pupil_vertices` declares a uniform, normalized convex aperture
polygon of 3..12 distinct strictly counterclockwise vertices
within [-1,1] in x/y. Orientation is in the declared numerical
coordinate convention; it is not a screen-space winding guess.
Self-wrap, concavity, coincident or under-resolved edge/area geometry
are refused. The polygon may be asymmetric or anamorphic.
The profile does not infer pupil transmission, lens aberration,
diffraction or vignetting; illumination is uniform over the
declared pupil shape.

Each entry of `frames` names its exact `source_frame` and
`foreground_signed_defocus_px`, `backing_signed_defocus_px`
coefficients in [-24,24]. Front coefficient must be >= backing
coefficient in the declared signed depth-order convention
(positive near-side defocus); equal zero is the neutral
coincident sample model. These are explicitly calibrated pixel
displacements across normalized pupil coordinates, not lens
distances recovered from unknown scene geometry.

For each destination raster **sample center** q, a common aperture
position a maps to source indices

    p_front(a) = q - k_front * a
    p_back(a)  = q - k_back  * a

Only actual source sample-center support is admitted. All continuous
pupil rays must lie within the actually supplied sample-center domain,
and every positive source-basis contributor in both layers must have
independently reviewed validity. A selected edge without actual
overscan/support refuses, rather than sampling an edge-clamped
fictional border, inventing background or pretending absent
foreground coverage is transparent. This is a deliberately
conservative proof profile; provide real overscan/backing or select
a properly supported region.

## Continuous optical integral

Let f(a) and b(a) be associated RGBA bilinear reconstructions of
the actual four nearby source-center samples at the respective
coordinates, where every RGB sample is multiplied by its true
source alpha before reconstruction. The integrated associated
picture is

    avg_pupil [ f(a) + (1 - f_alpha(a)) * b(a) ].

The relative source-center knots are independent of destination
pixel position because q is always on the same center lattice.
Partition the pupil at the union of both planes' relative x/y
sample-cell crossings once per frame, clip the convex polygon to
each rectangle, and evaluate each clipped convex patch with a
positive degree-four polynomial-exact triangle quadrature rule.
Each bilinear basis is degree at most two; their product is at
most degree four. This is continuous polynomial integration, not
a choice of a finite number of sampled aperture rays. All
quadrature/basis coefficients are nonnegative.

Precompute normalized sparse weights

    F_i = avg_pupil [ front_basis_i(a) ]
    B_j = avg_pupil [ back_basis_j(a) ]
    J_ij = avg_pupil [ front_basis_i(a) * back_basis_j(a) ].

The picture is then the exact model

    sum_i F_i * fg_associated_i
    + sum_ij J_ij * (1 - fg_alpha_i) * bg_associated_j.

Both the associated RGB and alpha follow the same correlated
equation. Independent original pupil directed-area/first-moment
integrals, clipped cell area closure and independent F/B marginal
weight closure audit the numerical partition. Strict finite positive
joint weights and normalized marginal sums are checked. Work per
pixel consists of checked positive sample offsets and sparse
weighted gathers; no per-pixel polygon-pair intersection search.

Blend the integrated associated optical result with the associated
base by the reviewed scalar region, then encode straight FLOAT32
linear RGB and physical alpha. A visible associated value with
unrepresentable straight RGB or underflowed physical alpha is a
typed refusal. Exact zero optical alpha produces zero active
visible RGB; no hidden active color is synthesized. A zero-region
pixel copies all original base RGBA FLOAT32 words, including
signed/HDR values, signed zero and hidden straight color.
No display, gamut, HDR tone or artistic color clamp is applied.
The neutral calibrated model is the point-center OVER of the
two source reconstructions followed by the declared blend, not
a blanket guarantee of original-image identity after prior
resampling.

## Bounded work and atomic delivery

Per raster cap 4,194,304 pixels, up to 120 ordered frames, source
axis bounds inherited from reviewed originals (max4096), maximum
160 million decoded role-pixel samples and 8 GiB reviewed original
bytes, also subject to current runtime memory/sample limits.
At most 10,000 pupil candidate partition cells and 160,000 positive
joint coefficients per frame. Sparse plan memory is explicitly
preflight-reserved; retain only the current frame's six role rasters,
sparse plan and output, not the entire sequence. Charged contributor
visits cap 240 million per frame and 1.2 billion aggregate, including
foreground/backing gathers, joint terms and full raster validation.
Larger apertures, selected regions and raster extents must fit these
bounds together; there is no unconditional real-time 4K guarantee.
No approximate fallback is substituted on refusal.

Every role original is fully SHA256 checked, snapshotted through
the verified original still reader, then rechecked immediately
before publication. The explicit transparent-straight output
transaction requires the producer's exact decoded word digest,
reopens each actual authored EXR and verifies it. No previous
destination is overwritten and no partial visible package is
published. The result retains ordinary verified straight FLOAT32
picture sequence metadata, may be ingested as exact pinned
originals and replayed with ordinary associated timeline delivery.

## Independent actual-stock certification

Run `tools/validation/verified_coherent_aperture_stock_proof.py
<native-mcp-binary> <reviewed-stock-folder> <new-output-folder>`
with official OpenEXR Python SDK, NumPy, Pillow and licensed CC0
fixtures. The bounded controlled plate fixture uses real speedboat
and mountain textures, explicitly authored foreground shapes,
complete known independent backing, shaped high-energy HDR point
highlights, actual foreground and backing partial/zero alpha,
signed HDR and transparent protected exterior. It changes signed
focus between two nonzero defocus frames and a neutral frame.

The independent oracle starts at each relative source rectangle
and clips that rectangle BY the original pupil's halfplanes
(the native does the opposite), using exact rational geometry.
It independently integrates every product of bilinear polynomial
coefficients using exact rational directed Green boundary formulae
for monomials x^m y^n, not the native triangle quadrature. Pupil
area, centroid, total coefficient sums and both joint marginals
close **exactly** as rational values. The complete decoded native
FLOAT32 output is checked against this independent model, along
with actual protected words and true alpha. A deliberately
incorrect independent blur-then-over rendering is shown and
compared numerically only as a control, never substituted for
the proof reference. The test includes geometric support,
validity, frame identity, clock, work, malformed pupil/alpha,
stale and actual late original-source race refusals, atomic
publication, original hidden straight words during ingest and
independent associated/identical warm timeline replay. The
visual panel uses a display-only transform on actual native
output, not an illustrative synthetic result masquerading as
engine output. The controlled multi-plane fixture is not a
photographed lens acquisition or inferred depth.

**Measured final native checkpoint `85446459b462`**
([portable exact Green proof, source attribution and native receipts](assets/verified-coherent-aperture-proof-85446459.json)).
The official OpenEXR SDK 3.5.5 reopened all three actual 160×96
native CC0 stock-derived optical plates. **184,320/184,320 complete
FLOAT32 RGBA words matched the independent exact-rational Green
integration oracle exactly.** The asymmetric polygonal pupil has
exact area 651/256 and centroid (-17/2604, -29/10416). The two
signed-defocus cases had respectively 1,147 and 941 positive
correlated joint weights; the neutral case had one. Maximum
native relative pupil-area error was zero, with independent
first-moment and joint-marginal discrepancy each 1.38778e-17.
All 12,000 protected exterior pixels retained exact original
RGBA words, alongside 1,413 active pixels with actual integrated
zero alpha. Real transparent backing is intentional.
The deliberately incorrect independently blurred layer control
differed from actual coherent visibility by up to 0.365704 in
associated RGBA and 0.123625 in alpha, across 5,599 pixels;
independent-blur and correlated output agreed on the neutral
coincident sample case. This is a measured difference in the
specified model, not a claim of general software comparison.

All 22 typed negative requests refused transactionally, including
missing actual foreground or backing support, source invalidity,
source changes after native staging, pinned same-stat decoys,
invalid geometry/clock/alpha and resource limits. The three
native EXRs ingested with exact straight word hashes; ordinary
associated transparent timeline delivery matched independently
associated source samples with zero error and an entire repeated
warm replay preserved 184,320 words exactly. Independent SDK
reads of earlier and final candidate images matched all
184,320 FLOAT32 words exactly. No heavy high-resolution study
or unmeasured real-camera quality claim is included.

![Actual controlled stock point-reference, deliberately wrong independent blur, native coherent lens result and display-only difference heatmap.](assets/verified-coherent-aperture-stock-w39.png)

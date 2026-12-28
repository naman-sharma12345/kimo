# Native tracked occlusion-aware plate insert

`apply_track_fit_plate_insert` replaces a moving planar display, card or
sign with an explicitly reviewed independent FLOAT RGBA texture, keeping
independently moving foreground holdouts over it. The result is one editable
native graph on the original picture clip, not a separately rasterized
corner-pin followed by an independently averaged matte. It uses actual
same-shot W26 sealed measurement provenance and the W25 immutable original
picture host/clock.

## Authoring and dependencies

1. Import an isolated native managed lossless FFV1 plate at project rate
   and raster. Pin the original, review its full SHA256, and measure a
   screen plus one to three distinct foreground planar ROIs with
   `track_features_masked_set`: one sealed actual picture stream, explicit
   independently authored binary SHA-bound visibility masks, independent
   features and held-out gates. Independently solve each fit with
   `fit_track_homography` from the SAME sealed batch. No mixed acquisition,
   earlier legacy measurement, carried frames or refined/unmasked fit is
   admitted by this authoring tool.
2. Supply `target_clip_id`, `expect_source_sha256`, `planes` (as for joint
   roto, but only straight vertices), `screen_id`, explicit minimum
   held-out and maximum p95 thresholds. The screen is exactly four ordered
   TL/TR/BR/BL vertices in its reviewed reference chart; each other role
   supplies a positive convex straight 3..16-vertex occluder path in its
   own independently measured reference chart. No animated shape keys,
   handles, holes, feather, nonconvex or arbitrary Boolean expression in
   this deliberately narrow first textured insert profile. Quad motion is
   derived from the measured native frame keys; shape vertices remain
   editable in their reference coordinates and require valid convexity.
3. Supply `texture_path` (local FLOAT32 RGBA `KIMOPX01`), its exact full
   lowercase `expect_texture_sha256`, explicit `texture_width` and
   `texture_height` (up to 1,048,576 texels), and explicit
   `texture_working_gamut` matching the current managed project. The
   texture's declared interpretation is straight-alpha working-light
   FLOAT32 RGBA, signed/HDR finite RGB, physical `[0,1]` alpha. No implicit
   transfer/gamut conversion, proxy or hidden file resize. The attached
   effect's standard `strings.aux_path` is a registered project dependency
   so dependency listing and explicit relative relocation find it. Rendering reads
   the exact bounded regular-handle texture bytes and checks the reviewed
   SHA/raster each actual use, even with a warm host picture cache. A moved
   byte-identical asset is valid; a same-size/same-mtime different valid
   texture is refused, not interpreted as the same reviewed insert. Legacy
   partial-hash `collect_project` and the restricted original-only package
   cannot safely collect this combined profile and refuse. Transfer exact
   copies separately, use `plan_verified_media_relink` /
   `apply_verified_media_relink` for the pinned original, and explicitly
   relocate the registered texture dependency in the saved project while
   retaining its reviewed SHA (as the reproducible proof demonstrates).
4. Rehearse all measured common frames (`dry_run:true`, default). Every
   actual texel geometry, chart, occluder overlap, minification and area
   budget must verify before application. Review per-frame true visible
   area, affected pixels, integrated alpha, largest projected texel edge,
   work and the acquisition receipt. Apply requires `dry_run:false`,
   exact `expect_revision` and exact `expect_plan_sha256`. The plan hash
   binds the graph, explicit texture dependency path, measured acquisition
   and reviewed bytes. A successful apply appends a single undoable graph.
   The new typed insert persists the measured geometry/keys, SHA-bound
   texture interpretation and sealed authoring receipt. This receipt is
   evidence, not a cryptographic signature of physical scene truth.

The profile renders on the original owning raw source before other effects,
using the current managed working gamut, full static mix and exact registered
source-frame clock. It rejects detached/nested hosts, frozen-picture
exposure, masks/unsupported source controls and malformed external texture
bindings. Intentional downstream grading/compositing remains available.
`tracked_plate_insert` graph effects may be edited in place with the
existing graph tool and same effect ID; the reviewed `aux_path` is retained
and must still verify its actual SHA. Author a different reviewed texture
or measured batch through the explicit authoring workflow. This graph is
an opt-in reader-schema25 feature, and lower declared reader versions
cannot silently accept it. Earlier graph semantics remain unchanged.

## Why joint color and coverage matter

Suppose an insert pixel footprint contains a red left half and a blue right
half, and a foreground occluder covers only the blue half. Averaging the
texture first and multiplying by an averaged `0.5` matte leaks blue from
behind the occluder. The correct visible contribution is only red with
half-pixel area. This is why texture **and actual visible subpixel geometry**
are integrated together, before alpha/source-over.

Project every cell of the original piecewise-constant source texel lattice
through the measured pole-free projective chart. Adjacent cells share their
exact projected vertices. For each actual pixel square, analytically clip
its intersecting projected texel cells. Remove each projected convex
holdout by a disjoint half-plane difference partition; overlapping holdouts
are never subtracted twice. Each remaining polygon's physical positive area
weights its source texel's associated RGB and alpha, accumulated with
compensated f64 sums. Only then combine the integrated insert over the
existing host pixel once using straight working-light source-over. Pixels
with no visible/opaque insert contribution preserve all original host
words precisely. The source host is a pixel-constant backdrop for this
operation, as supplied to ordinary flat compositing; this does not claim
reconstruction of unknown latent subpixel background/foreground radiance.

This is an analytic area/box filter of **piecewise-constant source texel
cells under minification**, not a bilinear/bicubic texture interpolation,
optical reconstruction or unbounded supersampling. Every projected source
texel edge, including offscreen, must be ≤1 native pixel (only a tiny
numerical roundoff allowance); unsupported magnification refuses. Provide a
reviewed suitably high-resolution texture or explicitly pre-upsample it
before authoring. No automatic reflections, relighting, motion blur,
rolling shutter, occluded geometry or new content is inferred. Up to three
convex holdouts can overlap. Signed/HDR radiance is retained, FLOAT alpha
and accumulated geometric coverage are validated before final compositing.
The deliberate bounds include ≤1,048,576 source texels, ≤8,388,608 native
canvas pixels/session resource cap, ≤96 convex difference pieces per
texel/pixel, ≤64 clipped vertices, ≤80M per-frame analytic work and ≤32M
texel-frames/≤1B total analytic work for complete measured rehearsal.
Unsupported geometry is refused, never quietly downgraded.

## Independent verification

- Production kernel tests: a true complementary red/blue subpixel example,
  signed HDR/partial alpha with overlapping occluders, 10,080 independent
  complete analytic rectangular-output words, and magnification,
  nonconvex/invalid-alpha refusal.
- `multi_plane_roto` actual native integration regression: two sealed
  independently measured actual FFV1 plane motions, signed/alpha textured
  insertion, complete native RGBA against independent projected cell/pixel
  clipping and holdout area subtraction. Verify exact protected pixels,
  schema/plan/texture/gamut/legacy-source refusals, undo/redo, malformed
  saved project refusal, strict package refusal and explicit dependency relocation with exact SHA,
  and same-stat texture replacement refusal in a warm picture cache.
- `tools/validation/tracked_plate_insert_stock_proof.py BINARY STOCK_DIR OUT_DIR`
  authors a controlled perspective display and independently moving
  foreground on actual licensed CC0 RGB16 stock textures. A distinct
  real-stock reviewed FLOAT insert (with authored text) replaces the
  display through actual native sealed measurement and compositing. A
  separately written 8×8 homography solve and full per-texel projective
  clipping/area subtraction oracle compares complete native output EXRs.
  The panel shows original, actual replacement, and joint visible insert
  coverage. The known translations and authored occluder shape are not
  naturally recovered physical scene geometry.

## Opt-in mixed-scale perspective-correct bilinear integral (schema 26)

Set `texture_filter:"projected_bilinear_integral"` in the same reviewed
authoring call to allow magnification and mixed perspective scaling. Omitting
it (or selecting `projected_texel_area_minify`) reproduces the existing W27
filter and reader schema 25 exactly. The explicit new choice is stored and
bound by the rehearsal's plan hash, and needs reader schema 26. It does not
change the original plate's source pin/acquisition, masks, editable measured
corner geometry, external texture SHA, or exact raw-host source clock.

The new reconstruction interpolates **associated working-light RGB and
alpha** at source sample centres `(i+0.5)/N`. Source intervals between
adjacent centres are bilinear; explicit half-cells from the boundary to the
first/last sample centre duplicate the edge samples (clamp-to-edge). Hidden
RGB at zero alpha contributes nothing. No implicit texture resize, inferred
detail, screen-space affine UV interpolation, synthetic image enhancement,
or average texture multiplied by average matte.

All sample-centre reconstruction cells share their exact projected lattice
vertices. The same analytic pixel/convex-holdout clipping as the minification
profile provides disjoint visible pieces. Each positive convex piece is
triangulated and evaluated with the inverse of the **same** fitted
homography. The four nonnegative local bilinear basis functions are
rational functions `N₂/Q²` of destination position: a quadratic numerator
(product of two nonnegative homogeneous affine terms) and a positive
squared affine denominator. This keeps perspective-correct interpolation
over the entire native pixel, not merely its centre.

For each triangle choose `q0=(Qmin+Qmax)/2`, so
`δ=Q/q0−1`, `|δ|≤ρ=(Qmax−Qmin)/(Qmax+Qmin)<1`, with the extrema
at its three vertices. The Taylor expansion of `(1+δ)^−2` through degree
`m` has absolute remainder bounded by

```
T = ρ^(m+1) * ((m+2) − (m+1)*ρ) / (1−ρ)^2
```

For a nonnegative bilinear basis, the corresponding polynomial's relative
deviation from its true rational value is bounded by
`ε=(1+ρ)^2*T`. A positive `k×k` Gauss-Legendre rule on a Duffy-mapped
triangle integrates that polynomial exactly in exact arithmetic when
`m=2k−4` (the Duffy Jacobian adds one polynomial degree). Positivity
then gives the actual integral `I` and quadrature result `J` the bound
`|I−J| ≤ ε(I+J)`, hence relative error at most `2ε/(1−ε)`
even when a basis' integral is extremely small. Normalize the four basis
integrals to their exact geometric area after an explicit numerical
closure check. The reported bound additionally allows this normalization.
Use the lowest supported order 2/3/4/6/8 with `ε≤2e−10`; otherwise split
the largest homogeneous-denominator-variation edge, with depth≤12 and
explicit work debits. If that cannot verify, refuse rather than fall back
to a lower-quality filter.

This bound addresses **quadrature truncation in exact arithmetic**, not a
claim of interval-arithmetic certification of every f64 operation.
Independent inverse reprojection checks on the same lattice vertices and
local cell-domain/physical-alpha/area closure guards also reject numerical
ill-conditioning; boundary rounding only within the declared small
local-coordinate tolerance is clamped. Geometric area, positive basis
integrals, compensated associated light/alpha, and final one-time source-over
are separate. Finite signed/HDR RGB is retained; truly zero contribution
preserves all host words exactly. Near-zero alpha does not justify
interpolating hidden straight RGB. The host remains the same pixel-constant
backdrop model, not reconstructed subpixel scene radiance.

Limits include 1,048,576 native texels, 1,060,000 interpolation patches,
native canvas and memory caps, 96 disjoint clipped pieces/64 vertices,
160 million charged work units/frame (each quadrature evaluation debited
eight units, plus actual geometry/candidate work), and the existing
1-billion-work/32-million-texel-frames complete rehearsal. Thus large
magnification, pathological perspective, or huge high-complexity images can
refuse; no unlimited 4K/8K real-time performance guarantee. Rehearsal rows
for this opt-in profile report
`max_projected_interpolation_cell_edge_px`,
`max_relative_basis_quadrature_error_bound`, and
`quadrature_evaluations`; unlike a texel-cell area filter those cells are
between sample centres rather than source pixel boundaries.

Verification:

* Standalone production kernel tests compare mixed-scale complete outputs
  to independent analytic separable tent integrals and holdout
  inclusion-exclusion, compare strong rational projection to a closed-form
  one-dimensional integral, reject beyond bounded perspective, and check
  zero-alpha hidden-RGB and untouched-host identity. W27 tests remain
  unchanged.
* Native `multi_plane_roto` integration test measures the actual sealed
  two planes, applies 9×160 signed/HDR, partial-alpha input to an approximately
  109×139 projected screen, and uses direct inverse-coordinate solving,
  independent clipped-cell/holdout subtraction and positive symmetric
  degree-five triangle integration over the complete output. Checks same
  default minification refusal, typed filter/plan/old-schema refusal, and
  undo/redo/reopen.
* `tools/validation/tracked_plate_insert_bilinear_stock_proof.py BINARY STOCK_DIR OUT_DIR`
  builds the controlled CC0 two-plane display/foreground fixture with a
  separately reviewed **48×180** real-stock FLOAT texture (intentionally
  mixed x magnification and y minification). Independent 8×8 corner solve,
  direct global inverse UV reconstruction, exact convex clipping/holdout
  intersection subtraction, and seven-point symmetric triangle quadrature
  compare complete actual native EXRs; separately subdivided convergence
  check strengthens the oracle. The panel and proof quantify exact exterior,
  known authored motion, interpolation edge widths, actual error, work,
  quadrature bound and typed refusals. Neither geometry nor absent source
  resolution is inferred from capture.

## Opt-in projected soft foreground holdouts (schema 27)

With `texture_filter: "projected_bilinear_integral"`, name the occluders
that have authored soft edges. Remaining occluders are hard as before.
The screen remains hard. Example for a four-edge role:

```json
{"soft_holdouts":[{"role_id":"occluder","edges":[
  {"inner_px":2.5,"outer_px":7.25},{"inner_px":5.75,"outer_px":1.25},
  {"inner_px":11,"outer_px":4.5},{"inner_px":3,"outer_px":9.75}
]}]}
```

Pair *i* applies from the *i*th tracked projected vertex to its successor
(wrapping at the end). Both widths are 1/256 to 4096 **destination pixels**;
they do not scale with the source texture or the moving plane. Duplicate
roles, a screen role, empty lists, missing or extra edges, and unrecognized
fields refuse. Hard-only graphs retain their previous schema, rendering
and footprint. Editing widths changes the rehearsal digest.

For each straight convex role, let `d_i` be the inward signed perpendicular
distance to the projected edge line and
`r_i = (d_i + outer_i)/(inner_i + outer_i)`. Alpha is
`smoothstep(clamp(min_i r_i, 0, 1))`. Corners are mitered by this definition,
not rounded Euclidean offsets. A role transmits 1-alpha; overlapping roles
multiply transmission. This is an artist-defined attenuation of the
insert over an already photographed pixel. It does not recover physical
foreground opacity, reconstruct missing backdrop, remove spill, blur
motion, or track unobserved geometry.

Inside each pixel and sample-center reconstruction patch, intersect actual
hard visibility first. Partition by affine edge ownership and saturation
thresholds. Every shared line cut checks geometric area conservation.
A partial soft role contributes the nonnegative cubic `(1-r)^2(1+2r)`;
for K active roles each bilinear basis integral has numerator degree at
most 2+3K over affine Q². Positive Duffy/Gauss rules evaluate the joint
product. The truncation bound uses m=2k-4-3K, not the hard-profile degree;
the implementation admits rules up to order 16 and at most 12 adaptive
bisections. This analytic approximation bound is distinct from floating-
point arithmetic checks. Up to three roles/16 edges each, 256 final emitted
pieces per clipped pixel/patch, per-frame work and rehearsal caps; requests
that exceed the bounded profile refuse.

An independent positive Bernstein polynomial moment computes **transmitted
area**, including for constant textures. Four positive rational weights
close only against this mass, never the unattenuated geometric area.
The diagnostic `integrated_holdout_transmission_area` is distinct from both
geometric area and integrated source alpha. Changing texture or host
samples with nonzero weight is the only way to affect a protected pixel.

Validation: exact polynomial unit tests cover signed/HDR partial-alpha
reconstruction with 1–3 overlapping soft roles, exact hard/soft intersections
and mitered corners. Run
`tools/validation/tracked_plate_insert_soft_stock_proof.py BINARY STOCK_DIR OUT_DIR`
for real CC0 plates, measured screen and foreground tracking, a partial-alpha
reviewed HDR texture, rendered hard/soft controls and a native EXR comparison.
The independent global ownership atlas and positive symmetric rule use direct
source reconstruction and signed distances, with 4-way quadrature refinement.
The script verifies all four native frames, untouched pixels, transmission/
alpha totals, width-change plan refusal, old-schema refusal, undo/redo and
reopen, and writes a display-only three-column comparison panel.

The complementary `tools/validation/tracked_plate_insert_mixed_holdouts_stock_proof.py`
uses a **third independent motion**: an overlapping crisp foreground patch
of real stock travels across the soft holdout and screen. All three
authored visibility masks exclude occluded points, with a single immutable
shared picture decode and three independently admitted homographies. The
complete native mixed render is checked against the global feather atlas
intersected with crisp foreground exclusion. A second oracle without the
crisp role isolates exactly which pixels it protected; neither reference
relaxes the measured tracking gates.

## Exact matched-clock moving insert sequences (schema 28)

A moving display can use a reviewed native FLOAT32 RGBA EXR package rather
than a static KIMOPX. Keep the same measured host, explicit screen/holdout
roles, spatial reconstruction, and (optionally) authored soft edges.
Supply the standard verified scene-linear sequence `manifest.json` as
`texture_path`, its **whole-file SHA256** as `expect_texture_sha256`,
reviewed texture dimensions and working gamut as before, plus:

```json
{"texture_sequence":{"first_frame":101,"rate_num":24000,"rate_den":1001}}
```

The original verified host and texture sequence must have exactly matching
canonical rational rates. Manifest source numbers start at the explicitly
reviewed first frame; the count must equal the measured original host
frame count (maximum 120, subject to the existing 32 million texel-frame
rehearsal, texture raster, 4 GiB encoded package, and analytic work caps).
For prepared host frame i, the measured geometry uses the existing native
clock while the actual texture checkout is exactly manifest frame
first_frame+i. Fractional preview times on the same held host frame use
the exact same insert member. No auto offset, interpolation, loop,
retime, rate conversion, missing-frame substitution, or cached fallback.
Tail trims in the original measured span are allowed; changing the
compressed source head or recorded project color/clock remains refused.

The manifest and every canonical numbered sibling EXR are explicit
registered external dependencies. The real color model, storage, raster,
reference white, clock tags and per-member SHA are verified by the strict
native sequence reader. Supports reviewed straight or explicitly tagged
associated alpha that can be represented in ordinary straight RGBA;
unrepresentable zero-alpha emission refuses. Each requested member is
decoded from a private full-SHA snapshot, never a mutable path reopened
after a disconnected check. Rehearsal reads every member, records the
insert frame and decoded straight FLOAT32 SHA beside each spatial summary,
and verifies all originals and the manifest again before applying.
At playback every selected member is freshly SHA-checked; the verified
package's complete layout must still exist with the reviewed extents.
A generic graph edit cannot silently change the reviewed texture identity
or clock. W27–29 static bindings retain their existing contracts.

Transfer the entire byte-identical package together, maintaining canonical
numbered file names and explicitly relocating all registered dependencies
(manifest plus each member) with the owning project. The original picture
pin and existing project package safety restrictions remain unchanged.
The two dependencies cannot be silently downgraded to unverified legacy
collect. A stale manifest, missing member, same-stat valid EXR decoy,
contradictory rate/extent/white, or unsupported schema refuses.

Run
`tools/validation/tracked_plate_insert_sequence_stock_proof.py BINARY STOCK_DIR OUT_DIR`
for the independent actual-stock SDK proof: controlled measured FFV1
24000/1001 host, four distinct real CC0 textures with authored partial
alpha, signed RGB, HDR and hidden zero-alpha RGB, exact integer source
frame numbers 101–104, both hard and soft native outputs, all-pixel
measured-geometry oracles, shuffled seeks, history, full package relocation
and typed refusal checks. The native integration regression additionally
queries fractional held source-frame times.

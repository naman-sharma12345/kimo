# Planar-fit vector roto mattes (schema 15; compound contours schema 17; feather schema 18)

Use `track_features`, `fit_track_homography` or `ecc_refine_track`, inspect held-out residuals, review the reference shape, then:

1. Call `apply_track_fit_matte` with explicit fit and target IDs, one closed path in the original decoded reference-canvas coordinates, and `dry_run:true` (default). The fit must cover the entire half-open target frame span. The existing source-binding/geometry, unchanged full-file hash, project revision, measured held-out residual, carried-frame, and quad-interpolation gates also apply.
2. Inspect the reported `ready`, failed ranges, residuals and optional graph/quad rows. A measured fit is not ground truth; repeated texture, drift, occlusion and nonplanar motion can produce an incorrect track.
3. Apply explicitly with `dry_run:false`, the returned `expect_revision` and `expect_plan_sha256`. This atomically **appends** an editable graph, not raster matte files or destructive replaced effects.

The graph's `projective_roto_matte` node also accepts manually authored matched quad keys. Its `width,height` are the registered raster. `reference_quad` contains four normalized reference-canvas corners in TL,TR,BR,BL order. Every point's `x,y` and the positions of its in/out handle offsets `ix,iy,ox,oy` must be inside this convex quad. The required base `points` is one simple closed outer contour, 3–256 vertices. Unknown fields are rejected. The default is hard vector coverage with subpixel antialiasing. For soft edges, use the explicit feather profile below.

`keys` contain 1–2,000 clip-local `{t,quad}` samples (first t=0, strictly increasing) with normalized destination coordinates. Four measured corner trajectories are interpolated linearly, never the homography coefficients. `end` is explicit and half-open. Only the final sampled quad is held through that authored final interval. Outside the span the operation refuses instead of clamping arbitrary time. All quad winding tests include the exact extrema of quadratic cross products and enclosed area between keys. A normalization chart near a projective horizon, folded quad, self-intersecting/touching flattened contour, degenerate path, unknown input, out-of-raster registration, or bounded work exhaustion fails explicitly. Source and destination canvas registration is not silently resized.

## Compound islands and holes (schema 17)

A graph or `apply_track_fit_matte` request may additionally specify:

```json
{"contours":[{"role":"hole","points":[{"x":0.35,"y":0.35},{"x":0.45,"y":0.35},{"x":0.4,"y":0.45}]},{"role":"island","points":[{"x":0.7,"y":0.7},{"x":0.8,"y":0.7},{"x":0.75,"y":0.8}]}]}
```

This illustrates the field shape; all paths must be valid relative to the actual base outer path and registered quad. Each contour has its own editable normalized anchors/tangent offsets (3–256). The base is an island, additional roles are explicit; 1–31 additional contours and at most 1,024 authored vertices total. Every island must be disjoint from all other islands, each hole strictly inside exactly one island and disjoint from all other holes. No crossing, touching, nested islands/holes, shared edges, arbitrary overlap boolean, or independent plane transforms. All paths use the same measured projective quad. Either authored winding is accepted: the declared role, not orientation, fixes addition/subtraction.

The compound path adds conservative topology certification. Each accepted subdivided rational piece has strictly monotonic chord projection ensured by ordered projected control coordinates and positive weights. Adjacent pieces' projected control hulls must lie on opposite open halfplanes through their shared endpoint; otherwise refuse possible reversal/overlap. Nonadjacent pieces and different contours must have chord clearance greater than twice the geometric tolerance (plus round-off margin), so their rational curves cannot cross or touch within the stated bounds. A valid projected topology can become too tightly compressed to certify at a subsequent time; rendering refuses rather than silently painting an ambiguous set. Reduce the tolerance or separate/simplify the authored paths. All topology, flattened vertex, and coverage work bounds are aggregate across contours.

Pixel-area coverage for the common approximation is a single signed integration: add exact area of disjoint islands and subtract exact cell area of their holes before the final physical clamp. **Do not** multiply independently antialiased alpha images; a hole and island can share a fractional pixel where that multiplication is wrong. Signed HDR source RGB and existing coverage semantics are unchanged.

The optional field is validated and included in the exact dry-run/apply graph hash, and persisted history/template/hook reader minimum is schema17. When absent, the old single-contour schema15 and raster path are unchanged. Without an explicit feather profile this is hard-edge coverage of the stated rational approximation, not arbitrary overlapping Bézier boolean editing.

## Rational geometry and antialiasing

Project each source cubic's four controls to homogeneous destination coordinates and subdivide using homogeneous de Casteljau. With a pole-free reference quad, all homogeneous Bernstein weights have the same sign. Rational evaluation lies in the convex hull of projected controls: adaptive subdivision stops only when both interior controls are within requested distance of the **finite** chord (default 0.001 destination px; 0.0001–0.05). This is not the generally incorrect ordinary cubic through four separately transformed Cartesian controls. Depth, vertex count, intersection work and edge integration work are bounded. The result is an explicit subpixel approximation to the true rational curve, not a claim of symbolic exact curved area.

For the simple resulting polygon, integrate every directed nonhorizontal edge over each intersected pixel row. The integral of the affine horizontal edge position clipped to each pixel's left/right boundary is analytic, with complete-pixel contributions represented in a prefix difference plane. Summing the signed winding area in f64 handles offscreen clipping and fractional edge pixels without raster resampling or supersample shimmer. Output is either an opaque scalar matte or multiplication of existing source alpha by coverage; straight RGB (including signed HDR) is never changed or premultiplied twice.

The same-source authoring route stores the exact source asset ID, in-point, constant speed, fps, fit and frame-blend clock contract. Newly fitted schema16 contracts also record `linear_resample` and reject later changes to that decode/fit mode. It can change geometric registration (actual mismatched-aspect 33×19→64×48 cover test measured 0.437/0.562 pixel shifts of sharp edges). Older schema15 bound graphs without that field retain their original behavior; they cannot be retrospectively certified across mode changes, so re-track them when changing the fit algorithm. It rejects raw source slips, replacements, retimes, stale input geometry, incompatible upstream effects, link/script clock changes and extrapolated extensions. Same-source fitted geometry samples the held conformed picture lattice, including subframe preview, rather than moving a matte over an unchanged plate. The concrete scoped owning graph effect and source checkout must exist; generic direct effect application cannot impersonate that host. Only the actual half-open clip frame lattice determines the final held picture, including near a shortened out-point; a missing decoded frame refuses rather than borrowing the next/nearest window frame. The direct owning source must feed the fitted node; generic frozen-input graph exposure is unsupported. Frame-aligned head shifts are supported for native fixed KIMOPX rasters only at present. Compressed/other media head shifts may reset decoder seek/conform phase; the operation refuses these until a verified original-grid workflow is available. Tail trims that remain in the measured span remain valid. Adjustment-layer hosts likewise refuse because their compositor only mixes RGB, not the node’s declared alpha; precompose the backdrop instead. A detached target/manual graph is a freely editable local authored shape, **not** a live link to a tracked plate. The source file's bytes are verified at fit authoring/application; use original-media pinning separately to enforce future byte identity. An imported graph carrying a bound media identity must be explicitly rebuilt/rebound if that identity changes.

## Evidence

The isolated native geometry harness uses the actual geometry and pin solver with stub resource/cancellation context. Independent direct per-cell polygon clipping agreed to 2e-12, including offscreen edges; a strong perspective curve compared with a separate dense direct projection had max coverage difference 0.000587403 (naive Cartesian-control-point transformation: 0.183605). Endpoint-valid hidden fold and self-intersection tests refused. These are numerical kernel tests, not tracker or integrated engine certification. Native timeline graph tests independently evaluate fractional rectangle coverage, associated signed-HDR cutout, schema and strict guards. The real FFV1 moving-texture integration test runs KLT then robust fit, applies the exact rehearsed vector graph, evaluates the measured matte translation and refuses a stale slip or a potentially phase-changing compressed-media split without mutation. The fixed native raster fixture verifies a supported split with unchanged actual signed associated RGB and coverage, and held-source subframes. Native results must be reported by the integrated build, not assumed from this document.

Compound numerical evidence (actual geometry and native pin solver in isolated standard-library harness, stubbed resource/cancellation context): 6/6 tests, including orientation reversal, exact hole/island clipped cells, overlapping/touching/near-touching/nested refusal, strong perspective, original single-path regression and hidden fold rejection. Independent direct cell clipping differed by 4.44e-16 for the compound polygon and confirms a shared-edge pixel area of 0.33 (naive fractional alpha multiplication is 0.4392). A separate dense direct projection of three rational compound contours differed by at most 0.000553958 in pixel area at 0.001 px curve tolerance. Native graph, fit authoring, persistence and actual timeline acceptance remain separate integrated tests.

## Inward and outward feather (schema 18)

For a softer or deliberately asymmetric edge, set
`"feather":{"inner_px":3,"outer_px":4,"samples_per_axis":8}` on the graph
node or in an `apply_track_fit_matte` rehearsal. The inside and outside
widths are independent, in **destination pixels** after perspective mapping;
each ranges from 0 to 256, with a combined width of at least one pixel.
Omit the field for the original analytic hard-edge coverage. This profile
uses a constant-width band around the entire selection, not distinct
per-anchor feather handles or a source-space blur.

Given signed Euclidean distance `d` to the closest boundary (positive inside
the selected set), the continuous field is cubic smoothstep of
`clamp((d + outer_px)/(inner_px + outer_px), 0, 1)`. An exclusion hole
therefore fades in the opposite direction to an island, regardless of
contour winding. The compound shape is classified *before* feathering, not
by multiplying separately blurred contours. Beyond the feather band the
field is exactly zero or one. Whole tiles and pixels known to lie entirely
there use this exact plateau. Edge pixels use deterministic 4×4, 8×8
(default), 16×16 or 32×32 midpoint quadrature in f64, not exact analytic
integration or a promise of a scene-independent approximation error.
Raster dimensions, curve topology/precision, sample count, allocations and
edge queries are bounded; exhaustion refuses the render. The operation
changes coverage, not straight RGB. Rehearsal hashes include the feather
profile, and a saved project carrying it requires reader schema 18.

When the pinned clean RGB16 prepared speedboat derivative is available, run
`python3 tools/validation/projective_roto_stock_proof.py KIMO_MCP PREPARED OUT --compound --feather`
with the OpenEXR Python SDK, NumPy and Pillow installed. The driver uses
two actual tracked frames, a manually authored coastline, hole and island.
It compares geometry-selected pixels (including curved edges, both sides
of the band and exact plateaus) against a 64×64 quadrature oracle over
independently projected dense Béziers. It checks the masked grade on every
pixel and bit-identical source RGB wherever the actual matte is zero.
The report records the native executable name, input/output hashes,
rendered EXRs and independent errors; this is a scoped conformance test,
not a claim of ground-truth tracking or universal feather accuracy.

## Artist shape refinements (schema 19)

The original `points` and optional `contours` are the time-zero shape.
Add `shape_keys` to the graph or fitted-matte request to correct deformation
the measured plane cannot describe. Each key is a complete
`{"t":0.5,"points":[...],"contours":[...]}` in the **same reference coordinate
system**; omit `contours` at each key if the base has none. The ordered
correspondence of vertices and of contours must stay fixed, including
their roles. Do not rotate a path's vertex numbering when editing it.
Times must strictly increase after zero and before the half-open end.
At most 32 shape keys, with 4,096 additional authored vertices in total.

Reference anchors and incoming/outgoing cubic control positions interpolate
linearly between matching keyframes, then the current projective map is
applied; separately transforming only the endpoints and cross-fading
rasters would be incorrect. After the last key, hold that shape while the
plane can continue moving. Existing source-bound graphs still follow the
verified source picture clock. Every authored key is checked and every
rendered instant must pass the strict contour topology/clearance checks.
Two valid endpoint shapes can produce an invalid in-between; it is refused
at the requested sample rather than silently painting a self-crossing mask.
The engine does not prove validity for all unsampled instants, guess shape
correspondence, or automatically track a deforming silhouette.

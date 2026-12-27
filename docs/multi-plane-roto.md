# Independently tracked hard vector Boolean roto set

`apply_track_fit_roto_set` turns two to four **distinct measured planar
tracking regions of the same raw native shot** into one editable
`multi_plane_roto_matte` graph. Existing projective roto contours share one
homography; compositing two already-antialiased masks throws away subpixel
geometry. Two coincident half-pixel shapes have union AND intersection area
0.5, not the 0.75/0.25 from alpha-over/product. Complementary half-pixel
shapes have union 1 and intersection 0. This workflow combines actual
projected contours before calculating pixel area, including across moving
occluders and holdouts.

## Native measurement / authoring

1. Import an untrimmed native-size, native-rate RGB/gray video-only lossless
   FFV1 Matroska shot (≤256 MiB original), 2..120 contiguous original CFR frames. The strict
   `track_features_masked` source/clock/profile applies. Pin its original
   media pool asset using `pin_original_media`; review the actual full
   original SHA256. Use current scene-linear managed compositing, with
   legacy frame blend, HDR auto tone-map, color retagging and adaptive
   denoise disabled. Maintain identity fit and ordinary raw source geometry.
2. Author separate visibility masks/ROIs for each plane (for example exclude
   a moving foreground from a background measurement). Run
   `track_features_masked` on each and `fit_track_homography`. Each plane
   is its own distinct track/fit and reference ROI, no carried/earlier rows
   and no ECC or unmasked substitution. Review identities and actual motion;
   held-out residuals from the same tracker are evidence, not ground truth.
   The existing strict masked tracker measures the ordinary native source
   path and checks full original identity before/after measurement; it was
   not retroactively changed to decode a private snapshot. Its output is
   therefore not cryptographic proof against transient external replacement
   during that earlier measurement. The joint reader's immutable-source
   rule below applies to actual new-node picture consumption.
   For new shared sealed measurements, use `track_features_masked_set` and
   optional `apply_track_fit_roto_set require_sealed_measurement:true`; see
   [sealed multi-plane acquisition](sealed-multiplane-acquisition.md). This
   does not upgrade earlier track or saved graph provenance.
3. Provide each plane's independent reference Bézier paths in its measured
   reference quad, optional disjoint islands/holes, optionally interpolated
   fixed-correspondence artist shape keys, and an explicit Boolean tree.
   Every measured plane must appear. Hard geometry only; no feather fallback.
   Rehearse using explicit source SHA, minimum ≥6 heldout and maximum p95
   0.01..1 px. The existing per-plane authoring/fit checks rehash actual
   original bytes and each visibility-mask file, recheck measured frame
   coverage, role evidence, contour topology and perspective charts. The
   exact joint analytic sweep rehearses **all** measured frames; no partial
   application if any fails. Review returned graph, per-frame area, heldout
   evidence and plan SHA. `dry_run:false` requires matching project revision
   and exact graph plan SHA; one transaction appends one editable graph.

Example request shape (supply real fit IDs and actual authored points inside
the respective fitted quads):

```json
{"target_clip_id":"clip3","expect_source_sha256":"<reviewed original hash>",
 "planes":[{"id":"screen","fit_id":"fit1","points":[{"x":0.1,"y":0.2},{"x":0.7,"y":0.2},{"x":0.7,"y":0.8},{"x":0.1,"y":0.8}]},
           {"id":"occluder","fit_id":"fit2","points":[{"x":0.4,"y":0.3},{"x":0.8,"y":0.4},{"x":0.6,"y":0.8}]}],
 "expression":{"op":"subtract","args":["screen","occluder"]},
 "output":"matte","min_heldout":6,"max_heldout_p95_px":0.25,
 "dry_run":true,"include_rows":true}
```

`output:matte` produces opaque grayscale geometric coverage, and `cutout`
multiplies the existing source alpha while preserving its straight signed/HDR
RGB. Each leaf is an editable independent plane vector path, its shape keys
can refine the contour in its own reference chart; the measured reference
quad and frame-accurate quad keys have a persisted canonical digest together
with fit/track and visibility-mask provenance. Editing a measured quad key
without rebuilding its recorded digest is refused. The digest is metadata
integrity, not a signature proving physical accuracy. The measured original
SHA must match the existing original-media pin. Every preparation (even a
warm cache hit) performs a fresh bounded full SHA256 check; a new decode
window uses only a private read-only snapshot copied from a bounded regular
original file, explicitly checked against the reviewed pin. Re-probe the
native single-video FFV1 RGB/gray clock on that sealed member, decode from it
without proxy, direct seek or fallback, verify snapshot and live original
again, then publish complete frames with a distinct strict-cache provenance.
An ordinary previously warmed decode cannot supply this node. A same-stat
replacement is not a valid new decode or warm preparation. Sparse temporal
source bypasses are refused rather than claiming unverified provenance.
This does not lock the external artist file indefinitely: actual cached
pixels remain from the sealed reviewed source, and subsequent preparation
revalidates the live original. Thus source-clock drift, retime, replacement, unpin or
incompatible resampling are refused. The project stores native geometry, not
mutable session fit IDs or mask file references. The real visibility mask
bytes are verified during rehearsal/apply, not reloaded by later renders.

The actual host uses its exact decoded picture frame clock. The graph is
full static mix=1, direct source only, no graph clock override, frozen-input
shutter, effect-layer mask, adjustment or transition host, or color wrapper.
Intentional downstream masking/grades/compositing are available. The node is
an opt-in reader-schema23 feature, including stored canonical/historical
sequence graphs and literal template/hook operations. A lower declared
schema cannot silently reopen it. Standard signed working-light compositing
remains unchanged for older graphs.

## Geometry and bounded computation

Each plane uses the engine's existing certified rational-projective cubic
flattening at its reviewed 0.0001..0.05 pixel tolerance, with simple paths,
separated holes/islands, fixed topology across artist shape refinements and
nonfolding perspective charts. Cross-plane intersections are permitted.
The joint coverage algorithm is analytic for these **actual flattened
polygons**, not a claim of closed-form area of arbitrary rational curves.
Every destination pixel row is partitioned into vertical slabs at edge
endpoints and actual affine edge-order intersections. In each slab sweep
sorted x-boundaries, toggling group parity. A bounded Boolean expression
(2..4 planes; union/intersect/subtract/xor; ≤15 nodes, depth≤8, no unbounded
complement) compiles to a truth LUT on group memberships. Only selected
intervals contribute; their boundaries are affine in y. Analytically
integrate pixel-clipped interval widths, summing actual set area before the
single FLOAT32 coverage conversion. Coincident and complementary shapes
retain exact subpixel area. Offscreen edges remain in the parity sweep;
physical canvas clipping is applied to integrated intervals, not to the
independent input mattes. A crossing keeps the explicit edge-pair identity and a single common x
computed using the better-conditioned affine edge; this avoids exaggerating
y-ordinate roundoff on nearly horizontal edges. The total absolute analytic
area perturbation from endpoint correction is bounded at 1e-9 per row or
refused. Strict ordering and physical range checks refuse unresolved
crossings, not a fallback alpha combine.

Bounds: 8,388,608 pixels per frame/session pixel limit, 2..120 measured
native frames, ≤256 million raster pixel-frames in full joint rehearsal,
192 KiB bounded editable plan profile, ≤32768 flattened joint edges,
≤1,000,000 row fragments, ≤2048 active edges per row, ≤8,000,000 edge-pair
checks and ≤40,000,000 bounded sweep/interval operations per render, with
session memory and cancellation guards. Refuse unsupported configurations,
not smaller/silently approximated paths. No hard/soft mixture or automatic
new track assignment.

## Independent stock regression

`tools/validation/multi_plane_roto_stock_proof.py BINARY STOCK_DIR OUT_DIR`
checks original CC0 hashes, authors one controlled two-plane FFV1 shot from
speedboat and snowy mountain footage, measures separate actual masked native
LK tracks, validates against known authored geometry, runs four native
Boolean operators and an independently authored curved shape refinement,
checks complete native FLOAT EXRs against independent polygon clipping and
a matte-driven managed grade, and exercises refused operations plus project
reopen. Actual stock textures are not a claim about naturally inferred
independent scene motion. Output includes native EXRs, provenance, numerical
results and a comparison panel. The `--prepare-tracks-only` option runs the
measurement fixture without requiring the new node.

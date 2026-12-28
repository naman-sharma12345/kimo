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

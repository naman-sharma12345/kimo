# Reviewed deforming mesh plate warp

`warp_verified_mesh_sequence` is a native engine turnover command for
flexible surface picture reprojection: authored graphics on distorted
signs, cloth-like plates and non-planar displays need not share one global
homography. It **does not track or infer** missing surface geometry.

Supply a reviewed complete native scene-linear FLOAT32 RGBA EXR sequence
package directory and exact full manifest SHA256, an explicitly new output
directory, the desired output raster, exact matching rational source rate,
grid size, and one complete row-major destination pixel-boundary vertex
array per exact source frame. Example of a 2×2 grid, one reviewed source
frame 101, arbitrary 320×180 canvas:

```json
{"directory":"/reviewed/source","manifest_sha256":"<reviewed exact SHA256>",
 "dest_dir":"/approved/deformation","output_width":320,"output_height":180,
 "rate_num":24000,"rate_den":1001,"columns":2,"rows":2,
 "frames":[{"source_frame":101,"vertices":[[28,20],[285,34],[43,149],[273,156]]}]}
```

The regular UV grid spans [0, texture_width] × [0, texture_height] in
source pixel-boundary coordinates. Each cell is triangulated with the
shared TL→BR diagonal; the artist supplies every corresponding destination
vertex in the same row-major order. Coordinates can leave the canvas and
form a nonconvex outer silhouette. Triangles must remain positively
oriented, nondegenerate and a valid indexed planar embedding. A bounded
pairwise validation explicitly rejects non-indexed vertex/edge contact,
interior overlap (including positively wound but double-wrapped fans),
near-ambiguous degeneracy, and outer-boundary intersections before output
staging. Adjacent triangles share one actual indexed edge, not independent
corner locations. No holes, overdrawing sheets, general topology
reassignment, perspective correction inside a triangle, extrapolated
motion, guessed frame offset or interpolated missing keys.

## Native sample and alpha contract

For each source triangle enumerate only the overlapping sample-center
bilinear reconstruction cells (edge half-cells clamp to the edge sample).
Clip a source patch to the actual triangle, map the convex polygon by its
affine triangle map, and enumerate only pixels intersecting its destination
bounds. Carry affine local UV through the destination pixel clips; never
recompute an ill-conditioned inverse per pixel. Within a clipped fan
triangle, for affine nonnegative factors U,V,

```
integral(U*V) = area * (sum(U_i) * sum(V_i) + sum(U_i*V_i))/12.
```

The four U/V complement combinations are exactly the nonnegative bilinear
basis moments. Associate RGB with its original physical alpha *before*
weighting; accumulate f64 compensated RGB, alpha, and separate geometric
area. Independently integrate the directed external mesh boundary per
pixel using Green's theorem, clipping each affine edge's x-position across
pixel rows and columns. Compare this independent area to accumulated
triangle geometry (2e-9 absolute f64 gate), rejecting unresolved seams,
double geometry, or out-of-range physical coverage. This is a checked
floating arithmetic profile, not interval-certified arbitrary precision.

The output is a transparent-outside, ordinary associated scene-linear
FLOAT32 RGBA EXR sequence, signed/HDR preserved. The strict source reader
accepts manifest straight or explicitly tagged associated RGBA; nonzero
associated emission at zero alpha or unassociation overflow refuse. Each
selected source member is decoded from a private verified full-SHA
snapshot. All exact original bytes and manifest are checked before work
and again before output publication. Source frame numbers/rational clock,
working gamut and white reference persist in the output manifest. Every
output is independently reopened through the native ordinary still
reader and checked against the producer's exact expected straight FLOAT32
word SHA. The complete canonical package publishes atomically to a new
directory only. Ingest the resulting manifest with
`ingest_verified_exr_sequence`, if desired; the warp itself edits no
project and never overwrites originals or an existing destination.

Bounds: 2..17 shared vertices per axis, 1..120 complete source frames,
1..4096 output axes (at most 8,388,608 output pixels; session limits
apply), at most 1,048,576 source texels and 32 million texel-frames,
4 GiB encoded source package; 160 million admitted analytic work units
per frame and one billion aggregate. Enumerate actual source/destination
footprints, not all triangles × all source patches × all canvas pixels.
Per-frame working storage is bounded to the touched destination rectangle
and a single input/output frame, subject to memory/cancellation checks.

## Independent proof

Run `tools/validation/verified_mesh_warp_stock_proof.py BINARY STOCK_DIR OUT_DIR`.
The test authors distinct reviewed FLOAT32 textures from genuine CC0
stock, explicit signed/HDR graphics/alpha and four different moving,
non-planar UV meshes. The independent Python/OpenEXR SDK oracle clips
destination triangles to pixels **first**, cuts by inverse-affine patch
halfplanes, evaluates direct UV at a symmetric exact degree-two rule,
and separately clips an oriented exterior boundary fan. It verifies
all actual native EXR words, protected transparent exterior, independent
geometric seam closure, ordinary pinned native ingest and replay, an
associated-input roundtrip, exact SHA/schema/rate/topology refusals,
positive-triangle double winding, same-stat valid-SDK decoy, late alpha
failure without publishing and an existing-destination no-clobber gate.
The comparison panel composites actual native warped plates over a
display-only checkerboard; original FLOAT files are never clamped.

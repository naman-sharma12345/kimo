# Reviewed rectified intermediate-camera plate synthesis

`synthesize_verified_rectified_stereo_intermediate_view_sequence` creates a
new intermediate-camera plate only from original, externally reviewed
integer-disparity opaque front-parallel surface cells in two actual
synchronized cameras. Real studio applications include controlled
depth-card parallax moves, stereo turnover and determining which novel-view
areas truly have source coverage. It is not optical flow, general 3D scene
reconstruction, automatic depth estimation, neural view synthesis, arbitrary
camera motion or extrapolation.

## Reviewed inputs

Provide four distinct native verified straight FLOAT32 EXR original
sequences (`left`, `right`, `left_labels`, `right_labels`), with exact original
manifest SHA256, matching dimensions, contiguous source frame identities,
canonical rational rate, scene-linear gamut and physical white reference.
The cameras must have parallel equal focal length, equal principal point
and horizontal rectification. These are explicit reviewed assumptions,
not inferred or authenticated by the tool.

Declare the supported surface model
`reviewed_opaque_front_parallel_piecewise_constant_camera_cells`, radiance
model `reviewed_view_independent_scene_linear_radiance`, rectification profile
`parallel_common_focal_equal_principal_point_horizontal`, explicit common
focal length in pixels and physical baseline in meters. Provide two to eight
strictly descending distinct integer endpoint disparities `d` (1..128),
representing the actual artist-reviewed discrete fronto-parallel surfaces
nearest first. Conditional camera-axis distance is f*baseline/d. This
command does not infer a surface label from W42's measured patch hypotheses;
the artist must review labels, free-space evidence and unsupported geometry.

Every label is an explicitly reviewed numerical carrier with canonical
FLOAT32 RGB=d and A=1 for a visible reviewed surface; actual corresponding
source picture must be opaque and signed RGB in [-64,64]. A reviewed clear
ray through all listed surfaces is RGB=+0,A=1 with actual picture alpha
exactly 0. UNKNOWN is all four exact positive-zero words, regardless of
finite hidden/partial-alpha picture data. An unreviewed ray is never proof of
absence. No hidden picture value influences known radiance or silhouettes.

Physical source identities are pinned across every manifest/frame in all
four roles, retaining actual native source handles and validating the actual
open file handle used by original checkout and full source hash streaming.
Distinct paths to the same physical file via hardlinks refuse, but equal bytes
in distinct physical original files are legal. Unix uses device/inode;
Windows full native 128-bit FILE_ID_INFO, refusing unsupported or zero IDs.

## Exact rational intermediate camera

Specify reduced fraction p/q, 0<p<q≤4096, from actual left camera to the
right, unchanged optics. No camera position outside the reviewed baseline.
For each target pixel at x, plane d's left inverse coordinate is x+p*d/q,
right inverse x−(q−p)*d/q (cell coordinates, not bilinear point
interpolation). Integral endpoint disparity means both projected cell grids
have the same fractional residue. Partition each target pixel into exact
rational intervals at every actual shifted cell edge; at most P+1 intervals
for P plane labels, positive integer widths in q units.

For every target interval, examine each plane in both original cameras:
- Matching visible source label d is actual **presence**, with its actual RGB.
- A farther visible label or an explicitly reviewed empty ray proves
  **absence/free space** at the candidate plane.
- A nearer visible label blocks the ray: **unknown**, never evidence of
  absence. Out-of-raster or unreviewed source labels are unknown too.
- Any simultaneous presence and absence is an optical/registration
  contradiction: refuse the transaction. All observed dual-view colors must
  agree within the reviewed absolute RGB gate—even at a deeper plane
  behind the selected target surface.

Sweep near to far; only measured absence permits passing a nearer plane.
The first known present plane supplies actual color; the first unknown
plane ends the ray as UNKNOWN, even if farther color is visible elsewhere.
When all planes are known absent the ray is reviewed EMPTY. Two direct
visible RGB witnesses are mixed in the exact physical camera fraction;
a single witness supplies the original measured color unchanged. The
unknown ray is never extrapolated, stretched, guessed or filled. A target
surface visible only in the intermediate view and hidden in both
source cameras cannot be fabricated from either.

Classify actual paired RGB difference against the exact binary64 gate
using signed expansion comparison, including subnormal differences that a
rounded displayed difference can hide. Integrate each witnessed interval
with positive exact integer weights. The F32 input word times integer
area/camera weight is exactly representable in F64; use error-free
expansion to compare normalized numerator to adjacent F32 midpoints and
round once nearest-even, preserving all-constant actual words including
signed zero. Alpha is exact covered-surface fraction rounded to FLOAT32;
straight RGB averages only the actual visible supported portion.
A minimum known fraction is checked against exact coverage units, not a
rounded-up displayed F64 fraction. It may explicitly permit fully unknown
output with floor zero.

## Outputs and transaction

The new absent parent directory contains:

- `frame_XXXXXXXX.exr`: raw non-color FLOAT32 named coverage channels
  `KNOWN`, `EMPTY`, `UNKNOWN`, `SURFACE`, then `COV_Dxxx` per declared
  disparity. Exact native reopen/hash order matches manifest channel order.
  KNOWN=EMPTY+SURFACE, KNOWN+UNKNOWN=1 and per-disparity coverage sums to
  SURFACE before separate F32 rounding. It is **not** a scalar Z image;
  one target pixel can cover multiple actual depth planes.
- `manifest.json`: distinct raw schema
  `kimo.verified_rectified_stereo_intermediate_view.1`, exact frame clock,
  camera fraction, reviewed plane depths and named output SHA256.
- `view/`: standard verified straight FLOAT32 RGBA plate sequence, A=SURFACE.
  Known-empty and unknown are transparent, not indistinguishable in the raw
  sibling. Partial-alpha target edges are exact observed surface coverage,
  not guessed opaque color or hidden subpixel content.
- `provenance.json`: independently reviewed source role hashes, decoded
  input hashes, exact frame coverage units and complete source/target
  coverage accounting.

Atomic no-clobber parent publication on Linux/Windows: verify actual
original files live before final staged output validation, then rehash
each raw and child view frame/manifest/provenance, exact parent/child
member sets and plain non-reparse file/directory types before publish.
Reject changed originals, late output mutation, unexpected member,
nonmatching raster/clock/label semantics, resource excess or contradictory
physical evidence without project changes or exposed partial outputs.
Private stage is not a filesystem-wide lock against a same-UID adversary
after the final check.

Bounded profile: 2,097,152 pixels/frame, at most 8 planes and P+1 exact
intervals/pixel; 128 million plane tests/frame and 640 million aggregate,
32 million output texel-frames, 160 million aggregate source/view/raw
plane pixel visits subject to active resource limits, 8GiB reviewed
original bytes and 4GiB decoded/encoded raster output preflight/gates.
No temporal propagation or inferred opacity, no subpixel geometry
extrapolation outside the explicit piecewise-constant model.

## Independent actual-stock proof

`tools/validation/verified_rectified_stereo_intermediate_view_stock_proof.py`
uses original CC0 speedboat and mountain textures to author separate
opaque physical plane surfaces and two real visible controlled stereo
camera derivative plates. A fully separate held-out intermediate camera
renders the same actual scene at q equal subpixel microcells, never fed
to the producer. Some physical intermediate-visible far surface locations
are deliberately hidden by near surfaces in **both** original cameras.
An independent brute every-microcell source visibility model validates
native coverage, and an independent exact integer rational F32 rounding
oracle compares every native view and raw utility word. It checks false
accepted geometry and actual radiance witnesses against withheld truth,
rather than judging merely a pretty dissolve. It uses SDK actual file
bytes, same-stat originals, physical hardlink paths, contradictory presence
and absence, subnormal RGB threshold and rounded coverage threshold
witnesses, true EMPTY vs UNKNOWN, exact source clocks, late staged
raw/view mutations/member additions, native data routing and verified
view timeline/warm replay. Visual proof identifies actual unsupported
disocclusions separately and contrasts a naive screen crossfade. Controlled
stock derivatives are not photographed stereo or actual recovered geometry.

### Native checkpoint e6927a3b

Actual linked engine SHA256
`404e56753c936df2ca2896bdb83db6d3b853600de6e51bb15b48a6ec2df61c5d`,
OpenEXR SDK 3.5.5, native stock proof exit 0. The exact proof compared
266,112 raw numerical FLOAT32 words and 152,064 ordinary straight view
words against an independent integer-rounding microcell oracle, all exact.
From 190,080 actual target microcells, 184,005 have witnessed surface
radiance, 4,620 are reviewed empty and 1,455 are explicit unknown (99.2345%
known). Zero accepted incorrect geometry and zero incorrect actual source
radiance words against the wholly separate controlled target renderer.
All 1,185 genuinely target-visible microcells hidden in **both actual
endpoint cameras** remain unknown, not fabricated. 36,616 complete visible
target pixels match the actual withheld target words exactly; a naive
screen crossfade has mean absolute RGB error 0.18366 on those same pixels.

The separate actual measured pair-tolerance fixture matched 152,064 exact
view F32 words. 34 invalid requests refused without publication; all three
late raw/child-member/child-view mutation races witnessed a live original
rehash before the final output gate. Native explicit data routing matched
50,688 words exactly, all three standard view frames ingested, timeline
associated replay matched with zero error and 152,064 warm words identical.

- [Compact native receipt and source/output identities](assets/verified-stereo-intermediate-view-proof-e6927a3b.json)
- [Actual controlled stock camera comparison](assets/verified-stereo-intermediate-view-stock-w43.png)
- [Actual native unsupported-disocclusion detail](assets/verified-stereo-intermediate-view-disocclusion-w43.png)

These are actual native output frames of controlled CC0 stock-derived
camera views using reviewed discrete surfaces, not a claim of arbitrary
photographed scene reconstruction.

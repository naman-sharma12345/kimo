# Sample-correlated native CG-on-plate composition

`render_scene3d_registered_composite` integrates two existing native engine
paths: [scene-linear CGI beauty](scene-linear-beauty.md) and [planar shadow
catcher](scene-shadow-catcher.md). Unlike a foreground beauty OVER an
independently resolved shadowed plate, it evaluates **one shared camera sample
visibility decision before resolving**. This is an explicit calibrated planar
VFX shot profile, not a screen-space shadow filter or inferred photographic
geometry. The two independent earlier commands remain unchanged.

Example request (the `scene` is an existing explicit native static scene
descriptor with its camera-v2 and lights):

```json
{
  "scene": "... native scene descriptor ...",
  "options": {
    "receiver": {
      "center": [0, 0, 4],
      "normal": [0, 0, -1],
      "u_axis": [1, 0, 0],
      "half_size": [3, 2]
    },
    "ambient_irradiance": [1, 2, 0],
    "pixel_grid": 4
  },
  "width": 640,
  "height": 360,
  "gamut_id": 0,
  "reference_white_nits": 100,
  "plate": {
    "path": "/shots/calibrated-plate.exr",
    "camera_registered": true,
    "alpha_mode": "straight"
  },
  "path": "/shots/new-finished-plate.exr"
}
```

## Strict input and output

The caller explicitly supplies a *matching*, undistorted, centered,
square-pixel static pinhole camera and a full-frame lossless FLOAT32 RGBA EXR.
The existing bounded registered shadow plate decoder checks the exact
origin-zero raster, complete display/data window, single part/view,
lossless compression, FLOAT32 channels, camera/projection and alpha markers,
and matching any present color/white metadata. The new profile additionally
refuses embedded near/far and horizontal/vertical field-of-view declarations,
camera matrices, deep-state and film-keycode metadata, and known utility /
display-master layer names even if their channel names superficially match
ordinary RGBA. No crop, reframing, color
conversion, view transform, embedded unverified camera or other custom
projection/timing declarations are applied. Missing color metadata is still
an explicit caller declaration, not an inferred gamut. The new profile also
requires **A=1 at every plate pixel**; it cannot extrapolate unknown real
backgrounds through transparency. Explicit straight and associated input
storage are identical at A=1. Finite signed or over-unity RGB is valid.

Native referenced geometry must be explicit static primitive or indexed
stream and ordinary untextured opaque GGX materials; other source types
must first be baked to explicit streams. The same directional, inverse-square
point, angular sun and finite rectangle lights as the existing native
beauty/catcher are available. The single one-sided finite receiver has
authored world dimensions, orientation and position, not an inferred depth
map. It acts as a **primary holdout and Lambertian shadow target**, not a
CG material or a secondary illumination blocker. Add separate appropriate
explicit caster geometry when modeling unrelated real-world occlusion.
No positive aperture, shutter, texture/normal mapping, environment,
mirror, dielectric, emissive or indirect transport, or inferred real
geometry/color/light is admitted by this first joint profile.

The output is a finished lossless scene-linear FLOAT32 RGBA **opaque picture**
(`A=1`), named `registered-cg-plate-composite` with explicit straight alpha
and working chromaticities/white metadata. It is not an independent CGI
coverage/depth/ID pass or a dimensionless shadow transfer. It can be consumed
as a normal scene-linear picture, including by the strict reviewed EXR
sequence reader using a matching manifest; view/display transform is a
separate explicit operation.

## Joint physical integral

For each output pixel, let `P` be its authored plate RGB. Within that pixel
the renderer holds `P` constant across the selected 1×1, 2×2 or 4×4
centered camera grid: the engine does not invent unobserved subpixel
photographic color.

At each camera ray, compare the nearest actual renderable CG triangle
depth (camera-axis parameter) to the finite one-sided receiver intersection
in the **same ray coordinates**. An exact depth tie belongs to the receiver.
If the CG triangle is in front, evaluate the existing native GGX foreground
radiance `C_i` through actual geometric light shadow rays. If the receiver is
nearer, or no CG is visible and the receiver is hit, evaluate its existing
Lambertian RGB irradiance transfer `T_i = E_visible/E_total` through that same
opaque caster BVH, including the exact finite source segment and contact
policy. The receiver is not drawn as a CG mesh. A miss of both returns `P`.

```
Q_i = C_i          (nearest visible CGI)
    = P * T_i      (nearest authored receiver)
    = P            (neither)
Q   = sum_i Q_i / N
```

The resolver performs f64 RGB accumulation and a single final FLOAT32 cast.
This is deliberately **not** `avg(C) + (1-avg(CG coverage))*P*avg(T)`.
The latter multiplies two correlated averages and incorrectly darkens or
brightens some visible background samples at overlap edges. For example, if
CG covers two of four subpixels and casts a shadow only on those same two
hidden receiver samples, the uncovered half is actually fully lit. A
separately averaged shadow pass incorrectly darkens that fully lit remainder.

A channel with no CGI replacement and only unit transfer ratios retains the
original FLOAT32 word exactly, including signed zero, subnormal, signed HDR and
maximum finite positive/negative values. No tone map, clamping of that
authored RGB, or alpha multiplication of an independently associated CG pass
is performed. Nonfinite/overflow during work fails closed.

One native geometry compilation and BVH is shared, rather than generating
geometry independently for beauty and catcher. Ray preflight counts one
primary query and analytic receiver test plus the larger of the two possible
direct light ray plans for each shared sample. All actual foreground and
receiver visibility shares the existing 48M planned ray and 200M native
traversal bounds, geometry/image/session budgets and cancellation. The
transfer retains the existing opaque caster conventions, including
finite-endpoint visibility, two-sided casters, and exact closed contact.
The source remains read-only; private staging publishes only a complete
new EXR without overwriting any existing path.

## Independent verification

The `scene_shadow_catcher` native integration target adds:

- An independent closed-form oblique GGX + four-subpixel visibility
  counterexample to multiplying resolved foreground and shadow transfer.
- A nearer/tied finite receiver holdout, a rolled camera, original signed
  zero and maximum finite HDR words, and non-extrapolated receiver edges.
- Actual off-camera point/finite-area caster segments, beyond-emitter
  non-occlusion and independent projected-area/irradiance weights.
- Actual EXR dispatch and metadata, no-clobber, nonopaque and mismatched
  registration refusal, malformed receiver, unsupported texture/transport
  and lens, standard projection/depth/keycode and known utility/display layer
  refusals, and aggregate ray budget.

`tools/validation/scene_registered_composite_reference.py --exe PATH --out DIR`
uses the official OpenEXR SDK to author a complete signed/HDR registered plate,
independently projects all camera rays through three explicit rotation axes,
intersects finite rectangles, evaluates direct GGX and physical receiver
visibility, and verifies every output pixel and coverage/shadow count. It
also compares separate native renders at the exact 4× spatial sample lattice
(where foreground occupancy is binary before resolving) versus a deliberately
incorrect separately resolved OVER. The latter is a counterexample, not
an alternate renderer mode. It proves nearer receiver holdout, exact
unaltered plate words, real finite light links, strict failures and
no-overwrite. Nothing about arbitrary photographic scene geometry, stereo,
full studio GI or competing application parity is inferred.

## Animated native registered shot sequence

`render_scene3d_registered_composite_sequence` brings this same joint native
CG/receiver sampling into an editable production shot and exact timeline
handoff. It accepts an explicit reviewed input `kimo.verified-exr-sequence.1`
manifest directory, the native scene and Animation descriptor, and an
authored rational shutter. The Kimo verified EXR sequence importer can
directly ingest the resulting reviewed manifest; no retiming, video encoding,
or manually named PNG intermediates are needed.

```json
{
  "scene": "... explicit native scene ...",
  "animation": "... existing native node TRS, camera pose and light rails ...",
  "options": {
    "receiver": {
      "center": [0, 0, 4],
      "normal": [0, 0, -1],
      "u_axis": [1, 0, 0],
      "half_size": [3, 2]
    },
    "ambient_irradiance": [1, 2, 0],
    "pixel_grid": 2
  },
  "plate_directory": "/shots/reviewed-plate",
  "manifest_sha256": "<reviewed exact input manifest.json SHA256>",
  "registration": "per_frame_frozen_pinhole",
  "shutter": {
    "open_offset": -1,
    "close_offset": 1,
    "denominator": 2,
    "samples": 4
  },
  "output_dir": "/shots/finished-native-shot"
}
```

The reviewed input manifest declares the complete strict contiguous canonical
numbered original files, source frame numbers, exact rational frame rate,
size, scene-linear color, explicit straight/associated alpha and uniform
FLOAT32 storage. All source pixels must have A=1; RGB-only, translucent,
crop/padding, lens/projection/deep/utility, untrusted timing and conflicting
raster/color/alpha metadata are refused. Canonical recognized per-frame
sequence clock metadata must match the reviewed manifest. An existing
still sequence with explicitly normalized scene-linear color/white metadata
may be used directly; no inference of its physical camera or radiance.

**Camera registration across exposure.** The artist explicitly asserts each
original frame matches the native camera state at that exact rational source
frame timestamp. Native camera rails may vary between frames. At each
frame the center camera is frozen for every shutter tap. A photographed frame
is already a measurement integrated over its own exposure; Kimo does not
invent how each unobserved subframe camera photograph would look. Native
geometry and directional/point light rails are evaluated independently at
each real geometric shutter tap. The exact original plate pixel RGB is held
constant for its own spatial grid and exposure. This is not camera-motion
blur of the original plate, optical flow, inferred geometry, retiming,
material texture/recursive transport, or multi-bounce light reconstruction.

For exact frame number `f` and rate `num/den`, camera time is
`f*den/num` seconds. With `N` taps and authored rational offset numerators
`a,b` over denominator `d`, tap `k` is

```
t_k = (f + (a + (b-a)*(2k+1)/(2N))/d) * den/num
```

The engine forms these rational coordinates with integer numerators and
denominators before one conversion to the f64 seconds expected by existing
authored animation rails. Offsets are bounded to ±1 frame, denominator
1..4096, and intervals contain the center; 1 center sample requires zero
offsets, or choose 2/4/8 strictly increasing interior taps. The native TRS
replacement/Slerp and bounded key rules of geometric shutter beauty apply.
Each actual CGI/receiver visibility and direct shadow decision is made
before accumulating raw f64 scene-linear RGB, across all spatial and
temporal samples; the output is converted to FLOAT32 once. Independent
averaging of rounded earlier EXRs or of separate beauty and shadow passes
is not equivalent. Channels never changed at any tap preserve original
FLOAT32 bits, including signed zero/HDR, exactly.

The one-shot profile admits 1..16 frames, ≤64 total taps, at most 4096
pixels per axis plus session limits, 4 GiB aggregate original encoded plate
bytes, the shared 48M **whole-shot** planned ray and 200M actual opaque
traversal limits, and the native shutter topology/aggregate rebuild budgets.
All tap geometry/light work is planned before output rendering. Only one
decoded plate, f64 frame accumulator and geometry BVH is active per tap;
the native existing geometry and light kernels are used. Static W24
and the earlier independent shutter beauty path retain their contracts.

Every original frame is streaming copied through a bounded regular handle
into a private staged snapshot and hashed against the exact reviewed bytes.
Source reads do not follow swapped symlinks/special files or Windows
reparse points and consume at most the reviewed extent plus one byte.
The actual verified native decoder reads that snapshot only; it is checked
again and deleted before the next frame. All originals and the exact input
manifest are rechecked immediately before final publication. No source
snapshot or raw plate bytes are copied into final provenance.

Each output frame is named `frame_00000101.exr`, etc., retaining its original
rational source frame clock, explicit straight alpha A=1 and supported
linear ColorInteropID/chromaticities/white. One shared native output package
writer reopens each actual generated EXR through the same verified sequence
reader the timeline importer uses, hashes all straight RGBA FLOAT32 words
and compares with the native producer hash. The complete ordered manifest
records byte counts and SHA256, and `provenance.json` contains the reviewed
input manifest identity, editable native scene/animation/options, shutter,
per-frame center camera/tap times and actual render counts. The canonical
manifest format is accepted by `ingest_verified_exr_sequence` through its
existing exact manifest SHA and empty unlocked managed project track
requirements. The operation itself does not change a project. An atomic
Windows/Linux same-volume no-replace publication exposes only the complete
EXR sequence, manifest and provenance; any late refusal leaves originals
and any existing destination unchanged.

### Animated shot acceptance

The native `scene_shadow_catcher` regression target verifies exact fractional
NTSC plate frame clocks, moving native geometry/light and per-frame
camera freeze against an independent analytical rectangle visibility and
GGX/ratio integration, actual holdout at one shutter tap, a single-final-cast
adversary, exact timeline ingest and native rendering on record frames,
and same-stat changed last plate source/unsupported profile/occupied
destination refusal without any partial output. The common package helper
unit tests cover verified native reopen, exact signed-zero/HDR words,
nonopaque and wrong producer hash refusal, modified staged member,
private scratch leakage and final original recheck refusal.

Run `tools/validation/scene_registered_sequence_reference.py --exe KIMO_MCP
--out NEW_DIR` for the independent official OpenEXR SDK and actual native
timeline replay proof. `tools/validation/scene_registered_sequence_stock.py
--exe KIMO_MCP --stock VERIFIED_CC0_DERIVATIVE --out NEW_DIR` uses three real
licensed CC0 stock frames, an explicitly authored flat photo-projection
receiver, native animated CG and shadows, and separate midpoint versus
actual temporal exposure renders. It verifies the actual shutter package
by ingesting and re-exporting it at the exact frame clock. The stock
camera/radiance/sea geometry is not measured by these fixtures.

## Verified material maps across a native registered shot (W27)

The reviewed sequence command now admits optional **opaque native PBR
material maps** directly inside its actual pinhole geometry/receiver/shutter
ray loop. A map is a surface property sampled at the foreground intersection,
not a screen-space decal, tint after rendering, independently resolved beauty
or an opacity/shadow AOV. A one-center-tap sequence is also a reviewed
textured still; the legacy standalone registered composite, native beauty
and geometry-only catcher retain their previous profiles.

Use native slot fields on the explicit primitive/indexed-stream scene's
materials, as defined in [native scene material textures](scene-material-textures.md).
Each slot's image index addresses the corresponding ordered
`reviewed_textures` declaration in the sequence command:

```json
"reviewed_textures": [
  {
    "source_path": "/absolute/material-albedo.tiff",
    "bytes": 123456,
    "sha256": "<reviewed-exact-lowercase-sha256>",
    "domain": {"kind":"color","gamut_id":0,"transfer":"srgb"},
    "transform": {"offset":[0,0],"scale":[1,1],"rotation_deg":0}
  },
  {
    "source_path": "/absolute/packed-orm.tiff",
    "bytes": 123456,
    "sha256": "<reviewed-exact-lowercase-sha256>",
    "domain": {"kind":"data"}
  },
  {
    "source_path": "/absolute/normal.tiff",
    "bytes": 123456,
    "sha256": "<reviewed-exact-lowercase-sha256>",
    "domain": {"kind":"data"}
  }
],
"normal_tangent_contract": "authored_native_uv_tangent_frame"
```

Albedo uses the same managed color conversion **before** filtering/mip
creation into the plate sequence's working scene-linear gamut; metallic
uses B, roughness G and AO R from raw numerical packed data. AO affects
explicit diffuse ambient only. Normal maps use the actual transformed UV
tangent frame and existing signed/rotated/mirrored map conventions, not a
fabricated screen normal. Slot wrapping and nearest/linear filtering use
the established native area-correct mip pyramid and analytic ray/triangle
UV footprint, including the actual spatial sample grid. This remains
deterministic local isotropic mip filtering, **not** anisotropic EWA,
normal-variance roughness compensation or a shader graph.

All ordinary PBR maps are opaque; map alpha does not create visibility. The
separate reviewed geometric cutout profile below accepts dedicated contour maps.
There is no fractional opacity transmission, displacement, UDIM, material animation, diffuse/specular
recursive transport, arbitrary shader graph, implicit USD texture
connection or automatic tangent inference. The UV tangent contract is
required exactly when an actual referenced material uses a normal map.
It is not accepted as a mere declaration: every instantiated normal-mapped
triangle, including off-camera casters and every animated reflected or
nonuniform placement, must have a nondegenerate UV chart. Its authored
world tangent must have cosine alignment at least 0.95 with its projected
increasing-U differential, and its handedness must agree with the actual
increasing-V orientation. Split/rederive invalid tangent seams. The
[foreign USD bridge](foreign-scene-usd.md)'s explicitly labeled placeholder
tangents are not a replacement for actual normal-map tangent derivation.
This is a strict geometric consistency profile, not a general MikkTSpace
reconstruction or exact smooth tangent implementation equivalence.

### Reviewed source and shot limits

Every TIFF source is explicit absolute path, exact byte count and SHA-256.
1..16 maps, 512 MiB per encoded map, 1 GiB aggregate encoded map set, and
the native 4096 texture-axis/256 MiB prepared mip payload bounds. File
bytes are streamed only through bounded no-follow/nonblocking Unix or
non-reparse regular Windows handles into a private output-stage checkout.
Every consumed snapshot is exact SHA-verified; the actual TIFF decoder
reads only those private paths. The existing native immutable mip set is
prepared **once** for the complete shot. Private map copies are rehashed,
closed and removed after preparation. The original exact hashes and
source stamps are rechecked after all frame reopen/word verification,
at the output package's final no-clobber publication boundary. No private
map copies or internal checkout paths appear in the final package.

All reviewed maps must be bound to actual scene node material slots.
Texture bindings and conservative 128-million whole-shot lookup work
are preflighted before TIFF checkout. One nearest slot charges one
texel; one linear slot charges at most eight (two bilinear mip levels),
including two role evaluations if sharing an ORM map. Runtime counts
this bound on actual textured primary intersections, rather than
claiming it is the number of physical texture memory accesses. Existing
shot-wide rays, BVH traversal, geometry, frame-count, exact timing and
memory constraints remain in force. No per-ray texture decode or
allocation. CPU is the deterministic authoritative FLOAT scene-linear
path. The existing separate UNORM WGPU preview is not silently
substituted or claimed as a matching high-end GPU reference.

At each correlated sample, the nearest visible CGI material uses the
same native physically defined direct GGX and actual geometric
visibility as native beauty, or the sample uses its finite authored
receiver Lambertian shadow ratio/holdout, or unmodified original plate.
Ordinary PBR textures cannot change caster geometry or receiver shadow visibility
in this opaque profile; explicit geometric cutout bindings below are a separate visibility contract. One raw f64 spatial/temporal sum resolves the
finished FLOAT32 picture with exact A=1 and bit-preservation of untouched
stock words. The result remains an ordinary canonical verified EXR
sequence, ingested into the native timeline without format conversion.

When used, the output provenance additionally records the reviewed map
descriptors and `texture_stats`, including immutable prepared mip bytes,
whole-shot fetch plan/charged bound, actual textured samples and
verified normal-chart triangle count. Untextured W25 omits this metadata
and continues to use the same original renderer and exact word policy.

### Verification

```sh
# tifffile independently authors exact opaque RGB16/RGBA16 source maps;
# official ASWF OpenEXR SDK authors plates and reads actual native outputs.
python tools/validation/scene_registered_texture_reference.py \
  --exe /absolute/kimo-mcp --out /new/analytic-proof

python tools/validation/scene_registered_texture_stock.py \
  --exe /absolute/kimo-mcp --stock /reviewed/clean-rgb16.mkv --out /new/stock-proof
```

The independent analytic proof evaluates each original spatiotemporal
sample of a moving rectangular fixture: scene-linear decoded base,
raw packed metallic/roughness/AO, signed/rotated normal basis, true
native GGX, actual receiver occlusion, exact frozen photographic camera
clock, and one final FLOAT cast. An odd NPOT TIFF minifies to its
correct scene-linear area mean; wrong gamma-domain averaging and
separately resolved foreground/shadow references demonstrably disagree.
A textured raw temporal/holdout adversary preserves the single final
cast's 1-ULP difference. Re-reviewed equal-size/equal-mtime valid TIFF
substitutions change actual render pixels only after the explicit hash
change, while the stale review refuses. Unit tests prove that a
same-stat original swap **after preparation** cannot change the frozen
map shading and that the final original gate refuses it. Native
untextured reference, exact timeline replay, wrong role/alpha/normal
chart and fetch-budget refusals are separate checks.

The stock proof uses actual reviewed CC0 video frames and originally
authored TIFF16 enamel, metal/rough/AO and engraved tangent normal maps.
The actual moving native geometry carries these maps through temporal
shutter sampling. Scalar-material, center-sample and texture-shutter
native references distinguish material changes and actual exposure;
receiver shadow visibility remains identical for the corresponding
scalar and opaque-textured geometry. The source camera/finite
photo-projection receiver is explicitly authored, not inferred sea
geometry or photographic radiance.

On the initial exact native W27 checkpoint (before the final additional
normal-chart gate), the independent 16×16×3-frame material/geometry
fixture matched within 5.97e-8 absolute scene-linear error and the odd
NPOT mip fixture within 2.39e-7; wrong gamma averaging differed by up to
0.10036. All 3,072 timeline FLOAT32 words and the 3,072-word untextured
W25 reference were bit-exact. The true raw holdout/exposure adversary
returned 0x3f800001 rather than the wrong double-resolved 0x3f800000.

Three actual CC0 240×135 registered video frames with four exposure taps
and 2×2 spatial grid exercised 109,988 textured intersections, 1,555,200
primary rays and 528,502 physical receiver-light block events. The
native texture shot changed 10,476 frame-pixels versus its scalar
geometry reference and 22,241 versus native center-only texture
exposure. The 884,664-byte immutable prepared mip set was reused through
the complete shot, and all 388,800 native timeline replay FLOAT32 words
matched exactly. This is a bounded measured material/shot workflow, not
cross-renderer or complete DCC material parity.

## Reviewed geometric cutout contours in animated registered shots

The optional `cutout_materials` argument to
`render_scene3d_registered_composite_sequence` adds deterministic geometric
cutouts without introducing fractional opacity or changing the static/ordinary
opaque renderer. Supply the mask as one of the exact reviewed `reviewed_textures`
TIFF entries, with `domain: {"kind":"data"}` and optional explicit UV transform.
It must be a dedicated opaque RGB(A) grayscale texture (R=G=B and source alpha
exactly one everywhere), not a base-color/ORM/normal map. It may be reused by
multiple unique **instantiated double-sided** native materials, but not by
ordinary PBR slots. For example:

```json
{
  "reviewed_textures": [
    {"source_path":"/shot/reviewed-mask.tiff", "bytes":123456,
     "sha256":"<reviewed lowercase SHA256>", "domain":{"kind":"data"}}
  ],
  "cutout_materials": [
    {"material":0, "slot":{"image":0,"wrap_s":"clamp","wrap_t":"clamp","linear":true},
     "cutoff":0.5}
  ]
}
```

At a watertight triangle intersection, interpolate the actual authored UV
using normalized hit barycentrics and apply the reviewed texture's transform,
wrap and base-level nearest or bilinear filter. An intersection is solid iff
`mask >= cutoff`, with finite `0 < cutoff <= 1`. A rejected intersection
cannot terminate a ray, shrink the closest-hit traversal bound or displace a
coplanar accepted candidate. This exact decision runs at the primary camera
intersection, at the real foreground numerical-origin-to-light segment, and
at every actual finite receiver-to-light segment. Cutout-only shadows cast by
off-camera geometry therefore work; an otherwise visible hole does not erase
its neighbouring solid material from lighting. Ordinary shading, GGX,
receiver irradiance ratios, and the joint sample/time accumulation are reused.
The finished plate remains opaque straight FLOAT32 RGBA.

There is intentionally no averaged-alpha mip threshold, stochastic
alpha-to-coverage, screen-space post-mask, partial transmission, displacement,
or claim that a limited 1/2/4 spatial grid and 1/2/4/8 shutter taps reproduce
arbitrarily fine subpixel contours. The selected scalar level-zero geometry
is evaluated consistently for camera and all physical light segments. Increase
the actual sample grid within bounds or author/bake appropriate detail upstream.
Existing ordinary PBR slots retain their own footprint-driven mip filter.

Each mask's exact original bytes are privately checked out, decoded and
reverified with the established reviewed TIFF workflow. The renderer validates
nondegenerate transformed-instance UV charts on every masked triangle at every
actual shutter tap, including off-camera casters; no inferred UVs. Before TIFF
checkout, the conservative whole-shot plan bounds all camera/light segments
(including every authored sun/area light sample) times the total instanced
masked triangle texel charges at 128 million texel fetches. Runtime charges
actual candidate intersections before sampling and retains independent native
ray/traversal limits. Explicit profile and per-path mask candidate/hole counts
are included in editable provenance and result receipts only when enabled.
A refused source, chart, limit or render never publishes a partial package.

Reproduction with official OpenEXR and tifffile SDKs:
`tools/validation/scene_registered_cutout_reference.py` independently computes
planar intersections, UV contours, GGX, finite point/area illumination and
joint exposure, validates exact timeline replay and solid/absent/cutoff
metamorphic controls. `tools/validation/scene_registered_cutout_stock.py`
renders original ornamental cutout geometry into real CC0 stock frames and
compares the actual opaque and cutout paths and native center/exposure.

### Optically thin RGB absorbing sheets (registered sequence only)

Use optional `thin_absorbers` to author an **index-matched, nonreflective,
nonscattering sheet**. At each actual camera or direct-light ray crossing,
`normal_optical_depth: [r,g,b]` specifies the natural-log extinction along the
normal, bounded to [0,64] per component. This is optical depth, not opacity:
`ln(2)` transmits half at normal incidence and a quarter at cosine 0.5.
An optional dedicated reviewed raw RGB TIFF slot multiplies these three
depths at the actual hit UV (authored transform/wrap and level-zero nearest
or bilinear). It is not a display RGB filter or a PBR map.

A role material must be a **black, metallic 0, roughness 1, double-sided**
sentinel, AO/normal scales 1, no ordinary material maps. Bind at most eight
actual planar convex quads, each four indexed corners and two consistently
wound triangles. Materials/maps cannot ambiguously double as geometric
cutouts or PBR slots. Example binding (in addition to a valid registered
shot, its geometry and the sentinel):

```json
{"thin_absorbers":[{"material":0,"normal_optical_depth":[0.1,1.1,0.4],
  "slot":{"image":0,"wrap_s":"clamp","wrap_t":"clamp","linear":true}}]}
```

For each finite segment Kimo finds the nearest ordinary terminal (including
actual cutout contours), integrates only distinct sheet crossings strictly
before that terminal or finite emitter, and multiplies the corresponding
incident or camera radiance by `exp(-sum(tau * map / abs(n·unit(direction))))`.
The authored receiver uses transmitted visible / unfiltered total RGB
irradiance including ambient. The ambient fill itself is not a traced beam.
Signed/HDR opaque plates remain opaque; an ordinary object behind the sheet
is shaded rather than replaced with a fabricated background. The camera is
matched to each photographic frame; animated sheet geometry, object
visibility and lighting share each actual spatial/shutter sample. This does
not trace general translucent objects, Fresnel interfaces, refracted rays,
volumes or caustics.

Topology/planarity and mapped UV orientation are checked on every transformed
shutter tap, including off-camera sheets. Opposite sides of one shared
diagonal count once; coincident distinct sheets, ambiguous terminal contact,
coplanar intersections, grazing crossings below cosine 1e-7, or over-budget
requests fail instead of producing a plausible-looking partial result. Both
the whole-shot intersection/texel cap (128M) and the shared native traversal
cap apply. Per-frame stats count actual sheet crossings, not shaded pixels.
Independent SDK and real CC0 example drivers:
`tools/validation/scene_registered_absorber_{reference,stock}.py`.

### Hash-reviewed spherical lighting probe (registered sequence only)

A spherical light probe is an explicit measured-or-authored HDR radiance
source, not the original picture or automatically inferred lighting. Supply
`reviewed_environment` at the same command level as the existing reviewed
textures and optical roles:

```json
{"reviewed_environment":{"source_path":"/absolute/probe.exr",
  "bytes":123456,"sha256":"<64 lowercase hex digits>",
  "projection":"cell_latlong_y_up","rotation_degrees":35,"polar_bins":8}}
```

The source must be a static 2:1 cell-centered spherical EXR (not the
OpenEXR seam-duplicated LATLONG format). RGB only, HALF/FLOAT, finite
nonnegative linear radiance, matching plate working gamut/chromaticities,
matching reference-white metadata, recognized scene-linear color-space tag,
lossless single-level origin-zero raster, no A, camera/timing/projection
tags, or utility layer. Normalize an imported panoramic photo upstream;
this workflow does not infer exposure, white balance, spherical orientation
or radiometric calibration from metadata guesses.

The original finite-area angular cells overlap each quadrature bin by exact
solid angle; native world +Y is the angular rotation axis; the zero
azimuth direction is -Z. Choose polar bins 4,8,16,32,64,128 (2r by r).
At each actual correlated camera/geometry/time sample, foreground GGX sees
the corresponding directional radiance integrals through true native
visibility. The authored receiver sums incident cosine-weighted visible
and total RGB irradiance, including existing direct lights and ambient,
then transfers that ratio to the original plate. The geometric cutout
and pure absorbing optical sheet predicates apply to every probe shadow
ray, as for all existing light types. It is finite angular quadrature,
not continuous infinite-resolution lighting; fine highlights or silhouettes
may require a larger grid. The probe is not visible in uncovered camera
rays and does not replace the photographed sky. No inferred GI, reflections
of the environment background, or photographic ambient recovery is claimed.

A conservative upper bound before opening the EXR includes all possible
quadrature bins for all spatial/shutter samples, including existing direct
lights and reviewed optical/mask material work. Actual nonzero bins and
the existing common ray/traversal budgets still govern rendering. The
engine decodes the exact private SHA-verified source once per shot;
before no-clobber publication it rechecks the original. Editable provenance
retains the reviewed probe descriptor, active direction count,
spherical integral and actual foreground/receiver connection counters.
The black-probe identity and opaque previous workflows retain exact words.
SDK and real stock fixtures:
`tools/validation/scene_registered_probe_{reference,stock}.py`.

### Native articulated character geometry (registered sequence only)

A registered shot may now include the existing editable native `skin`
source described in [skin rig](skin-rig.md). Joint keys, inverse binds,
normalized influences, linear blend or rigid dual quaternion skinning,
and sparse additive pre-skin morph tracks are evaluated at every actual
rational shutter midpoint. There is no preliminary center-pose warp or
averaged RGBA deformation. Original editable descriptors and keys remain
unchanged in the output provenance.

Every distinct referenced rig produces exactly **one** actual posed
indexed stream per shutter tap. All instances of that source share it, and
then apply their own sampled scene-node world transforms before building
the same native ray geometry. As a result, camera coverage, highlights,
foreground occlusion, receiver casts, true geometric UV cutouts, direct
lights and reviewed spherical probes all address the actual deformed
triangles. Existing native authored UV/tangent validation and strict
normal/geometry admission still apply. Skinning is compatible with a
separate rigid absorbing optical sheet, but a deforming rig may not itself
bind the pure planar optical-sheet role.

Whole-shot admission bounds actual topology, including instances, unique
rig sources (max16), influence rows (max8), joint/morph keys (max262144
aggregate), sparse corrections and a conservative pose evaluation limit
(64M operation units or session max_samples), plus existing camera/light,
geometry and traversal caps. The native sampler does not clone the immutable
rig and keys per tap; it replaces a private posed source in the compiler
shell. Folded/singular/degenerate native geometry is refused rather than
approximated (including failures late in a shot; no partial package is
published). Per-frame and total pose counts provide the actual unique
stream and instanced triangle evidence. Native normal/tangent interpolation
retains the existing skin differential approximation, not strain or cloth
simulation. No topology-varying mesh cache, automatic tracking, inverse
rigging or arbitrary USD deformation graph claim is made.

Actual independent SDK pose, camera, shadow and physical lighting proof:
`tools/validation/scene_registered_rig_reference.py`. Real CC0 textured
articulated studio sculpture:
`tools/validation/scene_registered_rig_stock.py`.

### Rendering into an original distorted plate

If a shot is still in camera space, use
`registration: "per_frame_frozen_brown_conrady"` and supply a single
`calibrated_lens` object. This changes the camera rays, **not the plate**.
The compositor takes each scene-linear plate pixel at its original raster
address. Virtual characters, receiver shadows and filtered material textures
are computed on the calibrated subpixel rays. Do not use this mode on an
already undistorted plate unless that is also the intended camera model.

Example for a 1920 × 1080 raster, a 1000 px focal length and an authored
off-center principal point (illustrative, not a measured camera):

```json
{
  "registration": "per_frame_frozen_brown_conrady",
  "calibrated_lens": {
    "width": 1920, "height": 1080, "focal_px": 1000.0,
    "cx_px": 960.0, "cy_px": 542.0,
    "k1": 0.12, "k2": 0.02, "p1": 0.001, "p2": -0.002,
    "certified_radius": 1.5
  }
}
```

Coordinates start at the top-left raster **boundary**, with the center of
pixel (0,0) at (.5,.5), x right, y down. The four Brown-Conrady coefficients
map ideal normalized coordinates to distorted coordinates using radial
terms k1/k2 and tangential terms p1/p2. Camera focal length in pixels is
`height * (camera.focal_length / camera.sensor_height)` and must match the
declared calibration. Use the actual calibration for the supplied raster,
including any crop or scale; the engine does not infer that transformation.
The declared normalized radius must certify a nonfolding map and enclose
the full ideal and distorted raster domains. Out-of-profile coefficients,
ambiguous/folded or incomplete domains and unbudgeted work are refused.

For every spatial sample the native solver finds the ideal ray with a
certified inverse error bound of at most 1e-7 px. Its local inverse
Jacobian gives the texture-filter footprint in the original distorted
raster. A shot reuses this camera-local lattice across frames and actual
shutter taps; each frame still uses its own center-time camera pose.
Exactly centered zero distortion with bit-identical focal scale uses the
legacy pinhole arithmetic and allocates no lattice. For normal calibrated
operation the cap is 8,388,608 spatial samples (or a lower session limit),
in addition to the whole-shot ray, geometry, traversal and memory budgets.
Fixed calibration only: no anamorphic/non-square focal model, coefficient
fitting, rolling shutter, automatic lens tracking or reconstruction of the
photograph's geometry/exposure. Calibration and inversion statistics are
saved in editable provenance.

From the repository root, with NumPy, Pillow, tifffile, the official
OpenEXR Python SDK and FFmpeg available:

```sh
python tools/validation/scene_registered_lens_reference.py --exe /path/to/kimo-mcp --out NEW_SDK_DIRECTORY
python tools/validation/scene_registered_lens_stock.py --exe /path/to/kimo-mcp --stock /path/to/clean-rgb16.mkv --out NEW_STOCK_DIRECTORY
```

The stock input is the reviewed first-seven-frame, 320 × 180 lossless FFV1
GBRP16LE derivative, not the original VP8 WebM. Its SHA256 is
`a141bf709f247f846bec6e49d4f7576702e448fe2089607a3fc47749c2615296`.
Both the original and derivative are credited in the stock report.

The first driver uses a numerical inverse and numerical ray derivatives
independent of the native analytic Jacobian. It checks the actual rendered
articulation, occlusion, textured minification, old-pinhole identity, EXR
timeline replay and typed refusals. The second compares two virtual cameras
on the same licensed footage and checks the complete independently predicted
coverage of a flat test patch, including all uncovered original pixels.
The stock test deliberately uses an authored lens, not an asserted recovered
camera calibration.

Optional silent 0.8-second native animation study (20 distinct exposures at
25 fps, 384 × 216) using the exact reviewed **original** speedboat WebM
rather than the three-frame proof's lossless derivative:

```sh
python tools/validation/scene_registered_rig_clip.py --calibrated --exe /path/to/kimo-mcp --stock /path/to/speedboat.webm --out NEW_CLIP_DIRECTORY
```

The clip driver selects original source photographs by their rational PTS,
renders animated articulated geometry through the authored calibrated lens,
audits the untouched pixel counts and complete native FLOAT32 image/EXR
hashes, then encodes a silent display-only H.264 preview. The preview
encoder checks distinct decoded frames and bounded RGB code error; it is
not advertised as a lossless master.

### Authored photographic proxy mesh receivers and holdouts

For matchmove and studio set-extension shots, the original plate may
contain multiple photographed surfaces at different depths. A single
rectangular catcher cannot distinguish them. The registered *sequence*
command now admits explicit static native mesh proxy nodes, which represent
real surfaces rather than virtual shaded materials. Example:

```json
{
  "photographic_proxies": {
    "include_planar_receiver": false,
    "nodes": [
      {"node": 2, "role": "receiver"},
      {"node": 3, "role": "receiver"},
      {"node": 4, "role": "holdout"}
    ]
  }
}
```

Each node index identifies **one particular instance** in the explicit
`scene.nodes` array. Its source must be a rigid primitive or indexed native
stream, its finite world transform static, its material explicitly
double-sided and untextured. Native scene/geometry validation and shared
resource limits still apply. References must be unique (1..64); animated
rigs are allowed for inserted CGI but never the photographic proxies
themselves. Both mesh roles cast opaque secondary shadows onto the CGI.
The `holdout` role displays the original photographed pixel with no
additional shadow multiplication. The `receiver` role displays the
photographed pixel with physically correlated differential shadows
computed at its actual geometric facet. Native signed/HDR RGB and exact
unchanged words are preserved.

When `include_planar_receiver` is false, omit `options.receiver`.
When true, the existing analytic one-sided plane must be provided and
also uses the differential calculation. The actual real mesh wins exact
camera-depth ties with virtual material and the analytic plane, and the
stable native triangle-ID policy decides ties between real mesh triangles.
The two closest queries address the *same* shared native BVH, so rejected
far/occluded intersections cannot shade or terminate the camera sample.

For each authored direct or spherical-probe direction, evaluate the
Lambertian contribution (E_i) at the actual receiver point and geometric
facet normal. Let (R_i) be binary visibility through the authored real
proxy scene alone; (V_i) is binary visibility through the inserted
opaque geometry. The plate already contains the real-world illumination,
so the additional inserted shadow transfer is:

```
T = (ambient + sum(E_i * R_i * V_i)) /
    (ambient + sum(E_i * R_i))
```

Each RGB channel uses its own scene-linear irradiance. A zero reference
denominator is identity. A ray already blocked by real geometry is
excluded from *both* accumulations. Applying the simpler old
all-lights denominator to a surveyed scene would incorrectly darken
existing photographed shadows even when nothing virtual has been inserted.
Each query uses its actual finite emitter endpoint (or the existing
directional ray bound), the native barycentric outward-ULP shading origin
and exact receiver-triangle self-skip. The analytic plane retains its
existing closed contact policy. Receiver and joint camera/geometry
integration precede the single FLOAT32 spatial/shutter resolve.

The first strict proxy profile supports ordinary opaque native CGI,
reviewed PBR textures, articulated virtual geometry, existing authored
directional/sun/point/area light distributions, reviewed HDR probes and
the original Brown-Conrady raster. Combining `photographic_proxies` with
`cutout_materials` or `thin_absorbers` is explicitly refused, not silently
approximated. Node roles, actual reference/insert queries and occlusion
counters appear in editable provenance; both camera visibility queries and
all direct-light segments are charged under the bounded whole-shot plan.
The existing no-proxy workflow remains unchanged. This is an explicit
author-supplied scene approximation: no inferred depth or geometry, camera
tracking, non-opaque photographic reconstruction, reflected or indirect
transport, or re-estimation of ambient light is claimed.

Reproduction with NumPy, Pillow, tifffile, FFmpeg and official OpenEXR SDK:

```sh
python tools/validation/scene_registered_proxy_reference.py --exe /path/to/kimo-mcp --out NEW_SDK_DIRECTORY
python tools/validation/scene_registered_proxy_stock.py --exe /path/to/kimo-mcp --stock /path/to/clean-rgb16.mkv --out NEW_STOCK_DIRECTORY
```

The SDK proof uses independent finite plane intersections, facet irradiance,
geometric occlusion segments, virtual GGX and numerical calibrated rays.
It tests the real-only identity, an exactly coincident real-vs-virtual
holdout with the virtual draw first, the unchanged source pixels, the
optional differential analytic plane and strict transactional failures.
The reviewed-stock proof also runs the physical oracle on genuine licensed
video pixels. A separate illustrative artistic shot uses manually authored
nonplanar 3D island proxy geometry and compares it with the same unmasked
native articulated CGI. Its silhouette coverage is independently computed
with explicit 3D ray/triangle intersections. The island depth and contour
are **authored**, not recovered from the photography.

Optional short silent moving-geometry holdout demonstration (16 frames at
25 fps, 320 × 180; exact original reviewed speedboat WebM):

```sh
python tools/validation/scene_registered_proxy_clip.py --exe /path/to/kimo-mcp --stock /path/to/speedboat.webm --out NEW_CLIP_DIRECTORY
```

Each actual native exposure checks complete source/EXR hashes and the
independently intersected authored island holdout pixels bit-for-bit.
The original source timestamps determine selected photographs; no camera
tracking or photographic depth is inferred. The final silent H.264
preview is display-only and checks distinct decoded pictures plus
bounded RGB-code error.

### Photographic refraction with certified native convex glass

Use the separate native `render_scene3d_registered_glass_sequence` command
when inserting a physically refracting medium into a camera-matched
photograph. Unlike an ordinary glass RGBA layer or screen-space distortion,
the returned pixels are the **already modeled, finished opaque picture**.
The actual closed convex mesh is traced at every camera, spatial and
rational shutter sample. Actual world-space optical exit rays either
intersect the explicitly authored finite photographic radiance screen or
escape to an explicitly known exterior. This is not a general compositing
layer reusable over arbitrary backgrounds.

Example additional controls (the usual explicit `scene`, `animation`,
`registration`, original manifest SHA, `shutter` and new output directory
are also required):

```json
{
  "glass": {
    "ior": 1.5,
    "absorption_per_scene_unit": [0.25, 0.45, 0.7],
    "max_segments": 64,
    "max_absolute_error": 0.000001
  },
  "options": {
    "photo_plane": {
      "center": [0, 0, 6],
      "normal": [0, 0, -1],
      "u_axis": [1, 0, 0],
      "half_size": [2.9, 1.78]
    },
    "projection_contract": "visible_static_diffuse_camera_projection",
    "outside_screen": "reviewed_environment",
    "pixel_grid": 2
  }
}
```

This first strict profile admits exactly one outward explicit native
convex medium (rigid primitive or indexed native stream, single node and
untextured one-sided material). All actual transformed interfaces are
certified closed, manifold, convex and correctly oriented; ambiguous
sharp-edge hits, camera near-plane clipping and glass crossing/touching
the photo plane fail closed. Only rigid native node transform and camera
center-pose animation is admitted. There are no extra ordinary proxy or
virtual geometry, light tracks, cutouts, material maps, dispersion, other
media or invented light/caustic transport. The caller asserts the screen
is a static visible diffuse surface matched to the photographed image;
its world geometry/depth is **authored, not inferred**. A view-dependent
photographed reflection is not magically reconstructed as another view.

Each exterior ray on the screen is reprojected from its actual intersection
through the frozen world-to-camera pose and matching original raster
(pinhole or forward Brown–Conrady, using the same globally certified lens
as the camera inverse). Fixed scene-linear bilinear pixel-center
interpolation samples original FLOAT32 pixels. Continuous support of the
**entire finite screen** is certified over 64 subrectangles of positive
camera depth using conservative perspective-corner hulls and outward
polynomial intervals; requiring every point within original pixel-center
support bounds even low-energy omitted internal paths. There is no source
border extrapolation or invented unseen photographic radiance. Actual
projections are independently checked for support. The screen remains
read-only during all spatial/shutter/optical paths. Unbent IOR=1 rays must
reciprocally hit the original sample; the original pixel is not blurred or
resampled, and zero absorption gives exact original words. Outside virtual
glass the original opaque photograph remains bit-identical.

Escapes missing the finite screen are explicitly `reviewed_environment`
(exact original hash-bound HDR EXR cells; include `reviewed_environment`)
or `explicit_black` (no environment). They do not represent recovered
surroundings, direct GI or a camera background. The existing certified
closed-convex implementation traces actual Fresnel entry/exit reflection,
Beer–Lambert path distance and total internal reflection; the omission
bound includes the per-channel maximum radiance of both the exact
reviewed exterior and immutable original image. This is a bound on
omitted internal path energy, not a promise about photographic
reconstruction or finite spatial sampling error. Original input must be
opaque FLOAT32 nonnegative finite physical scene-linear radiance (signed
zero is legal); negative radiance is refused rather than clamped.
Whole-shot camera/internal/exterior ray count, photo texel reads, actual
BVH traversal and topology certificate work are separately bounded.
The strict transaction reopens and word-hashes outputs, verifies all
originals before publication, and writes editable optics, exact frame
clock, screen support and actual native statistics to provenance.

Reproduction with the official OpenEXR Python SDK, NumPy, Pillow and FFmpeg:

```sh
python tools/validation/scene_registered_glass_reference.py --exe /path/to/kimo-mcp --out NEW_SDK_DIRECTORY
python tools/validation/scene_registered_glass_stock.py --exe /path/to/kimo-mcp --stock /path/to/clean-rgb16.mkv --out NEW_STOCK_DIRECTORY
```

The independent SDK oracle uses analytic convex-box entry/exit planes,
Snell/Fresnel/Beer and numerical calibrated camera projection, exact
environment cells and explicit original sample reconstruction. It also
calculates a deliberately incorrect no-refraction photographic control,
compares the infinite optical tail to the native omission bound, checks
neutral compatibility and real exterior pixels, and exercises typed
failure/no-clobber cases. The real-stock proof uses the exact reviewed
CC0 footage derivative and a larger actual native glass-on-stock render.

Optional silent moving crystal demonstration using the exact original
licensed speedboat WebM and actual source presentation timestamps:

```sh
python tools/validation/scene_registered_glass_clip.py --exe /path/to/kimo-mcp --stock /path/to/speedboat.webm --out NEW_GLASS_CLIP_DIRECTORY
```

The faceted crystal uses a strictly convex native octahedron and actual
rigid rotation at each of two rational shutter taps per frame. Its 128
segment optical budget is explicitly selected to keep the requested
absolute omitted-radiance bound at 1e-5 even on lengthy internally
reflected paths; a smaller insufficient path budget refuses. The 16 native
240 × 135 FLOAT32 pictures include independently checked actual convex
halfspace camera coverage, source and output hashes, and exact exterior
original pixels. The silent 25 fps H.264 preview uses an explicitly
documented one-pixel bottom display pad to meet 4:2:0 even-height
encoding (240 × 136); no native EXR is resized or modified. Decoded
picture differences are checked on the original 240 × 135 raster.

### Differential real-photo reflection receivers

A real mirror, polished panel or authored ideal-specular surrogate in a
photographed set can now receive actual off-camera CGI reflections without
adding a second copy of its existing reflected illumination. This is the
optical counterpart of the differential photographic shadow receiver,
within the original registered-shot native tool.

```json
{
  "photographic_proxies": {
    "include_planar_receiver": false,
    "reflection_reference": "reviewed_environment_escape",
    "nodes": [
      {"node": 3, "role": "reflection_receiver",
       "reflectance_rgb": [0.45, 0.61, 0.72]},
      {"node": 4, "role": "holdout"}
    ]
  }
}
```

Each reflection receiver is a static, double-sided, untextured, rigid
authored real mesh/primitive. RGB ideal-delta reflectance in [0,1] is
required specifically on that node; an ordinary roughness or metallic
value is **not** silently interpreted as a mirror. The explicitly
selected original-reference mode is either `reviewed_environment_escape`
(exact reviewed EXR environment cells retained, including calibrated Y
rotation) or `explicit_black_escape` (no reviewed HDR probe). The user
asserts that this modeled reflected radiance component is present in the
original photographed pixel. This is not the inference of an unknown
reflection from a single camera image.

At each actual camera sample, the nearest real/virtual geometry and
depth tie policy remain the same as the existing registered shot. If the
nearest real geometry is a reflection receiver, trace the ideal reflected
direction on its actual geometric facet from the native barycentric
robust origin, excluding the hit triangle. Independently compare nearest
real and virtual geometry in the same BVH. Real geometry wins exact
reflected-depth ties and blocks inserted reflections; if no virtual
geometry wins, the original photograph is unchanged. If a virtual hit
would replace a farther **real** reflected proxy hit, its reference
radiance is unknown and the request refuses. The renderer never
reprojects arbitrary unseen reflected photo pixels or paints a guessed
off-camera world.

For an actual virtual hit replacing a known reference escape, evaluate
the same native GGX/direct/probe visibility at the secondary actual
geometry, from the **reflected** view. The differential correction of
the original RGB pixel (P) is:

```
Q = (P - reflectance_rgb * L_reference)
    + reflectance_rgb * L_virtual
```

No extra inverse-square or diffuse cosine belongs to the ideal-delta
reflection. Each changed RGB component requires sufficient nonnegative
modeled reference energy in that original pixel, otherwise it fails
closed (no clamp or invented baseline). A zero delta or zero reflectance
preserves the exact original word, including signed zero. Foreground CGI
visibility, real blockers, reflections and optional other native mesh
differential shadow receivers all resolve together over the actual
spatial/rational shutter samples, with a single final FLOAT32 resolve.
The immutable original plate is never warped, and no independent
averaged beauty-over-reflection layer is fabricated.

This initial reflection profile is deliberately bounded: one ideal
reflection bounce, geometric facet normal, ordinary **untextured** opaque
virtual scene, real mesh holdouts and real mesh receivers only (no
analytic plane, textured secondary footprint approximation, thin
absorbing sheets, cutout transport, recursive or rough reflections).
Existing calibrated Brown–Conrady and pinhole camera registration,
rigid/rigged virtual CGI, native direct/area/probe lighting and full
verified sequence output remain available. All primary, reflected
real/virtual and actual secondary light queries share the admitted whole
shot and native traversal work. Reflection receipts distinguish
real-blocked paths, exact depth ties, known-reference replacements,
removed and added radiance, and actual secondary direct/probe work.
Legacy nonreflective proxy receipts and picture behavior are unchanged.

Reproduction with NumPy, Pillow, tifffile, FFmpeg and the official
OpenEXR SDK:

```sh
python tools/validation/scene_registered_reflection_reference.py --exe /path/to/kimo-mcp --out NEW_SDK_DIRECTORY
python tools/validation/scene_registered_reflection_stock.py --exe /path/to/kimo-mcp --stock /path/to/clean-rgb16.mkv --out NEW_STOCK_DIRECTORY
```

The SDK fixture computes actual off-camera reflected geometry, finite
light segments, real/virtual reflected ties, exact HDR cell lookup and
secondary GGX independently. Deliberately incorrect additive double-count
and original-camera-view controls measure why the differential path is
needed. The real-stock witness explicitly authors a known HDR component
into genuine reviewed footage, and separately the visual art proof uses
the **unaltered original stock** with an explicitly black-reference ideal
flat reflecting surrogate. Native geometric reflection of authored
virtual sculpture is independently intersected against its explicit
indexed mesh. Neither artistic example claims that the real ocean
surface's depth, BRDF or initial reflected radiance was measured.

Optional silent moving-reflection demonstration using exact original
licensed footage presentation timestamps:

```sh
python tools/validation/scene_registered_reflection_clip.py --exe /path/to/kimo-mcp --stock /path/to/speedboat.webm --out NEW_REFLECTION_CLIP_DIRECTORY
```

The actual native untextured torus geometry rotates/translates at two
rational shutter taps per frame. Independent broad-phase bounded explicit
triangle intersection verifies both direct and reflected sample coverage
on the authored horizontal mirror, and every exterior original word is
checked before creating the display preview. The 16 native 320 × 180
FLOAT32 frames, source/picture hashes and actual reflection counters remain
separate from the silent 25 fps H.264 display-only preview; its decoded
RGB difference and distinct-frame count are also checked.

### Geometric heterogeneous participating media

The dedicated native `render_scene3d_registered_volume_sequence` command
renders an explicitly authored three-dimensional bounded density volume in
a verified photographic shot. It is **not** a screen fog filter, deep-image
postprocess, 2D smoke sprite or an inferred weather/depth model.

Example additional controls (the usual explicit scene, animation, camera
registration, reviewed source manifest and exact rational exposure apply):

```json
{
  "volume": {
    "bounds_min": [-0.9, -0.7, 2.1],
    "bounds_max": [0.8, 0.7, 3.8],
    "dimensions": [2, 2, 2],
    "density": [0.1, 0.4, 0.7, 0.0, 0.3, 0.9, 0.2, 0.5],
    "extinction_per_density_unit": [0.52, 0.91, 0.24],
    "scattering_albedo_rgb": [0.62, 0.48, 0.75],
    "emission_per_density_unit": [0.035, 0.013, 0.023],
    "phase_g": 0.32,
    "quadrature_samples": 8
  },
  "options": {
    "receiver": {
      "center": [0, 0, 6],
      "normal": [0, 0, -1],
      "u_axis": [1, 0, 0],
      "half_size": [5, 4]
    },
    "pixel_grid": 2,
    "photo_terminal_contract": "visible_frozen_radiance_terminal",
    "real_holdout_nodes": [0]
  }
}
```

The world-axis volume is a dense editable *piecewise constant* density
grid, x fastest, then y, then z. Dimensions are 1..32 per axis, complete
finite density values 0..64, RGB extinction per density unit 0..1e4,
scattering albedo 0..1, emission per density unit 0..1e6 and
Henyey–Greenstein phase g in [-0.9,0.9]. The physical coefficients are
stated in the scene's world-length units. The camera must remain outside
the medium with the AABB strictly beyond its near plane and camera-facing
side of the finite photo terminal. Actual occupied camera paths require
a known finite terminal behind the complete medium segment. Optional
opaque authored static real mesh holdouts can truncate the volume before
the terminal and cast real geometric shadows. Other ordinary rigid
untextured native CGI can also truncate the volume, cast actual visibility
shadows and receive transmittance-attenuated GGX direct lighting through
the same volume. Actual camera pose is frozen at the reviewed frame
center; native glass/reflective/cutout/transparent occluders, textures,
arbitrary moving media grids and multiple scattering are not admitted by
this first strict profile. No unoccluded ambient fill is introduced.

A normalized world ray crosses the AABB and voxel planes in three merged
sorted event streams, not arbitrary fixed steps. Each occupied interval
of physical length (d) in a density (rho) has exact Beer–Lambert
optical depth `tau = rho * extinction * d` per channel. Exact ties
advance every crossed axis; parallel boundary rays follow half-open voxel
ownership. Transmittance along camera and finite actual light segments is
the product of these exact cell transmittances. Cell emission is integrated
analytically over its attenuation, including the zero-extinction limit.

Single scattering uses normalized HG phase, with cosine between direction
toward the emitter and camera direction into the scene. Every actual
quadrature sample has actual geometric opaque visibility and exact
heterogeneous volume extinction to the actual bounded directional, point,
area or reviewed spherical source ray endpoint. No surface cosine is
applied to the participating phase function. To avoid numerical
underflow and fake fixed-step glow, each channel's quadrature uses the
optical transmittance quantile:

```
loss = -expm1(-tau)
s = -d * log1p(-u * loss) / tau
cell_scatter = albedo * loss * integral_0^1(source(s(u))) du
```

Use 2, 4, 8 or 16 fixed Gauss-Legendre nodes/weights; the transform
integrates a constant source exactly even at opaque extinction. This is a
finite deterministic single-scattering quadrature, not an unverified
general numerical error certificate. Light-path extinction and
emission are exact under the discrete voxel model; heterogeneous
scattering/occlusion convergence is explicitly measured against an
independent higher-order integral. There is no inferred multiple
scattering, indirect light, volumetric caustic or arbitrary VDB/fluids
simulation claim.

Each actual sample outputs

```
Q = transmission_to_terminal * terminal_RGB
    + integrated_volume_emission + integrated_single_scatter
```

The terminal is either actual opaque native CGI shaded through the same
volume, or known frozen photographed radiance (P). Existing photo
surface illumination is NOT reconstructed or altered by a guessed
illumination receiver. The supplied real proxy geometry can block light
into the volume; the finite photo radiance terminal itself does not
become a synthetic light emitter or hidden occlusion geometry. Outside
medium/virtual CGI influence the exact original FLOAT32 words remain
unchanged, including signed zero and HDR source codes. Actual camera
subsamples, shutter, CG occlusion and medium are resolved jointly before
one final FLOAT32 cast.

The renderer pre-counts actual full occupied camera-grid intersections
on the frozen spatial lattice BEFORE original EXR payload or HDR decode,
then charges conservative worst-case actual camera/light geometry
queries, per-channel optical quadrature points and per-ray grid work,
with a shared native traversal budget and fail-closed transactional
staging. Output is an ordinary opaque finished scene-linear verified EXR
sequence, with exact original frame clock, source hashes, complete
editable grid and actual resource/optical receipts in provenance.

Reproduction with NumPy, Pillow, FFmpeg and official OpenEXR SDK:

```sh
python tools/validation/scene_registered_volume_reference.py --exe /path/to/kimo-mcp --out NEW_SDK_DIRECTORY
python tools/validation/scene_registered_volume_stock.py --exe /path/to/kimo-mcp --stock /path/to/clean-rgb16.mkv --out NEW_STOCK_DIRECTORY
```

Independent reference enumerates world grid planes and classifies segment
midpoints, rather than using native DDA. It tests analytic front/back
homogeneous single scattering, exact heterogeneous absorption/emission,
zero-density identity, genuine geometric shadow and finite light
attenuation, and actual virtual surface shading inside the medium. A
higher-order independent integration measures bounded-scope convergence.
The real-stock example uses reviewed CC0 footage, explicit authored density
puffs and geometric real/virtual blockers. It does not infer photographed
weather, surface depth or radiometric lighting.

**Actual W36 six-lane native candidate:** `bcc15d1a99e8`, executable
SHA256 `d31f9b8914bd79dedf150b5b659f130726c4b8298e2ea311aa2e098a934f8fb5`.
Official OpenEXR SDK 3.5.5 independent witnesses passed (including ten
refusals with unchanged original/occupied destination); mixed native
geometry/volume RGB maximum absolute error `5.96e-8` with 365 exact
occupied intervals and 12 virtual primary hits. The actual finite point
light witness differs by up to `0.3339148` from the deliberately incorrect
infinite-segment oracle. Mean heterogeneous single-scatter discrepancies
against independent order-64 quadrature at orders 2/4/8/16 were
`1.273e-4`, `9.993e-5`, `4.267e-5`, `2.670e-5`; discontinuous geometric
visibility means this is empirical convergence, not a guaranteed per-ray
error bound. Three real-stock native pictures matched the independent
optical witnesses within `2.98e-8`, preserved 2,665 original pixels per
frame, and replayed all 43,200 timeline FLOAT32 words exactly. The separate
native authored sculpture/volume study preserved 21,307 independently
established exterior original pixels bit-for-bit, traced 101,528 blocked
scattering rays, and replayed all 129,600 timeline words exactly. The
[actual native stock visual study](assets/native-heterogeneous-volume-stock-w36.png)
and [measured SDK/stock proof receipt](assets/native-heterogeneous-volume-w36-evidence.json)
record the precise artifact and scope. No hidden photographic weather,
multiple scattering, or production-platform parity is asserted.

## Native texture-driven geometric displacement

`render_scene3d_registered_displacement_sequence` extends actual native
geometry before the shared registered-shutter BVH and photographic shadow
receiver. This is not the layer displacement effect, bump mapping, a shading
normal approximation, or a projected warp. Each reviewed scalar data map is
an ordinary absolute SHA256/byte-pinned opaque TIFF (RGB or RGBA with all RGB
channels equal and A=1, integer or float in [0,1]); its explicit data domain
is `{"kind":"data"}` and UV transform must be identity. No transfer function
or color conversion is applied. Source coordinates are explicit rigid indexed
native open UV charts with unique positions and consistent oriented edges,
per-vertex unit normals, nondegenerate unit-domain UVs and one connected
manifold fan at each vertex. Duplicate positions, ambiguous seams, UV folds,
closed charts and bowties are refused rather than silently welded. Global UV
overlap and global embedded mesh self-intersections are not certified.

Each binding selects a unique instantiated source, reviewed map, integer
subdivisions 1/2/4/8/16, signed object-space amplitude and midlevel in [0,1].
Use `{"kind":"constant","unit":[0,0,-1]}` for an explicit unit vector or
`{"kind":"authored_vertex_normals"}` to interpolate and normalize the
authored continuous vertex-normal direction. On the finite barycentric
lattice the raw scalar is clamped bilinear level-zero at texel centers.
Position = base position + unit direction × amplitude × (scalar − midlevel).
Original vertices and every rational edge lattice coordinate are computed once,
in canonical source-index order, regardless of incident face winding.
Interior vertices are unique to the face. This produces N² actual triangles
per original triangle without cracks along admitted shared edges. Degenerate,
folded, lost-at-native-precision or incompatible smooth-frame cells refuse.
Area-weighted smooth normals and UV derivative tangents are recomputed from
the actual rounded native triangle positions, with orientation and tangent
handedness checked. All-neutral sampled displacement preserves the entire
original stream including its original triangulation, normals and tangents.

The resulting finite native stream is shared by all rigid instance transforms
and every actual camera, light and shutter sample. Native depth ordering,
silhouettes, self-occlusion and finite/directional shadow rays use these
triangles. Original plate words outside CG/shadow influence remain unchanged.
Bounds admit unique and instanced source geometry, actual whole-shot
triangle samples, raw texture fetch work and dicing memory before map
decoding; actual traversal and output resource bounds remain the shared
ordinary registered renderer bounds. Source map snapshots are individually
SHA-verified and originals reverified before atomic publication, just like
the existing reviewed texture workflow. Editable provenance retains the
original source chart, bindings, exact reviewed map identity and canonical
FLOAT32/uint32 diced stream hash rather than substituting a baked editable
source. The first strict profile allows native untextured opaque
primitive/stream geometry and rigid animation, but not skin/morph,
simultaneous material maps, optical sheet/volume/reflector or inferred
photographic geometry. Uniform finite tessellation has no adaptive
pixel-error or universal smooth-limit guarantee.

Independent recreation and actual licensed stock study:

```sh
python tools/validation/scene_registered_displacement_reference.py --exe /path/to/kimo-mcp --out NEW_SDK_DIRECTORY
python tools/validation/scene_registered_displacement_stock.py --exe /path/to/kimo-mcp --stock /path/to/clean-rgb16.mkv --out NEW_STOCK_DIRECTORY
```

The regular rectangular-grid oracle independently reconstructs exact raw
map heights, actual rounded geometry and area-weighted normals/tangents,
then submits them as ordinary explicit native triangles. It separately
casts all independent camera and shadow rays against the geometry,
checks a receiver depth-crossing adversary, and contrasts the actual
geometry with an intentionally wrong normal-only reconstruction. Neutral
and authored-normal direction controls, original photo identity, native
timeline replay, same-stat map substitution, resource and seam refusals are
tested. The stock artwork uses explicitly authored relief texture and
native material/light/receiver geometry; no recovered ocean depth is
claimed.

**Actual W37 six-lane native candidate:** `b08da3a87071`, executable
SHA256 `6af0832ec9dd74814bdac40ea9397870bdd2b230ba2ff1f08326dd76e757a500`.
Official OpenEXR SDK 3.5.5 verified actual independent tessellation against
the full native output; separately ordered integer chart reconstruction
and numerical face-frame reduction matched the complete diced ABI SHA256
for every position, normal, UV, tangent, handedness and triangle index.
Two source pictures (7,680 FLOAT32 words), two actual moving geometry
shutter pictures (all 7,680 words), and the neutral control (7,680
words) matched their independent explicit-stream or original-stream
controls exactly. The displacement changed 180 silhouette and 54 visible
receiver shadow samples, actual common-ray depth by up to 0.566035 world
units, and crossed the nearer explicit receiver in 478 actual raised
samples versus zero undisplaced samples. The deliberately incorrect
normal-only substitute differed by up to 0.355981 linear RGB. Eleven typed
refusals included same-size/same-mtime stale map, ambiguous seam,
incompatible transport, and a targeted unique scalar validation +
interpolation work budget (324 interpolation reads + 35 unique texels,
disallowed under 340); occupied destination and original source remained
unchanged.

Three real CC0 stock pictures independently matched all 44,160 rendered
FLOAT32 words and complete timeline replay exactly, and preserved 2,659
exterior original pixels per picture. The separate authored gold relief
study generated 1,089 unique vertices and 2,048 triangles, exact ABI hash
`89e536229aa9ec05614d800d3044ded4c91490a19160924c0bc114d39b1bc7dd`,
matched all 176,960 rendered FLOAT32 words and timeline words exactly,
changed 247 silhouette and 197 receiver-shadow subsamples, and preserved
35,735 exterior original pixels bit-for-bit. It actually validated 6,305
unique scalar-map texels and performed 4,356 mapped texel fetches. The
[actual native stock panel](assets/native-geometric-displacement-stock-w37.png)
and [measured independent SDK/stock receipt](assets/native-geometric-displacement-w37-evidence.json)
provide the exact artifact identification and scope, not a general
subdivision/renderer parity benchmark.

## Interactive finite geometric mesh-emitter light

`render_scene3d_registered_mesh_light_sequence` renders actual authored
virtual emissive geometry into a verified registered photographic shot.
Its first bounded profile is explicitly additive: the source photograph is
already illuminated, and its captured baseline is preserved. The caller
declares an authored finite planar Lambertian receiver, RGB reflectance
in [0,1] in the working scene-linear basis and the exact contract
`additive_virtual_mesh_only_preserve_original_baseline`. Each one-sided
instantiated native mesh emitter has explicit RGB radiance and 1/2/4/8/16/32
equal-area centroid subdivisions per transformed actual triangle. This is
not a point proxy, glow filter, inferred photograph illumination, or general
inverse-rendering solver. Nonnegative scene-linear opaque input is required.

The known photograph response is

```
P_new = P_original + reflectance_RGB/pi * E_visible_virtual_mesh
E = sum(Le * actual_triangle_area / n² * cos_emitter * cos_receiver / distance²)
```

Each contributing finite segment starts at the actual analytic receiver
intersection and resolves actual opaque geometry visibility, excluding
only the destination triangle. Geometry beyond the finite emitter sample
does not block it; other triangles of the same emitter or mesh may.
The same exact transformed emitter samples light ordinary virtual material
GGX via the native mesh direct-light kernel and its robust source-triangle
self-skip and finite target exclusion. A camera-visible front face emits
its authored radiance; its non-emitting backside is **black opaque** rather
than a hole to hidden photography. Ordinary one-sided opaque CG backs also
terminate black; explicit double-sided ordinary materials shade both sides. Authored static double-sided real
holdout nodes preserve original photographed pixels, win primary depth
ties, and block actual mesh/CG light. The initial profile is rigid native
primitives/indexed streams, no textures, transparent or recursive optical
transport, multiple bounces or arbitrary photographic material recovery.

Explicit ordinary authored directional, point, sun and area direct
lights may illuminate virtual CGI as explicitly authored CGI-only sources (the
analytic photo plane does not become their reconstructed real silhouette),
but they do not reilluminate, shadow,
subtract energy from or multiply the original photograph. No legacy
shadow ratio is applied: this is a known additional virtual illumination
component, not a claim that the captured real baseline is measured or
reconstructed. Zero emission, zero reflectance and unaffected original
photo channels are bit-preserving. All instantiated native triangles (emitter, ordinary and real holdout)
must lie strictly on the camera-facing side of the known plane at every
actual shutter tap, so a straight virtual mesh-to-CG light path cannot
pass through an unmodeled opaque photograph receiver. Actual finite emitter near-field gaps are refused when
closer than one full integration-cell diameter; increase subdivisions or
separate geometry. No universal continuous quadrature error bound is
claimed. Actual sample/ray, emitter/source topology, geometry/temporal
memory and shared BVH traversal budgets are explicit and fail closed.
Actual registered Brown-Conrady inverse or pinhole camera pose is frozen
at the photographed record center; ordinary virtual node and baseline
direct-light animation and finite emitter geometry are sampled at the
exact rational shutter taps before joint FLOAT32 resolve and atomic
verified EXR publication.

```sh
python tools/validation/scene_registered_mesh_light_reference.py --exe /path/to/kimo-mcp --out NEW_SDK_DIRECTORY
python tools/validation/scene_registered_mesh_light_stock.py --exe /path/to/kimo-mcp --stock /path/to/clean-rgb16.mkv --out NEW_STOCK_DIRECTORY
```

The independent SDK reference integrates actual projected continuous
rectangular area, verifies finite irradiance convergence and the wrong
point-source approximation, tests real blocked and beyond-endpoint
segments, exact photo baseline/zero controls, ordinary native GGX and
visible emission versus opaque black backside, independently reconstructs
every controlled photograph pixel and actual geometric ray count, and
exercises actual moving emitters at exact shutter taps and strict
transactional refusals. The art study uses real licensed aerial stock
and an explicitly authored finite plane/diffuse reflectance with actual
native emissive sculpture and light spill. It does not infer real ocean
reflectance or measured lighting.

**Actual W38 six-lane native candidate:** `ecd1674e2f37`, executable
SHA256 `c93ff830a693d3d6395454b41bdc9bb0e06690bcea8aa1642767e074fe724bf4`.
Official OpenEXR SDK 3.5.5 independent continuous rectangular irradiance
integration matched the actual finite mesh-light addition within
`6.76758e-6` relative at 32 subdivisions; the deliberately wrong point
surrogate differed by `0.00676511`. Relative errors at 2/4/8/16/32 were
`1.17106e-3`, `2.92509e-4`, `7.28668e-5`, `2.10243e-5`,
`6.76758e-6`, measured convergence for this admitted geometry rather
than a global error certificate. All 128 actual finite light connections
were blocked in the between-emitter witness; independently proved geometry
beyond the endpoint changed zero words. The deliberately incorrect infinite
ray differs by 0.01900577 linear RGB. Native full mixed real-holdout/visible
emission/black opaque backs/ordinary GGX and actual moving shutter witnesses
matched the independent full raster within 2.98023e-8; mixed output replayed
all 7,680 timeline words exactly. Thirteen typed refusals included actual
near-field under-resolution, crossing/behind-receiver geometry, unknown
baseline, invalid reflectance/emission, stale same-stat original bytes and
resource bounds; previous destination remained unchanged.

Three real CC0 stock pictures matched the independent full raster within
1.49012e-8, preserved 1,895 exterior original pixels per picture, and
replayed all 36,288 timeline FLOAT32 words exactly. A separate native
authored observable artwork used 336 actual transformed emissive triangles
with native area 3.758084590193968 versus independent area
3.758084590193966. It traced 3,351,833 actual photograph receiver light
rays, 364,154 blocked; 18,762 independently established photo-only pixels
received appreciable added light, 10,756 conservatively established
exterior pixels remained bit-identical, and all 130,560 timeline words
were exactly replayed. The 19 deterministic nonplanar torus/sphere
physical photo-only witnesses independently reconstructed the actual mesh
source areas, 3,080 positive finite connections and 373 blocked
connections with zero RGB error at those pixels. All 32,640 raster pixels
were checked for exact unchanged word accounting. The explicitly authored
wide finite receiver footprint places three borders outside the raster
and one near the horizon for a cleaner art study; it is not measured
ocean geometry or inferred captured reflectance. Actual native traversal
work 163,428,728 was below the original admitted 200M cap.

The [actual native stock panel](assets/native-interactive-mesh-light-stock-w38.png)
and [measured independent SDK/stock receipt](assets/native-interactive-mesh-light-w38-evidence.json)
contain artifact hashes and exact reproducibility scope. No measured
photographic lighting recovery, arbitrary indirect transport or vendor
parity is asserted.

## W39: deterministic physically explicit cloth in registered geometry

`simulate_scene3d_cloth_cache` and
`render_scene3d_registered_cloth_sequence` admit one explicitly authored
coherent open indexed untextured cloth mesh. The simulation lives in the
source's local space, with static proper unit rigid instance placement.
Rest triangle area times positive surface mass density supplies lumped
vertex mass. Semi-implicit predicted positions use gravity, exponential
velocity damping and actual deformed triangle pressure from relative wind:
`F=0.5 rho Cd A (n·(wind-v)) |n·(wind-v)| n`, distributed equally
among the triangle vertices. Explicitly authored exact integer tick pin
tracks move their vertices with infinite mass and piecewise linear positions.
Sequential deterministic XPBD edge-length and signed rest-dihedral
constraints reset multipliers each time step and iterate in canonical
edge order. The signed angle is derived from adjacent oriented triangles,
and its 12 derivatives are computed by differentiating the actual angle,
not by a bend spring approximation. Compliance is scaled by the exact
discrete time step squared. The cache reports actual constraint counts,
residuals, contact projections, mass and work.

An optional explicit frictionless inelastic axis halfspace projects free
vertices after each constraint iteration. Its offset plus thickness must
be exactly representable in FLOAT32. The entire planar-faced cloth lies
in that halfspace when all vertices do; actual rounded native vertices
are also checked. This is not a cloth-body, self-collision, tearing or
arbitrary material simulation. It does not claim a continuum-error bound.

Exact physical time is defined by the verified rational plate frame rate
and the explicit steps per frame. Every requested native geometric shutter
midpoint must lie on an admitted integer simulation tick; no hidden
nearest-frame approximation or interpolated pose. Chronological simulation
occurs before photograph decoding; unique requested poses form an immutable
cache, and per-tap actual FLOAT32 native geometry (including recalculated
smooth normals and tangents) enters the same registered 3D BVH and beauty,
occlusion, and receiver integrator as ordinary geometry. The underlying
real photo is frozen and untouched outside actual virtual influences.
The engine admits only bounded topology, clock, tick, constraint,
cache-storage and geometric traversal costs. Unsupported seams,
nonmanifold or degenerate geometry, impossible pins and unsupported
cloth placement animation are refused. No inference of real photo depth,
weather, fabric or lighting is performed.

The independent reference driver
`tools/validation/scene_registered_cloth_reference.py` analytically
differentiates the signed hinge (native implementation instead uses
forward-mode dual differentiation), checks an independent full-tick XPBD
solver, discrete freefall and physical time refinement, every native
rounded stream normal and tangent, and actual calibrated independent
explicit geometry at fractional NTSC shutter taps. Actual native full
raster, independent camera and receiver intersection counts, exact
exterior photo preservation, timeline replay and transactional refusals are
checked. The real licensed stock driver
`tools/validation/scene_registered_cloth_stock.py` exercises the same
independent complete geometry comparison on an actual three-frame plate
and a separate authored flag artwork/control with changed real virtual
silhouette, receiver shadow and bounded plane contact.

**Actual W39 six-lane native candidate:** `85446459b462`, executable
SHA256 `1ab2c6c88c0768a0e5a35050e6cc2d97dfc154f99217ac428681d73b8497b063`.
Official OpenEXR SDK 3.5.5 independently reopened the native registered
frames. On 37 successive full simulation ticks, all 2,220 actual rounded
position words were bit-identical to the independent analytic-gradient
XPBD simulation (maximum unrounded position error 2.56739e-16;
velocity 4.26326e-14). Actual rounded smooth normal error was zero and
tangent error 2.09957e-19. Independent analytic hinge gradient matched
central differences within 1.37207e-10. Both solvers agreed on all 482
plane projections, exact halfspace, 180 pin updates, 43 unique stretch
edges, 29 hinges and total rest mass 1.225. The actual discrete freefall
matched its analytic position within 4.11477e-15; measured continuous
position errors halved under 4, 8 and 16 steps per frame. No global
continuum convergence guarantee is inferred.

Actual fractional 24000/1001 geometric shutter midpoint ticks
6/10, 14/18, 22/26 matched independently simulated explicit native
meshes over every source pixel within 2.98023e-8; actual native center
samples had zero numerical difference. All independent geometric camera
and receiver shadow counts agreed, and both outputs replayed all 11,520
timeline FLOAT32 words exactly. Ten typed transactional refusals,
including unaligned clocks, invalid mass and pin/plane constraints,
unsupported self-collision, ambiguous topology, non-rigid placement and
tick resources, left prior output unchanged.

Three actual licensed CC0 stock frames matched independent full-raster
posed meshes within 2.98023e-8, preserved 3,310 / 3,341 / 3,337
outside-original pixels, used six distinct actual native tap stream
hashes, and replayed all 44,160 timeline words exactly. The separate
authored 80-triangle six-pin physical fabric art matched all 130,560
FLOAT32 raster words and all timeline words exactly. It independently
changed 750 silhouette and 623 receiver-shadow samples versus the rest
mesh, caused 3,281 appreciable pixel differences, and preserved 30,252
exterior original pixels bit-identically. Both independent and native
simulations agreed on 1,038 plane projections with zero minimum gap,
all 324 rounded positions exactly, and zero rounded normal/tangent
error. Maximum unrounded position error was 5.55112e-16. This actual
artwork uses authored wind, cloth, camera and finite photograph
receiver, not measured weather or recovered ocean geometry.

The [actual native stock panel](assets/native-cloth-stock-w39.png) and
[measured independent SDK/stock receipt](assets/native-cloth-w39-evidence.json)
contain artifact hashes and exact reproducibility scope. Neither
self-collision, garment-body contact, continuum cloth accuracy nor
competitive software parity is asserted.

## W40: actual native tapered cubic curve strand geometry

`generate_scene3d_curve_sweeps` returns reusable native FLOAT32 indexed
streams and exact stream ABI hashes. `render_scene3d_registered_curve_sequence`
appends the explicit `curve_sources` and `curve_nodes` to the ordinary
untextured opaque native scene; curve node source indices are relative to
the curve source array, material indices refer to the scene, and animation
node indices are the ordinary node count plus the appended node index.
Existing rigid translation/rotation rails and exact registered shutter
midpoints apply to the actual generated meshes. The generated surface is
not a screen-space line, ribbon card, blur or glow.

Each open strand specifies 2–33 cubic Hermite knots with explicit shared
position/tangent and positive radius/radius-tangent derivatives, 2–32
uniform intervals per segment, 8–32 radial sides and a nonparallel initial
seam reference. Radius controls of every cubic must all be positive and
bounded. At each interval the exact restricted quadratic center derivative
Bernstein controls must occupy a forward 30-degree cone with positive
minimum projection `m`; their second derivative controls bound `M`.
The local sufficient regularity check is `rmax M / m² <= 0.5`, bounding
radius times centerline curvature for an ideal continuously transported
local tube, not a global self-intersection or finite tessellation error
certificate. Actual discrete minimal-rotation frames follow the analytic
sample tangents. Circular ring vertices are cast once into FLOAT32.
Side U is normalized sampled centerline chord length and V is the angle;
the seam end vertex is copied exactly except for V=1. Both planar end
caps duplicate the actual rim positions, have separate hard frames and
fan centers. Actual rounded side facets' area-weighted normals and UV
differential tangents merge the two known seam charts by index only.
The engine rejects collapsed rounded geometry/UVs, incorrect outward
winding/handedness or finite shading-frame disagreement. No inference or
spatial welding of unknown vertices occurs. Closed loops and ambiguous
cusps, radius, seam, placement and geometry parameters are refused.

Checked exact ring, vertex, triangle, source and instance counts precede
generation; aggregate native topology, diagnostic JSON response and
existing whole-shot per-tap source/clone/traversal work gates apply before
photograph payload decoding. Native opaque GGX, depth/nearest BVH
visibility, real geometry shadow connections and whole-shutter resolve
are shared with ordinary registered native geometry. The original plate
is immutable, frozen per reviewed frame, and outside actual influences
retains exact original words. The editable provenance preserves original
cubic knots and nodes, not a misleading baked replacement descriptor.

This profile supports modeled opaque hair/filament/wire/cable forms.
It does not claim hair-specific transmission, anisotropic/multiple fiber
scattering, grooming or simulation, closed-loop holonomy, global
intersection-free geometry, or inferred captured depth/lighting.
The independent SDK driver `tools/validation/scene_registered_curve_reference.py`
uses cubic Bernstein evaluation and quaternion frame transport instead of
native Hermite/Rodrigues, validates explicit finite mesh topology and
frames/caps/seams, compares analytic tapered polygon frustum volume and caps
under 8/16/32-sided refinement, verifies actual independently generated
native full raster and geometric rays at fractional shutter taps, and
proves a fully off-camera strand casts newly inserted real geometric
receiver shadows. Sixteen distinct interior nearest native raw BVH depth
and barycentric witnesses are compared to separate direct linear-system
intersections of the independently authored cubic triangle stream. The licensed stock driver
`tools/validation/scene_registered_curve_stock.py` verifies the same native
geometry on three real photographs and a separately authored nine-strand
opaque filament sculpture.

**Actual W40 six-lane native candidate:** `4be3f55eb6d4`, executable
SHA256 `b975b2c346661f3f22439c4c19679e248af983324fbf3d4bee8b7bb1445a83ee`.
Official OpenEXR SDK 3.5.5 independently reopened all registered outputs.
The 8/16/32-sided straight tapered polygon frusta matched all 4,956
actual geometry ABI words from independent Bernstein/quaternion streams;
analytic polygon cap/volume maximum error 7.16195e-9. Independent
continuous frustum volume differences fell from 0.02283499 to
0.00584246 and 0.00146909 as radial sides doubled. The nonplanar
three-knot tapered curve matched all 2,964 actual FLOAT32 position,
normal, UV and tangent words exactly; 17 rings, 247 vertices, 408
triangles and independent welded-by-known-index topology Euler 2.
The native local radius-curvature bound was 0.100409, maximum sampled
tangent turn 7.89661 degrees. Sixteen distinct nearest actual native
triangle BVH hits and three misses matched independent direct
linear-system intersections, with maximum depth error 7.99361e-15
and barycentric error 2.27596e-14.

Three actual calibrated fractional NTSC moving registered frames matched
all 16,128 full-raster and timeline FLOAT32 words bit-identically to
independently authored explicit native meshes. Each frame independently
established 44 newly inserted receiver shadow samples from a wholly
off-camera strand. All foreground/receiver geometric counts agreed;
thirteen typed transactional refusals and previous destination
invariance passed.

Three real licensed CC0 moving photographs matched all 44,160 actual
full-raster and timeline words exactly, preserved 3,571/3,572/3,575
exterior original pixels, and each independently verified 34 newly
inserted off-camera geometric shadow samples. The separate physically
2x2-supersampled nine-strand filament sculpture generated 1,485 actual
vertices and 2,340 native triangles; all 17,820 geometry ABI words
matched the independent cubic/quaternion streams exactly. All 130,560
native output and timeline words were bit-identical. Of 130,560 actual
camera subsamples, independent geometry established 15,246 foreground
hits and 2,189 blocked receiver samples; 326 actual foreground shadow
rays were blocked. There were 28,031 unchanged exterior original
pixels and 4,609 appreciably changed pixels; actual BVH traversal work
4,088,250. This is explicit authored opaque finite geometric strand
artwork, not inferred ocean geometry, hair-specific light transport or
an unproven comparative software claim.

The [actual native stock panel](assets/native-curve-stock-w40.png) and
[measured SDK/stock receipt](assets/native-curve-w40-evidence.json)
contain hashes and exact reproducibility scope.

## W41: reciprocal finite-area multi-bounce diffuse global illumination

`solve_scene3d_diffuse_radiosity` and
`render_scene3d_registered_radiosity_sequence` admit a bounded static
native triangle scene. Every instantiated native material explicitly
declares one-sided opaque pure Lambertian reflectance RGB in [0,0.95]
and nonnegative emitted scene-linear radiance; its ordinary descriptor
must have matching albedo, metallic zero, roughness one and no textures.
There is no silently omitted GGX, direct analytic/ambient light,
environment, transmission, recursive specular or unknown photographed
light role. All native world triangles, including black opaque backs and
blockers, participate in actual finite BVH visibility. A visible front
returns its solved radiance; a nearest back is black opaque, never a
hole to farther geometry.

Each constant-radiance patch is an actual transformed finite native
triangle with represented area `A_i`, geometric normal and a fixed equal
area n² interior centroid lattice. Positive mutually facing connection
terms are
`G_ij=∑(w_i w_j cos_i cos_j V)/(π distance²)`, where the real finite
segment visibility excludes only its two actual endpoint triangles.
The same represented scalar is stored identically in both matrix entries;
the exact represented discrete form factor is `F_ij=G_ij/A_i`.
Conservative actual face plane/AABB separation refuses unresolved
near-field positive pairs before integration, and every represented row
sum has a directed-rounding upper bound at most one, with no clipping
or renormalization. This is a piecewise-constant finite patch/quadrature
approximation, not a continuous surface integration error certificate.

Deterministic nonnegative Jacobi solves
`L_i = E_i + rho_i/A_i ∑ G_ij L_j`. The engine computes a conservative
contraction upper bound `q<1`. Directed outward rounding encloses the
exact represented-equation residual, including actual F64 arithmetic.
The a-posteriori infinity-norm error bound is
`||E+rho/A G L-L||∞/(1-q)`; an unmet explicit tolerance refuses rather
than publishing a questionable solution. Emitted/escaped/absorbed flux
and interval energy accounting use the same reciprocal exchange and
represented areas. The certificate concerns this exact represented
discrete equation, not geometric quadrature, continuous transport or
the eventual FLOAT32 display/rounding.

The static native solution is built once before photographic payload
decoding and reused over canonical reviewed frames; authored camera
rails may move only at each photograph's verified center clock. One
exact shutter sample is admitted for static geometry/emission. The
finite known photo plane is an additive-only receiver with explicit
reflectance `rho_photo`: original captured `P` plus actual newly
inserted diffuse patch irradiance times `rho_photo/π`. The photo never
becomes an unknown light emitter or bounce source, no existing captured
illumination is subtracted, and actual opaque triangle and photo depth
visibility are resolved at each spatial subsample. Every actual triangle
must lie strictly in front of the authored plane and outside a
conservative finite receiver cell gap. Unaffected original channels
retain exact words. The receiver reports propagated represented-discrete
solution error, not continuous or captured-light accuracy.

Source/instance counts, exact finite pair lattice, matrix memory,
iteration terms, actual native per-ray traversal and whole-shot
photo candidate/evaluation/ray costs are admitted or refused before
publication. Invalid materials, near field, nonconservative rows,
unmet convergence and unsupported animation/optical transport are
strict refusals. The canonical reviewed EXR originals are verified
again before atomic package publication.

The independent driver
`tools/validation/scene_registered_radiosity_reference.py` compares
actual native geometric finite exchange to separate ray-plane and
barycentric calculations, high-order continuous Gauss-Legendre area
integration on a separated two-patch witness, analytical two-patch
solutions, and exact rational Gaussian elimination of the actual
represented reciprocal matrix/area/reflectance. It checks independently
the rigorous residual, contraction and energy enclosures, an actual
three-patch second-bounce target extinguished by a nearer opaque blocker
but unchanged by geometry beyond the finite endpoint, and a visibly
black opaque emitting backside. Full native registered raster and
source/timeline are independently compared. The real licensed stock
driver `tools/validation/scene_registered_radiosity_stock.py` compares
actual native moving photographs, emission-only and multibounce controls,
and a separately authored two-color emitter/neutral diamond sculpture.
The central receiver's first reflection is exactly zero; only actual
geometric higher-order bounce paths illuminate it.

**Actual W41 six-lane native candidate:** `f37522c54aa0`, executable
SHA256 `3b84326787e7f4a15b91685dd8d5e9cacb6c39cc559862457d21289a577cca78`.
Official OpenEXR SDK 3.5.5 independently reopened the actual registered
frames. The two separated finite patch reference used 2/4/8/16
subdivisions; native represented exchange differed from independent
finite quadrature by at most 4.78784e-16. Differences from independent
high-order continuous exchange were 6.32496e-4, 1.53701e-4,
3.81619e-5 and 9.52420e-6 respectively. This is measured geometric
quadrature convergence for that fixture, not a universal continuous
transport bound. Exact rational solution errors were 2.10275e-11,
1.84990e-11, 1.79295e-11 and 1.77907e-11, all within their native
outward-rounding a-posteriori contraction certificates.

The actual three-patch target first reflected radiance was exactly
zero RGB; higher bounces yielded [0.0021068422, 0.0003469771,
0.0000743478]. A nearer black opaque blocker cut 287 finite connections
and extinguished the target completely; beyond-endpoint geometry left
the actual solve bit-identical. The actual registered solve's exact
rational error 5.93145e-11 was within the 6.34393e-11 certified bound.
All 11,520 calibrated actual full-raster and timeline FLOAT32 words
matched the independent reference exactly; each frame independently
counted 995 additive-lit photo samples, 4,805 blocked finite photo
connections and 630 exact exterior original pixels. Actual nearest
emitting backs produced 253 black opaque camera samples with no
false holes. Fourteen typed transactional refusals and previous
destination invariance passed.

Three actual licensed CC0 photographs matched the independent full raster
within 1.86265e-9 (44,158 of 44,160 FLOAT32 words exact). All 44,160
native timeline words matched bit-for-bit; each preserved 2,506
exterior original pixels, with 947 new photo-lit samples and 4,512 blocked
finite connections. The emission-only native control had zero photo
addition. The separate actual authored 10-patch 2x2-supersampled
transport witness matched 130,559/130,560 independent full-raster words,
maximum 3.72529e-9, and all 130,560 timeline words exactly. It produced
130,560 actual primary samples and 1,404,800 independently verified
finite photo connections, of which 472,688 were blocked; 21,950
photo receiver samples were lit. The explicit neutral diamond had
exactly zero first reflection but converged positive red/blue radiance
on both finite facets. There were 5,552 photo-only pixels newly lit,
9,638 substantially changed pixels and 23,002 exact exterior
original pixels. Its exact rational solution error 4.45266e-11 met the
4.88590e-11 certificate after eight actual diffuse iterations;
certified energy balance residual upper at most 5.04727e-10 and
propagated represented-discrete photo addition error upper 1.67902e-12.
Actual traversal work was 13,758,887 for the artwork frame.

The [actual native physical transport panel](assets/native-radiosity-stock-w41.png)
and [measured independent SDK/stock receipt](assets/native-radiosity-w41-evidence.json)
contain artifact hashes and exact reproducibility scope. The visible
finite authored photographic receiver footprint is not recovered real
geometry; no unknown captured illumination, full path tracing, artistic
quality comparison or continuous GI error guarantee is asserted.

## W42: actual one-bounce isotropic rough metallic reflections

`inspect_scene3d_glossy_quadrature` exposes the actual deterministic
visible-GGX-normal (VNDF) sample directions, unconditional accepted and
below-hemisphere labels, individual weights, and measured directional
single-scatter albedo. `render_scene3d_registered_glossy_sequence`
renders true reflected native geometry at the same exact rational frame
and authored geometry/light shutter samples as the original registered
ray workflow. Explicit selected one-sided opaque metallic=1 materials
have F0=albedo RGB, isotropic roughness 0.12–1, and the actual finite
geometric normal, not an inferred normal/texture footprint. All scene
material roles are one-sided untextured opaque. Other ordinary virtual
surfaces may receive existing actual analytic finite and directional
direct GGX lighting, and explicit emission termination material has
black base/metallic zero/roughness one and declared radiance. The
constant virtual escape is explicit and is not separately added as
primary direct environment or camera background.

For each unconditional equal-probability 16/64/256/1024 disk stratum,
stretch the actual view by alpha=roughness², sample its visible projected
normal disk and unstretch the microfacet normal. The reflected direction
is the actual reflection about that visible microfacet. A below-geometric
hemisphere direction contributes zero, never conditioned or
renormalized. Visible-normal reflection PDF transforms as
`p(l)=D(h)G1(v)/(4 NoV)`. The specular BRDF/cosine/PDF weight cancels the
NDF, giving `F_Schlick G2_height_correlated/G1(v)`. The implementation
rationalizes the nonnegative Smith difference to evaluate a denominator
at least its numerator, so each actual represented RGB sample weight is
within [0,1] without post-hoc energy clipping. It is the ordinary
single-scatter isotropic model, not anisotropic brushing or multiple
microfacet scattering; no continuous quadrature error is certified.

Each admitted actual reflected ray searches the native opaque nearest
BVH, excluding only the originating triangle and using the existing
outward contact origin. An opaque backside is a black termination,
never a hole. Front explicit emission returns its authored radiance,
ordinary secondary geometry returns actual direct GGX from the
reflected view with finite/directional shadow visibility, and misses
return only the explicitly known virtual escape. A secondary selected
glossy surface terminates at geometric-normal direct GGX; it does
not recursively sample reflections. Primary ordinary/selected direct
lighting is virtual-only and no mesh-emitter double count or hidden
ambient appears. The finite authored photograph plane is a primary
terminal only, not an unknown reflected photographed source;
unaffected original channels retain exact original words. All actual
virtual triangles must lie in front of that terminal. The profile
does not guess existing captured reflections, photo lighting or
geometry. Exact geometric shutter and spatial resolve, source/instance
clone and candidate/ray bounds, actual native traversal and canonical
immutable reviewed EXR publication are enforced.

The independent driver `tools/validation/scene_registered_glossy_reference.py`
uses raw BRDF and explicit outgoing VNDF PDF rather than the native
cancelled Smith ratio, dense outgoing-solid-angle integration and the
analytic white roughness-one normal-incidence integral 1−ln2. It checks
actual complete reflection ray/primary geometry against plane/Gram
barycentric intersections, true off-camera emission, reflected direct-lit
ordinary geometry with actual shadow blockers, black backside blocking
and its removal, and direct-only secondary glossy termination.
Full independently generated native stock raster/timeline/provenance
checks and strict refusals complete the proof. The licensed
`tools/validation/scene_registered_glossy_stock.py` uses the same actual
moving photographic frames and an authored same-geometry roughness
sweep; corresponding native black-emitter controls hold actual geometry,
occlusion and known escape fixed while measuring spread and peak of
reflected emission. No picture blur, screen-space reflection or
competitive software superiority is asserted.

### Stationary heterogeneous multiple-scattering medium

`solve_scene3d_multiscatter_volume` solves repeated isotropic RGB scattering
and authored volumetric emission in one finite world-axis Cartesian volume.
Complete x-fast density and per-cell emission arrays, explicit extinction and
albedo (at most .85) and six known incoming boundary-face radiances are required.
The latter are ordered -X,+X,-Y,+Y,-Z,+Z; they are not guessed from a photograph.
Choose 8, 24 or 48 positive cube-symmetric equal-probability discrete ordinates.
The first-order finite-volume upwind profile is a discrete approximation, not a
claimed bound on continuous angular or spatial transport accuracy.

For each cell, ordinate and channel, the actual equation is
`(E+sum(F)) I = Q + S J + sum(F I_up)`, where E, S and Q are represented
extinction, scattering and emission times volume, F is the represented
normal-direction cosine times common transverse face area, and J is the exact
rational equal angular average. Adjacent cells use the same represented
F; internal flux cancels exactly. The sweep is positive. The outward-rounded
maximum S/E bounds the angular fixed-point contraction; re-evaluating every
iterate with outward arithmetic certifies its actual represented residual
and discrete mean error (residual/(1-q)). No radiance, energy or residual is
clipped to meet a threshold. Energy enclosures include normalized-solid-angle
known incoming flux, volume emission, absorption and outgoing flux for the
exact represented solution. Zero scattering is a direct transport case.
Unresolved, nonfinite and excessive allocations/updates fail before output.

`render_scene3d_registered_multiscatter_volume_sequence` uses that stationary
solution to reconstruct actual calibrated unit world camera rays with stable
piecewise-constant Beer-Lambert extinction, emission and in-scattering.
The known frozen original opaque photograph is a camera terminal only:
`P*T + integrated emission + integrated scattering`. It never illuminates
the simulated medium; no previously hidden photographic depth is fabricated.
Only frame-center camera animation, one shutter sample and 1/2/4 spatial grid
are admitted. The complete medium must be in front of the authored finite
photo terminal and beyond the camera near plane; every occupied sampled
ray must have corresponding finite terminal support. No embedded opaque
surfaces, reflective boundaries, anisotropy, temporal volume deformation,
coupled surface-volume transport or global continuum error claim. Unaffected
photograph words remain bit-identical; original source and reopened lossless
scene-linear FLOAT32 output are transactionally verified.

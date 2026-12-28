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

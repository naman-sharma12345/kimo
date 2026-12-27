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

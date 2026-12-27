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

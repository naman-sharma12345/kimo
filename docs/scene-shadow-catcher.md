# Native planar shadow catcher for matched footage

`render_scene3d_shadow_catcher` is a CPU scene-linear lighting-transfer pass for a **known, finite planar receiver**. It uses the same scene descriptor, indexed compiled source geometry and f32 baked world transform as the existing native CPU 3D renderer, including placed rigid, skinned and morphed geometry. The receiver itself is invisible: it does not replace the original plate with a virtual material or tone-map shadows. All supplied scene nodes are **opaque, two-sided shadow casters**, including out-of-view casters. This is a shot-compositing tool, not a camera solver.

## Operation

- `scene`: native descriptor with camera v2, source geometry, node placements and scalar untextured materials, directional and/or point lights. The receiver is **not** a scene node. Omit a ground mesh you intend to use only as the catcher.
- `options.receiver`: world `center`, outward-facing `normal`, perpendicular `u_axis`, positive `half_size: [u,v]` in scene units. The second axis is normal × u; the rectangle is visible only from its designated side, clipped by the native camera near plane. Camera pixel rays use the actual focal-length/sensor-height and pan/tilt/roll convention. No lens distortion, off-axis aperture or tracked plate inference.
- `options.ambient_irradiance`: explicit RGB unoccluded diffuse irradiance in the same linear RGB basis as all light colors and the plate. It is *not* inferred from the photograph. This deliberately models the still-present surrounding illumination when direct light is blocked.
- `options.suns` optional list: each `{"light":0,"angular_radius_deg":0.27,"samples":128}` overrides exactly one directional light. Angular **radius** (not diameter) 1e-6..45 degrees, deterministic 8/32/128 angular rays; radius 0 can be stated with 1 sample. Otherwise directional lights are hard parallel rays. Point lights are hard finite segments, with the native min-distance inverse-square model. A blocker beyond the point emitter cannot cast a shadow through it.
- `options.pixel_grid`: 1, 2 (default), or 4 fixed centered samples per pixel axis. Output averages **sample transfer** with exact identity outside the receiver. For subpixel detail in the actual footage, the rigorously matched high-resolution plate and catcher should be resolved together upstream.
- `width`, `height`: same exact canvas as the registered plate. `gamut_id`, `reference_white_nits` explicitly declare working RGB and white metadata, not an automatic color conversion. `path`: new .exr file, staged then atomically published without replacing an old file.

For a diffuse surface with unknown but fixed local albedo, the multiplicative RGB transfer in its declared RGB basis is

\[
T_c=\frac{E_{ambient,c}+\sum_{\text{visible rays}} E_{ray,c}}
{E_{ambient,c}+\sum_{\text{all rays}} E_{ray,c}}
\]

where a directional ray contributes weighted nonnegative cosine × authored directional irradiance; a point contributes intensity × cosine / max(distance,minDistance)². A zero denominator is neutral one. Visible and total energy are accumulated independently, retaining very dim ambient even in an otherwise fully shadowed region. T is dimensionless; **do not color-transform the multipliers** as if they were a photograph. All-lit/outside exactly 1, all shadowed with no ambient exactly 0. A directional finite sun is a uniform angular-radiance disk over a spherical cone; deterministic equal-solid-angle annular samples have exact axial mean, and weights (2/(1+\cos\theta)/N) normalize projected central irradiance to the authored hard-directional value. A receiver farther from an occluder has a wider penumbra by geometry, not blurred shadow-map texels. Finite quadrature creates discrete approximations (more angular samples improve it); this is not a path tracer or universal area-light shading system.

Raw transfer output is full-frame lossless FLOAT RGBA EXR with A=1, dimensionless RGB in the declared basis and explicitly **no** chromaticities tag or display transform. Apply it componentwise to a registered scene-linear RGB plate. Alpha is not multiplied. Alternatively add:

```json
"plate": {
  "path": "undistorted-registered-linear-plate.exr",
  "camera_registered": true,
  "alpha_mode": "associated"
}
```

Use `straight` or `associated` to match the plate's actual raw RGBA storage. Exact Kimo `kimoAlphaMode` metadata (or recognized older native Kimo beauty/shadow layer comments) must agree with the caller; a contradiction refuses before pixel decode/output. Unmarked plates remain explicitly caller-declared. This does not change arbitrary named EXR channel extraction. Unknown timing/projection metadata still requires explicit normalization. The input must be one full-frame F32 lossless EXR part with exactly the four RGBA channels with exact matching dimensions, origin zero, square pixels, centered projection, no unsupported embedded camera matrices/view/warp metadata and matching declared color tags (if provided). The caller asserts actual camera registration: matching dimensions alone do not prove it, and the pass does not dewarp, track, infer the pose, infer lighting or change resolution. No unpremultiply or reassociate conversion is performed: multiplying raw associated RGB commutes with alpha and preserves zero-alpha emission. Plate alpha and unchanged RGB bits, signed RGB and HDR values are retained. Output matching plate has caller-declared color metadata and preserved alpha mode in its layer comments/result.

For a finished opaque scene-linear picture using shared camera samples, an explicit planar receiver holdout, and actual CG foreground/shadow visibility, use [sample-correlated CG-on-plate composition](scene-registered-composite.md). Foreground beauty, reflections, light spill, indirect light/GI, diffuse and specular material reconstruction, real foreground holdouts, visible non-planar ground and contact compositing through transparency are **not** merged by this independent pass. For an actual shot, apply this to the matched real plate, and composite CG beauty and separately registered real holdouts with a compatible linear compositor. Do not assume the catcher solves the CG-vs-plate depth layer, or apply it to tone-mapped plate values. No GPU, animation sequence orchestration, or timeline persistence is claimed.

## Bounds and acceptance

No external texture/opacity or material graph is silently discarded: texture slots on referenced caster materials reject, as do embedded glTF sources (extract explicitly opaque native streams first). Known primitive, stream and skin aggregate counts are checked before generation/instantiation; contours retain native meshing limits. Bounds are 4096 per output axis, session max pixels, 48 million planned sample/light rays (also session max samples), 200 million actual BVH node/triangle traversal operations, 500,000 aggregate caster vertices and 250,000 triangles after native compilation. Native scene compiler and session memory/cancellation limits also apply. Shadow rays query an immutable median split BVH with closed segment, two-sided sheared ray-space edge tests; no per-ray allocations, direction jitter, 1e-15 determinant rejection, constant-world bias, PCF or fake self-shadow. A geometry surface exactly at the receiver contact is a closed caster boundary; omit the receiver itself from the node list. Errors do not publish incomplete output.

The regression fixture `crates/kimo-core/tests/scene_shadow_catcher.rs` checks hard shadow projection and a mirrored transform, finite sun penumbra against independent projected-disk chord integration, wider penumbrae at two blocker distances, finite point segments, inverse-square RGB/ambient strength (including tiny ambient), rectangle antialias and near clipping, deterministic output, actual FLOAT EXR data/plate channel round trips preserving association and signed/HDR/alpha bits, and failure/no-clobber cases. The internal geometry/camera tests check shared-edge, two-sided exact-axial segments at eighteen orders of world scale and rotation reprojection. This is a bounded physically defined matte tool; no claim of general studio lighting parity.

## Explicit finite rectangular area lights

The optional `options.area_lights` profile is shared with matching native scene-linear beauty: actual rectangular emitting area, one-sided source cosine, inverse-square sample segments, and the receiver cosine are integrated independently. This is a **pinhole** plane transfer profile, not an inferred defocused receiver or post blur. See [native rectangular area emitters](scene-area-lights.md) for exact units, bounded near-field/work limits and independent projected-rectangle oracle.

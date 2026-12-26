# Geometric holdouts for live-action compositing

Add proxy geometry to the **same** native Scene3D clip as the visible CG.
An object with `holdout:true` writes the nearest camera-space depth but no
colour or coverage. CG in front remains visible; CG at the same depth or
farther away disappears behind the real object it represents. The footage
below the Scene3D clip supplies the actual visible surface.

```json
{
  "look": "studio",
  "ssaa": 2,
  "ao": 0,
  "dof": 0,
  "objects": [
    {
      "kind": "box",
      "size": [120, 220, 20],
      "pos": [0, 0, 100],
      "holdout": true
    },
    {
      "kind": "sphere",
      "size": 95,
      "pos": [60, 0, 150],
      "color": "#4ce1df",
      "rough": 0.3,
      "metal": 0.6
    }
  ]
}
```

Use this as `add_scene3d.config`; layer a real plate underneath and position
the project camera with `set_camera` or timeline `set_camera_keyframe`.
Proxy positions and dimensions are scene units (pixels at world z=0 in
the default centered camera), not metres. Save and reopen the native
project. `kind:"mesh"` uses explicit triangles with nine coordinates each;
a wall with a hole can be represented by triangles surrounding the hole
instead of painting a hole-shaped 2D matte. Supported primitives and
transforms are the existing Scene3D ones; keyframes use the existing
smoothstep interpolation and parent hierarchy.

## Guarantees and limits

- Depth is tested at each actual supersample, before RGBA resolve. Geometry
  spanning the near plane is clipped, not discarded, using the same
  projected triangles as visible CG. An equal f32 camera-depth tie
  belongs to the proxy. Depth-only geometry does not cast shadows or
  affect shadow-map bounds, does not receive painted lighting, and does
  not enter the scene framing-warning calculation.
- Holdouts must have `opacity:1` and `catcher:false`. Their material fields
  are ignored. New studio scenes containing a holdout default to
  `ao:0`; explicit nonzero AO or depth of field is rejected because the
  existing screen-space post process cannot respect occluded coverage.
  The basic look requires current render quality and cannot use a shadow
  catcher. Existing no-holdout scenes preserve their prior look/projection.
- Only finite, bounded, nondegenerate geometry and nonsingular transforms;
  mesh triangles cannot be degenerate, invalid/cyclic parent links and
  hierarchies deeper than eight links are rejected. Same-sign keyframed
  scale components avoid collapse during interpolation.
- Native shutter sampling re-poses the proxy and CG at each temporal
  sample. There is no rolling-shutter support. Color compositing and
  transparent CG use the existing renderer's semantics.
- This is a same-Scene3D-clip geometric occluder, not a project-global
  depth pass and not a material/shadow/reflection interpretation of the
  real object. It cannot occlude independent Scene3D, particle, 2.5D, graph
  or video layers. Lens distortion and principal-point calibration must
  match the native centered pinhole camera separately; photo matching is
  not automatic. No ray-traced reflections/refractions or surface
  reconstruction are added.
- A holdout-bearing .kimo save uses minimum reader schema 3, even with
  identity disabled and including persisted undo/checkpoint snapshots;
  old schema-2 `load_project` rejects these saves. Ordinary projects still
  save as v2. A project deliberately reserialized through raw
  `serde` or third-party tools that strip the schema header is not a safe
  interchange file. Use a schema-3-capable Kimo for project/template
  transfers; older non-loader APIs may ignore unsupported fields.
- SSAA memory uses the existing depth + premultiplied colour buffers,
  not an additional per-pixel holdout allocation. The renderer preflights
  existing workspace including geometry, shadow maps and motion samples.

Run focused no-media checks:

```sh
cargo test -p kimo-core --test scene3d_holdout -- --test-threads=1
```

The suite compares native coverage against an independent ray/box slab
oracle at SSAA 1, 2 and 4; tests a real geometric mesh aperture, near-plane
intersection, translated and rotated camera, transparent foreground,
material/shadow independence, parent and shutter behavior, invalid
transactional edit/load/history and native save/autosave compatibility.

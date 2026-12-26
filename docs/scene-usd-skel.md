# Animated native skeleton handoff (UsdSkel)

`export_scene3d_skel_usda` publishes an editable OpenUSD skeletal scene, using the same physical units, named scene hierarchy, camera, scalar material and directional-light conventions as [static scene USDA](scene-usda.md). It is not a baked vertex sequence: the stage contains actual `SkelRoot`, `Skeleton`, `SkelAnimation`, bind/rest transforms, mesh bindings, joint indices and normalized weights. The studio can pose the rig in a USD-aware DCC without having Kimo installed. No native USD SDK dependency is required to create the USDA; Pixar SDK is an optional acceptance-test dependency.

Use the Kimo [editable native skin descriptor](skin-rig.md) and the same `ids`, dimensions, physical scene scale, stage units, camera far plane and output path required by `export_scene3d_usda`. Add this explicit timing object, for example:

```json
{
  "animation": {
    "start_time": 0.125,
    "end_time": 1.875,
    "time_codes_per_second": 23.976023976023978,
    "start_time_code": 1001
  }
}
```

Seconds are Kimo joint-track times; USD time code = start_time_code + (seconds − start_time) × time_codes_per_second. The stage contains keys at both interval boundaries and the union of the source's original interior joint-key times, **including non-frame-aligned keys**. Near a 180° rotation, a native-sampled interior guard key preserves the intended shortest arc against USD `quatf` rounding; a collapsed guard time is refused. Local translations interpolate linearly; rotations interpolate shortest-arc unit quaternions. Defaults are the pose at the start of the interval. Node placement, directional light settings and the camera are static at the supplied descriptor values; use the separate animated camera handoff when appropriate. A source shared by several placed nodes has one authored bind mesh and rig definition. Placed skel roots are distinct composed references so their skeleton relationships and material overrides resolve in the correct namespace (not falsely declared native instanceable skeletal data).

Supported scope:
* Native indexed skin sources with 1–8 named influences per vertex, both `classicLinear` and `dualQuaternion` USD methods. Skeleton joint names are deterministic parent-first path tokens using source IDs, independent of joint array order. Bind world and rest local matrices, points, joint translations, orientations and camera use the same proper Y-up basis conversion and explicit physical stage scale as static export. Fixed-width weight arrays zero-pad absent influences, matching Kimo's strongest-first deterministic influence ordering.
* All joint-local bind, current pose and key scales must be **exactly one**. This deliberate restriction avoids dropping affine deformation or quantizing authored scales to half. Use the explicit static bake for native scaled rigs. Source node placement can still be affine, including nonuniform scale and reflection.
* Numeric float32 USD points, weights and animation translation/rotation channels preserve the declared data within target precision; skeleton bind/rest matrices are double. Bind normals and UVs/tangents are authored. Pixar SDK dual-quaternion normals and Kimo's sampled norms are tested; mixed linear-blend normals may differ by renderer because Kimo uses inverse transpose of the blended linear map while consumers may blend transported normal vectors instead. At an exactly or nearly 180° relative skin-palette rotation, a dual-quaternion multi-influence blend can be hemisphere-ambiguous between implementations or under float quantization; validate such a shot in its destination DCC. The authored local animation arc remains guarded. Custom tangent primvars are not a claim of automatic animated tangent-space transport in every DCC.
* Primitive/indexed stream sources alongside skeletons, scalar PreviewSurface materials, normalized zero-angle directional lights, centered camera/RenderSettings, stable node hierarchy. Known unsupported texture slots, point lights, procedural SDF/glTF sources, nonunit joint scales and invalid weights/hierarchies are refused before publication. No skinning shader import, shape correctives/blendshapes, skeletal simulations, constraints, IK authoring, native timeline skin persistence or generic UsdSkel reader. No studio-render equivalence claim.
* 256 joints, source influence/key limits and 64 joint hierarchy levels for interchange; explicit time interval, finite distinct timecodes, 1M joint-time samples per source and bounded total text estimate (128 MiB) plus the session memory/sample budget. Static export refuses live skeletons instead of masquerading bind geometry as a posed asset. Publication refuses overwrite and does not mutate the project or descriptor.

### Reproduced acceptance

`cargo test --locked -p kimo-core --test scene_skel_usda` checks the registered export, static/live distinction, typed malformed input, and no-clobber output. To include independent SDK readback, set `KIMO_OPENUSD_PYTHON` to a Python interpreter with `usd-core` installed. The integration fixture uses separate rig sources with DQ and linear blend, intentionally child-first joint array order, independent off-frame local key times, three placed skeletons (two sharing authored data), affine hierarchy, mirrored placement, and distinct material/sidedness. Pixar SDK computes every skinned point at seven times, including off-key, and independently transports DQ normals. Native Kimo CPU sampling/deformation provides the position/normal oracle; world placement and source membership are checked after referencing the whole stage under a new shot root and after saving/reopening a USDC crate. An actual USD animation override on one placed skeleton moves its endpoint while the other reference preserves its original motion. The exporter transports authored rig data; it does not certify every arbitrary interpolated pose as a collision-free or nondegenerate Kimo render.

Measured with Pixar OpenUSD 26.11: maximum source-space stage coordinate error 1.23e-6, world-space error 1.43e-6 stage units, DQ unit-normal error 8.61e-8, across the fixture's 3 rigs and 7 times. These results qualify the narrow interop fixture, not arbitrary USD features or cross-renderer beauty quality.

References: [UsdSkel introduction](https://openusd.org/release/api/_usd_skel__intro.html), [skeleton query](https://openusd.org/release/api/class_usd_skel_skeleton_query.html), [skinning query](https://openusd.org/release/api/class_usd_skel_skinning_query.html).

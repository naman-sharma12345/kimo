# Baked, fixed-topology animated USD point cache

`export_scene3d_point_cache_usda` publishes **standard time-varying USD Mesh geometry** from native Kimo skin and morph descriptors. This is the interchange path when a destination DCC wants *deformed geometry rather than rig controls*, including affine linear-blend joint scales that the deliberately rigid [`export_scene3d_skel_usda`](scene-usd-skel.md) editable skeleton profile refuses. Native Rust evaluates the same local joints, sparse morphs, weights, positions, normals and tangents as Kimo's own renderer. No Pixar SDK, Python, network, plugin or GPU is required to generate the file.

Use the native `scene`, stable `ids`, physical scales, dimensions, camera far plane and new `.usda` destination described in [static scene USDA](scene-usda.md). At least one source must be an actual native `skin` descriptor; optional ordinary primitive/stream sources remain static. Add explicit cache timing, e.g.:

```json
{
  "point_cache": {
    "times": [0.125, 0.166708333333, 0.208416666667, 0.25],
    "time_codes_per_second": 23.976023976023978,
    "start_time_code": 1001
  }
}
```

Time code = `start_time_code + (source_seconds - times[0]) * time_codes_per_second`. Requested times are strictly increasing, finite and within 0–1e6 seconds; distinct source times must remain distinct stage time codes. Up to 128 requested times per export, with a 0.001–480 rate, ±1e8 time codes and the same 128 MiB estimated authoring budget plus all session sample/memory limits. Repeated source vertex, triangle, influence, joint/key and sparse morph record workload is bounded across all cached sources (not only the written point arrays). Plan separate shot/segment exports for longer caches. The returned metadata includes source times, exact USD time codes, unique vertex/triangle counts and cached vertex-time sample count. Nothing is published until every source at every requested time is valid; no overwrite or project mutation.

## Data semantics

* One named mesh per deformed source retains the original indexed triangles, split vertices and UVs. The mesh default is the first evaluated pose; `points.timeSamples`, `normals.timeSamples`, `primvars:kimo:tangent.timeSamples` and `extent.timeSamples` carry each requested sample. Normals use vertex interpolation; the custom tangent primvar retains numeric tangent direction and handedness, not an implied standard tangent shader hookup. Stage units and handedness use exactly the static USD Y-up physical basis. Every deformed triangle is checked for stage-float32 precision collapse, even late in the cache. Each sampled extent is derived from its **authored float32 positions**, not the bind mesh or skeleton bounds.
* Source aliases remain ordinary USD instances: all geometrically shared placements reference the same animated topology/data, while independent named node transforms, parent hierarchy and materials are preserved. Affine placements and mirrored transforms remain explicit. The selected camera, directional lights and scalar PreviewSurface materials are static. Scene-level node/light/camera animation tracks, point lights and texture networks are not accepted by this bounded profile.
* Cache geometry faithfully represents requested sample instants within destination float32 precision. Between samples an ordinary USD stage defaults to linear interpolation of the sampled value arrays (a DCC can choose its own held/linear policy); this is **not** the original continuous quaternion skin/morph interpolation. Increase sample cadence to capture fast motion. Linear interpolation of normals/tangents may require re-normalization/orthogonalization by the destination renderer. The endpoint min/max extents bound linear point interpolation mathematically, up to floating-point rounding. No velocity or acceleration samples, motion-blur shutter contract, adaptive sampling, Alembic, topology-changing simulation or general USD cache importer is implied.
* This is intentionally a *bake*. Skin and morph control structures are not written into this point cache. Preserve the original editable Kimo descriptor or the supported live UsdSkel export alongside it for rigging edits. The strict static return bridge refuses time-sampled artifacts rather than silently flattening them to a default pose.

## Acceptance

`cargo test --locked -p kimo-core --test scene_skel_usda` exercises the registered cache export, no-clobber destination, invalid/duplicate/collapsed timing and late native morph degeneracy refusal. With `KIMO_OPENUSD_PYTHON` set to a Python interpreter with Pixar `usd-core`, the independent SDK opens the actual file and verifies standard per-sample attributes, exact point extents, shared instance prototypes, materials, fixed topology/UVs, local normals/tangents, world-transformed vertex positions, bounds between samples, and reference relocation and USDC save/reopen. The fixture includes a DQ skin, an affine LBS skin that the live skeleton exporter rejects, timed morphs, independent placements including a mirrored affine, and a static cube. Pixar OpenUSD 26.11 measured the eight-sample fixture at 5.47e-7 maximum local point error and 1.17e-6 maximum world point error (stage units), with exact normal/tangent vectors at samples. It does not establish third-party renderer beauty equivalence or arbitrary animated cache format parity.

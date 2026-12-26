# Baked, fixed-topology animated USD point cache

`export_scene3d_point_cache_usda` publishes **standard time-varying USD Mesh geometry** from native Kimo skin and morph descriptors. This is the interchange path when a destination DCC wants *deformed geometry rather than rig controls*, including affine linear-blend joint scales that the deliberately rigid [`export_scene3d_skel_usda`](scene-usd-skel.md) editable skeleton profile refuses. Native Rust evaluates the same local joints, sparse morphs, weights, positions, normals and tangents as Kimo's own renderer. No Pixar SDK, Python, network, plugin or GPU is required to generate the file.

Use the native `scene`, stable `ids`, physical scales, dimensions, camera far plane and new `.usda` destination described in [static scene USDA](scene-usda.md). At least one source must be an actual native `skin` descriptor, or supply actual `scene_animation` tracks for an ordinary primitive/stream shot. Ordinary meshes/primitive shapes retain fixed source geometry. Add explicit cache timing, e.g.:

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
* Source aliases remain ordinary USD instances: all geometrically shared placements reference the same animated topology/data, while independent named node transforms, parent hierarchy and materials are preserved. Affine placements and mirrored transforms remain explicit. The selected camera, directional lights and node placements are static unless the optional native shot context animation is supplied (below). Scalar PreviewSurface materials remain static; point lights and texture networks are not accepted by this bounded profile.
* Cache geometry faithfully represents requested sample instants within destination float32 precision. Between samples an ordinary USD stage defaults to linear interpolation of the sampled value arrays (a DCC can choose its own held/linear policy); this is **not** the original continuous quaternion skin/morph interpolation. Increase sample cadence to capture fast motion. Linear interpolation of normals/tangents may require re-normalization/orthogonalization by the destination renderer. The endpoint min/max extents bound linear point interpolation mathematically, up to floating-point rounding. No velocity or acceleration samples, motion-blur shutter contract, adaptive sampling, Alembic, topology-changing simulation or general USD cache importer is implied.
* This is intentionally a *bake*. Skin and morph control structures are not written into this point cache. Preserve the original editable Kimo descriptor or the supported live UsdSkel export alongside it for rigging edits. The strict static return bridge refuses time-sampled artifacts rather than silently flattening them to a default pose.

## Complete timed native shot context

Add `scene_animation` alongside the same `point_cache` times to carry the exact **native sampled** node TRS, centered camera and directional light tracks into the DCC shot. It is the same `Animation` descriptor consumed by `sample_scene3d_animation`/`render_scene3d_sequence`, not another transform convention. For example:

```json
{
  "scene_animation": {
    "nodes": [{"node": 0,
      "translation": {"times": [0, 2], "values": [[0, 0, 3], [1, 0, 4]]},
      "rotation": {"times": [0, 2], "values": [[1, 0, 0, 0], [0.92387953, 0, 0, 0.38268343]]},
      "scale": {"times": [0, 2], "values": [[1, 1, 1], [1.2, 0.8, 1]]}}],
    "camera": {"eye": {"times": [0, 2], "values": [[2, 0, -7], [2.4, -0.6, -7.5]]},
               "pan": {"times": [0, 2], "values": [-5, 7]}},
    "lights": [{"light": 0,
      "travel_direction": {"times": [0, 2], "values": [[0.3, 0.25, 1], [-0.4, 0.7, 0.3]]},
      "radiance": {"times": [0, 2], "values": [[3, 2, 1], [0.8, 2.5, 4]]}}]
  }
}
```

* Native animated node TRS **replaces** the descriptor's absolute node world matrix, with identity defaults for omitted translation/rotation/scale tracks (not additive). The optional `ids.parents` hierarchy is an interchange hierarchy, not a new native animation parent graph. We derive local matrices from every resolved native world pose, including for an unanimated child under a moving parent: the child gets compensating local samples so its native world placement remains fixed. Authored samples may include reflected or nonuniformly scaled placements when nonsingular. Named geometry references remain shared.
* The centered camera samples native eye, pan, tilt and roll; sensor dimensions, focal length, near/far and render resolution stay fixed in physical units. Directional lights sample native travel direction and RGB radiance; `inputs:color * inputs:intensity` recovers radiance with normalized zero-angle Lux lights. Point-light tracks, lens-parameter animation, texture/material animation and arbitrary camera models are outside this profile.
* Each context transform, camera pose and light channel is written at the explicit requested source times on the same stage clock as cached geometry; default values are the **first sampled shot pose**. Native rendering and export use one shared context sampler without cloning rig geometry to get context fields. Native geometry cache may be omitted entirely for shots with actual context tracks and ordinary static mesh sources (`cache_sources:0` reports that distinction). Up to 65,536 total context keys, 4,096 per track, 64 node/light tracks and existing combined workload/text/memory limits. Invalid sampled singular transforms, zero light direction, unsupported modes or unrepresentable values refuse the entire publication. Static and editable live-rig exports explicitly reject this separate sampled context object.
* Exactness is at exported sample times, not arbitrary DCC between-sample interpolation: linear USD matrix interpolation is not native quaternion TRS or a rigid camera model between keys, and separately interpolated light color/intensity is not necessarily the original radiance curve. For frame-precise shots request each editorial/shutter-relevant sample; no continuous motion, physical blur or live constraint graph is implied.

## Acceptance

`cargo test --locked -p kimo-core --test scene_skel_usda` exercises the registered cache export, no-clobber destination, invalid/duplicate/collapsed timing and late native morph degeneracy refusal. With `KIMO_OPENUSD_PYTHON` set to a Python interpreter with Pixar `usd-core`, the independent SDK opens the actual file and verifies standard per-sample attributes, exact point extents, shared instance prototypes, materials, fixed topology/UVs, local normals/tangents, world-transformed vertex positions, bounds between samples, and reference relocation and USDC save/reopen. The fixture includes a DQ skin, an affine LBS skin that the live skeleton exporter rejects, timed morphs, independent placements including a mirrored affine, and a static cube. Pixar OpenUSD 26.11 measured the eight-sample fixture at 5.47e-7 maximum local point error and 1.17e-6 maximum world point error (stage units), with exact normal/tangent vectors at samples. Timed shot acceptance adds real native before/after rendered frames and SDK world-matrix/point, centered-camera projection, light radiance/direction, static-child compensation, reference relocation and USDC checks, plus sampled singular/zero-light refusal and ordinary-static-geometry-only export. The independently run lightweight native context + actual Pixar stage proof over five times measured maximum matrix coefficient error 1.78e-15, camera projection coordinate error 3.07e-6, and light radiance/direction error 4.84e-8. Two real Kimo CPU frames using the native animated shot descriptor covered 27,357 and 24,394 pixels at 480×270 and differ in exact output bytes. The full registered command SDK fixture is part of the integration gate. Interchange correctness does not establish third-party renderer beauty equivalence or arbitrary animated cache format parity.

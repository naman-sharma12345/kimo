# Foreign standard OpenUSD static lookdev into native Kimo

This is a separate, opt-in **foreign scene import** profile. It does not
require an asset to have been exported by Kimo. The existing [Kimo-specific
static USD return path](scene-usda.md) and [timed USD point
cache](scene-usd-cache.md) remain separate, unchanged workflows. Foreign
materials, mesh corner attributes, placements, camera and the bounded light
profile become an ordinary editable Kimo `Scene` descriptor, not a rendered
image or a collection of baked raster layers.

The bridge `tools/foreign_scene_usd_to_kimo.py` uses the official Pixar
OpenUSD Python SDK (`usd-core`). Install it in a separate trusted Python
environment if desired; native Kimo does not require it to edit, render, or
re-export the converted descriptor. No SDK code/binaries are vendored, no
mandatory native dependency is added. The bridge emits JSON to stdout only;
it never writes a source, creates the re-export target, contacts an asset
server, starts a renderer, or changes an open project.

Review the exact local USDA and SHA-256 before running, then supply explicit
native units and the **already agreed scene-linear numeric color basis**:

```sh
python tools/foreign_scene_usd_to_kimo.py /absolute/source.usda \
  --sha256 <reviewed-lowercase-sha256> \
  --meters-per-scene-unit 0.025 \
  --target-path /absolute/reexport.usda \
  --gamut-id 0 --reference-white-nits 100 > imported.json
```

Use `imported.json`'s `export_args.scene` as the scene for
`render_scene3d_linear_beauty`, or the native registered CG/plate compositor.
For [animated registered shot output](scene-registered-composite.md), use
that scene with separately authored native animation rails and reviewed
plates. Honor `required_beauty_tags` when setting the render gamut/white.
`export_args` itself can be passed unchanged to `export_scene3d_usda` to
publish a new Kimo-profile USD stage; this is not byte-for-byte USD
roundtrip. IDs derived from full source prim paths are stable across value
edits. `provenance` carries source identities, per-mesh seams and actual
world matrices, material/light/camera paths, group world matrices and the
reviewed input hash.

## Accepted profile and exact meaning

* **Stage:** one reviewed UTF-8 USDA layer, concrete local `def` prims,
  explicit Y-up and metersPerUnit. Nested Xform, Scope and inert untyped
  namespace groups are allowed. Hierarchy transforms use the official SDK's
  evaluated world poses with native basis/unit conversion. Static node
  placements are flat editable world matrices, not a recreated DCC transform
  stack/constraint graph. Group poses remain in provenance, not invented mesh
  control nodes. Lexical full prim-path order defines the stable native
  draw order; no guarantee of the originating renderer's equal-depth tie
  behavior. Instances/composition arcs, reset transform stacks, singular
  transformations and skipped/malformed transform ops are refused.
* **Geometry:** ordinary right-handed indexed triangles, explicit
  `subdivisionScheme=none`, unit vertex or faceVarying normals, and optional
  standard `texCoord2f[] primvars:st` vertex/faceVarying values (including
  indexed values). Expand distinct corner normal/UV tuples without merging
  across source vertices or seams. Actual numeric UVs are preserved (no
  guessed texture-V flip). Meshes without UV have explicit zero placeholders.
  Each output tangent is an explicitly labeled deterministic orthonormal
  placeholder **only suitable for this scalar untextured profile**, not a
  recovered MikkTSpace or texture/normal-map tangent. Output is source-local
  FLOAT32 geometry with world matrices; native transforms apply the existing
  inverse-transpose normal and reflection-winding handling. Invalid
  cardinalities, orphan points, wrong winding convention, degenerate
  source/world triangles, extent inconsistency and native precision collapse
  refuse. Sidedness follows the mesh; conflicting sidedness using one shared
  material refuses rather than silently changing its identity.
* **Lookdev:** one directly bound standard universal `UsdPreviewSurface`
  per mesh, explicit numeric diffuseColor/metallic/roughness mapped to
  Kimo's scalar GGX material. Recognized optional opacity, emissive color,
  specular-workflow, IOR, occlusion, clearcoat, displacement and threshold
  inputs must be exactly neutral (default) values; otherwise refuse.
  No alternative render contexts, per-face subsets, inherited/collection
  bindings, textures or arbitrary shader graph. Exact numeric material
  transfer is not a claim that distinct renderers implement identical BRDFs.
* **Lights:** explicit normalized zero-angle `UsdLuxDistantLight`, native
  travel direction derived from local USD -Z through its rigid world pose.
  `color * intensity * 2^exposure` is the explicitly transferred numerical
  scene-linear radiance convention. This does **not** promise calibrated lux,
  renderer-exposure matching, arbitrary lights, shadow/collection/filter
  graphs, temperature, or automatic area-light conversion. Native supplemental
  lighting, HDRI or shadow receiver can be separately authored after import.
* **Camera/render:** exactly one rigid centered perspective Camera and one
  RenderSettings referencing it, explicit raster and square pixels; native
  focal length and aperture use physical metrics, preserving projection.
  No off-axis optics, animated samples, crop/overscan or depth-of-field
  interpretation. Since the native scene has no far clipping plane, any
  source/converted world geometry beyond the USD camera far distance refuses,
  including offscreen geometry; the explicit near plane transfers.
* **Color:** there is no automatic color-space inference or image
  conversion. Caller supplies the agreed native linear gamut identifier
  (0..7) and reference white (1..10000 nits). Explicit USD color-space or
  configuration metadata is forbidden in this numeric profile; unsupported
  material/light color semantics cannot silently cross the boundary.

## Fail-closed read and work limits

The importer admits an existing regular local file only, not a directory,
FIFO, final-component symlink/reparse point, USDC/USdz container or Windows
UNC remote path. It opens the source with a no-follow/nonblocking UNIX
regular-handle check or a Windows no-reparse file handle, snapshots a
reviewed exact byte count + SHA-256, and parses the **private in-memory text**
into an anonymous Sdf layer. Before a composed Usd stage exists it allows
only explicit concrete prim types, supported API metadata, local
connection/target paths and safe spec fields. No sublayers, references,
payloads, variants, inherits, specializes, asset-valued inputs, clips,
time-samples or unknown schema activation enter composition. Unrecognized
stage/property/pixel-affecting metadata is refused, not flattened. Source
identity and exact bytes are checked again before the JSON can be emitted.
A refused conversion never produces a usable partial descriptor.

32 MiB source, 32,768 Sdf specs, 1,024 prims, depth 32, 64 each
mesh/material/light, aggregate 100,000 points and 100,000 authored triangle
corners, 150,000 triangle ceiling (corner limit is usually tighter),
aggregate 300,000 source UV values, bounded native coordinate/transform/
light/raster values and 64 MiB JSON output. No arbitrary stage cache,
recursively composed scene, renderer/plugin execution or general DCC
format compatibility is implied. The UNIX and Windows read mechanisms
are separate; SDK/Linux checks do not substitute for executing Windows
SDK tests.

## Independent verification

```sh
# Official Pixar SDK must be importable in this Python.
python tools/validation/foreign_scene_usd_reference.py --out /new/sdk-proof
# Optional actual native beauty + re-export proof:
python tools/validation/foreign_scene_usd_reference.py \
  --exe /absolute/kimo-mcp --out /new/native-proof
# Extra native stock-plate proof using the reviewed licensed stock derivative:
python tools/validation/foreign_scene_usd_stock.py \
  --exe /absolute/kimo-mcp --stock /reviewed/clean-rgb16.mkv --out /new/stock-proof
```

The independent SDK fixture authors a genuinely standard foreign scene
with nontrivial camera, nested nonuniform/reflected transforms, indexed
faceVarying UV/normal seams, direct standard materials and lights. The
edited fixture changes standard USD shader values, geometry placement and
light intensity while retaining stable native IDs. Pixar 26.11 evaluated
both 12-corner fixtures and measured 2.88e-8 maximum world-position error
(native scene units), 1.67e-16 world-normal component error before native
FLOAT32 world transform, 2.85e-14 projected-pixel coordinate error, and
zero matrix and light numeric discrepancy. The SDK proof also exercises
27 refusal cases, including external composition/asset paths **before**
composition and same-stat late SHA changes. An optional native
`scene_usda` integration test (set `KIMO_OPENUSD_PYTHON`) validates the
converted descriptor through actual native compile, world transform,
projection, winding, CPU rendering and native static export. The W26 initial
native MCP proof also rendered the imported scene and the independently
SDK-world-baked reference to actual FLOAT32 EXR with all 14,400 alpha pixels
exact and maximum absolute RGBA discrepancy 1.20e-7. The foreign standard
material/pose/light revision changed 2,245 actual rendered pixels. The
official SDK reopened the native re-export and resolved two mesh instance
proxies, two materials and two lights.

The separate foreign stock fixture authors/imports 2,016 ordinary USD mesh
triangles, then changes its lookdev externally. Native proof runs the
actual registered CG/plate compositor over the known CC0
[aerial speedboat clip](https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm)
by bellergy. The scene camera and finite receiver are artist-authored
photo-projection calibration, **not** recovered photography geometry; the
plate is explicitly interpreted from display codes into chosen linear
Rec.709. The initial native stock proof changed 17,484 frame-pixels after
the external lookdev edits; 42,223 original stock RGBA pixels were preserved
exactly in the first render and 44,416 in the edited render. The native
geometry/receiver renderer traced 460,800 primary rays with 94,867 actual
blocked receiver-light paths across both outputs. The supplemental native
area key and diffuse ambient are explicitly authored after import. It
tests the handoff into native rendering, not Pixar/Hydra vs Kimo beauty
equivalence or a whole-studio replacement benchmark.

References: official [OpenUSD geometry](https://openusd.org/release/api/usd_geom_page_front.html),
[USD Preview Surface](https://openusd.org/release/spec_usdpreviewsurface.html),
[UsdLux](https://openusd.org/release/user_guides/schemas/usdLux/DistantLight.html).

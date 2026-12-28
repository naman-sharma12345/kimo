# Opaque native scene-linear material maps

The [native scene-linear beauty renderer](scene-linear-beauty.md) now accepts an optional `textures` array in its existing command `render_scene3d_linear_beauty`, with exact typed opaque source inputs. This is a textured extension of the physically defined CPU GGX path, not a display effect or a claim of general MaterialX/glTF shader parity. No new dependency: TIFF ingestion uses the existing native Rust `tiff` decoder; color conversion uses the existing managed RGB transfer/primaries; interpolation, filtering and tangent semantics are explicit.

## Descriptor

Scene materials retain the existing slots `base`, `metal_rough`, `occlusion`, `normal`. Every material slot's `image` references the index of a prepared texture entry. The other slot fields retain `wrap_s`/`wrap_t` (`repeat`, `mirror`, `clamp`), `linear: false` for nearest texel/nearest mip, or `true` for linear texel and trilinear mip filtering. UVs are the native indexed mesh's single UV set, top-left image convention. Example optional argument:

```json
"textures": [
  {
    "source": {"kind":"tiff","path":"albedo.tiff"},
    "domain":{"kind":"color","gamut_id":0,"transfer":"srgb"},
    "transform":{"offset":[0,0],"scale":[2,2],"rotation_deg":30}
  },
  {
    "source":{"kind":"tiff","path":"packed-orm.tiff"},
    "domain":{"kind":"data"}
  },
  {
    "source":{"kind":"tiff","path":"normal.tiff"},
    "domain":{"kind":"data"}
  }
]
```

Use base slot image 0; both metal_rough and occlusion may reference image 1 (G roughness, B metallic, R occlusion); normal references image 2. Alternatively `source:{"kind":"rgba8","width":1,"height":1,"rgba8":[204,128,255,255]}` provides exact inline normalized byte texels. The external image profile is a single top-left RGB/RGBA TIFF, chunky, unsigned 8/16-bit or floating 16/32-bit, supported lossless compression; not all TIFF variants. No implicit image EXIF orientation, ICC conversion, lossy JPEG decoder, PNG decoder, UDIM or embedded glTF paths. Extract PNG/other image materials to supported TIFF or native byte input upstream. TIFF color primaries/white tags, if supplied, must agree with the explicitly declared source gamut; reject ICC profile or nonlinear transfer-function table until normalized. Data maps reject chromaticity tags. All original alpha must be exactly one (RGB is implicitly opaque; RGBA TIFF alpha must be explicitly tagged), all normalized source samples finite in [0,1].

Color domain is exclusive to the base map; the caller declares source linear or sRGB transfer and primaries ID. Decode to linear and adapt/convert primaries to the command's working gamut_id **before** any filtering or mip creation. Out-of-range PBR reflectance after conversion rejects rather than silently converting clipped colors; 1e-8 endpoint floating roundoff is bounded only. Texture albedo multiplies the native scalar material albedo. All data maps remain raw linear numerical channels, never sRGB-decoded or color-space converted. Roughness factor uses G, clamps the resulting native lobe minimum to 0.001. Metallic factor uses B. Occlusion R mixes with one by material ao_strength and affects **only** explicit unoccluded diffuse ambient, not direct light or specular radiance.

## Filtering and normal semantics

Each texture entry owns its UV transform: `offset + R(rotation_deg) * diag(scale) * UV`. Color/data may use nonuniform, signed nonzero scale; explicit bounded values and transform overflow reject. Use distinct texture entries referencing the same source if different slots require distinct transforms. Offset/rotation/scale are static, not animation or procedural shader graphs.

Per hit, analytically differentiate the actual native camera ray/triangle plane intersection to get UV footprint per output sample, with fixed grid width accounted for. Use the larger transformed derivative axis in texels for deterministic isotropic mip LOD. This is a local derivative, not a second noisy nearby ray hit (which could land on another surface or chart). Choose the nearest mip for nearest mode, or bilinear/trilinear for linear. A nonfinite silhouette differential conservatively takes the coarsest level. Area-correct mip footprints handle non-power-of-two odd dimensions without dropping edge texels or biasing the global mean. Base texture mip math is scene-linear; packed data is averaged numerically. No anisotropic EWA or normal-variance-to-roughness compensation, and charts/atlas seams require authored padding.

The normal map decodes RGB to [-1,1] with nonnegative tangent Z and rejects original zero/invalid outward vectors; native tangent handedness must be constant within each primitive triangle (split mirrored charts first). Tangent-space XY is scaled by normal_scale, rotated/reflected using the orthogonal pullback of the map's UV transform, then normalized in the actual interpolated, inverse-transpose/Gram-Schmidt world tangent frame. Normal-map transforms require equal **absolute** U/V scales; arbitrary nonuniform map transforms may need a rebuilt authored tangent frame and reject. Mirrored-repeat flips relevant tangent components per texel *before* interpolation across the seam, including filtered/mip samples. When a mip axis collapses to one texel, a broad footprint uses the exact signed average of reflected tile periods over its projected axis-aligned box width; complete periods cancel opposing tangent directions instead of retaining tile-parity tilt. The projected-box footprint is still an explicit local approximation, not 2D EWA. Mirrored world affine placement and visible backside use the native tangent handedness rule; invalid inward perturbation across the actual geometric hemisphere rejects rather than lighting through mesh surfaces.

Texture alpha does not introduce cutouts/transparency. For actual dedicated geometric UV contours on primary and shadow rays, see the separate [registered cutout shot profile](scene-registered-composite.md#reviewed-geometric-cutout-contours-in-animated-registered-shots). The [planar shadow catcher](scene-shadow-catcher.md) remains its explicit opaque geometry-only profile; when making the corresponding catcher descriptor, copy the already-verified opaque beauty geometry/camera/light state and explicitly clear texture slots, not a generic glTF opacity assumption. No material texture graph, IES, image-based reflections, anisotropic filtering, normal map baking, displaced geometry, or GI is claimed.

## Limits and acceptance

64 texture entries maximum, 4096 per source axis and session max_pixels, aggregate prepared RGB float mip payload at most 256 MiB, regular TIFF files max 512 MiB. The TIFF decoder's own bounded allocation, lossless shape/metadata/sample checks, file stamp, global resource budget, native geometry and ray-work limits apply. The renderer samples prepared immutable texels with no per-hit decode or dynamic image allocation. The command output remains associated FLOAT scene-linear RGBA EXR, no tone map, exact no-clobber staged publication. Returned stats expose texture entry count, allocated mip payload bytes and textured covered samples.

`crates/kimo-core/tests/scene_material_textures.rs` includes actual ray-hit minification, native mirrored and rotated tangent lighting, ambient-only AO and closed-form packed GGX rough/metal, exact TIFF16 precision and actual FLOAT EXR roundtrip, fail-closed opacity/domain/seam inputs. Internal tests check independently calculated sRGB/Rec709→AP1 values, odd-sized mip mean and UV/wrap/normal rotation/reflection, and compare analytical ray UV derivatives against independent finite-difference plane intersections. The ignored native textured studio EXR fixture can be run after integration:

```
KIMO_TEXTURE_PROOF=/new/proof cargo test -p kimo-core --test scene_material_textures textured_studio_visual_fixture -- --ignored
```

The output includes exact authored scene/texture input JSON and command report. An explicit color-managed display transform is needed for viewing the native scene-linear EXR. These fixtures qualify this bounded profile only, not universal shader or DCC material import quality.

For a reviewed, timeline-ingestible **textured registered shot with actual
geometric shutter exposures**, use the optional
`reviewed_textures` input of
[render_scene3d_registered_composite_sequence](scene-registered-composite.md#verified-material-maps-across-a-native-registered-shot-w27).
That separate profile hash-checks and snapshots original TIFFs, prepares
the mip set once for all frames/taps, and additionally validates the
actual UV tangent chart. The existing standalone beauty command above
retains its previous input format and behavior.

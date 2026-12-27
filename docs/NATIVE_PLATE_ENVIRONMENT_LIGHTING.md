# Reviewed distant HDR environment on a native live-action return (plan.6)

`render_native_shot_composite_return` Plan.6 accepts the existing verified Plan.2 immutable typed PBR TIFF bundle and one additional reviewed distant HDR radiance probe. It uses the same native opaque CG/receiver joint spatial integration and, when explicitly requested, exactly the held authored pose/weight rules from Plan.4. No new tool or baked-return schema is needed. The existing Plan.1–5 authoring profiles are not changed; they reject the new fields, including explicit null. Plan.5's binary foreground holdout remains a separate sharp scalar profile, not combined here.

This is scene-linear **distant unoccluded** image-based lighting, not a reconstructed light field from the recorded plate. It does not capture the actual fixture location unless the caller has an appropriate measured probe and registers it deliberately. No local/plate or CG-to-CG reflection, environment-cast shadow, GI, translucent material, lens reconstruction, tone/display transform, or automatic physical source exposure. The split-sum GGX approximation is not a path tracer or an energy-conservation guarantee. Existing explicit point/directional/sun/area inputs remain separately authored direct beams and their exact BVH visibility calculations are unchanged. Avoid counting the same emitter both in the probe and an explicitly authored light; no sun extraction or automatic light balancing happens here.

## Additional authoring contract

Use the full verified native plate manifest and every selected native pose/ordinal as before. Plan.6 requires a nonempty existing active-used typed PBR TIFF bundle. Example additional keys (actual byte count and hashes from reviewed file):

```json
{
  "schema": "kimo.native-shot-composite-plan.6",
  "render_sampling": "sharp",
  "environment_probe": {
    "file": "woodland.kimopx",
    "bytes": 8388624,
    "sha256": "<exact lower-case hex SHA-256>",
    "width": 1024,
    "height": 512,
    "encoding": "scene_linear_rec709_relative_radiance",
    "orientation": "north_minus_world_y",
    "yaw_degrees": 0,
    "reference_white_nits": 100,
    "intensity": 1,
    "bake": {
      "irradiance_width": 32,
      "prefilter_width": 128,
      "levels": 8,
      "brdf_lut_size": 64,
      "samples": 128
    }
  }
}
```

The probe member is an explicit pre-conformed opaque KIMOPX01 RGBA32F texture of relative light radiance: 8-byte magic `KIMOPX01`, little-endian u32 width/height, contiguous little-endian finite f32 R,G,B,A samples. R/G/B nonnegative, including actual HDR values >1, A exactly 1. No RGB transfer, gamut, white or alpha convention can be inferred from this file format. Normalize an approved original HDR capture to scene-linear Rec.709 relative radiance explicitly before review, retaining source color declaration/identity and any conversion receipt. The reviewed reference-white declaration must match the exact plate reference white. This is not measured luminance or an automatic exposure mapping. Gain is the explicit artist scale 0..1000, applied only after convolution; per-component source radiance ≤1e9 and maximum scaled irradiance (=π times the upper incident radiance bound) ≤1e9. Nonfinite/negative values, inconsistent geometry or byte counts and any hidden metadata guess are rejected. Only direct portable ASCII unique `.kimopx` basename, no path traversal, symlink/device or TIFF alias; exact length `16+16*width*height`, exact reviewed SHA-256. Native producer copies it privately, then hashes and decodes the *same* bounded snapshot bytes, verifies the decoded raster, and rechecks both original and retained member byte identities before publication.

The 2:1 equirect source raster must be 16..2048 pixels wide. Source north (row zero) is world -Y, equator U=.5 is probe +X. World vectors are mapped `(x,-y,z)` then by the declared yaw in [-180°,180°] (positive yaw turns world +X toward probe +Z); U wraps and V moves from north to south. No source image is flipped/sampled twice. The same orientation applies to material normals, view and receiver normal.

Explicit `render_sampling: "sharp"` requires no `exposure`, `plate_temporal_policy` or sample arrays. `"held_exposure"` requires the exact ordered held-observed-picture Plan.4 exposure grid, per-ordinal sample poses and weights and selected original CFR intervals. All original handles required. Holdout Z/M is not admitted with this profile.

`options.ambient_irradiance` must be explicit positive zero in every RGB component. One immutable environment replaces this constant fill rather than doubling it. At each actual selected visible CG subpixel, native material/UV/normal/roughness evaluation and direct ray-visible GGX remain unchanged, then one distant probe contribution uses the same sampled normal, view and material. Diffuse is attenuated by material AO only, specular is not. The receiver receives only the cosine-convolved probe irradiance at its constant world normal as unoccluded fill in the existing direct-light visible/total RGB ratio. Unblocked original picture pixels stay bit-identical. The environment never renders the background or casts rays into the plate. Held exposure weights the joint per-tap result just as before; no separate alpha, beauty, shadow or environment blur.

## Bounded immutable preparation

The one prepared probe owns deterministic cosine irradiance, GGX prefiltered radiance, and BRDF lookup maps in scene-linear f32; no color transform inside the bake. Existing GGX integration is reused. Unlike the legacy raster IBL linear-alpha-centered levels, the private prepared probe grid samples perceptual roughness endpoints from `sqrt(.001)` through 1, using `alpha=max(r²,.001)` and corresponding BRDF LUT row centers. The finite LUT and prefilter interpolation remain approximations, not exact low-roughness/path-traced radiance. Precompute azimuth means at both baked map poles and continuously interpolate across the half-texel polar caps; interior legacy bilinear lookup unchanged. The input environment integration retains the existing map sampling approximation. No per-picture/tap decode, rebake or mutable sampler cache.

Bake widths: irradiance power-of-two 16..128 and prefilter 32..256 (height half); levels 4..12; BRDF LUT side power-of-two 16..128; samples power-of-two 64..512. Exact declared sizes only. `(irradiance_texels + prefilter_texels*levels + lut_texels)*samples` capped at 24M integration terms and current session max_samples; this is not a bound on all source validation/scanning work or a time guarantee. Source and aggregate prepared texels respect session max_pixels. Bounded source snapshot/decode/preparation workspace includes exact source/RGB/bake payloads, metadata and conservative headroom. Before copying the reviewed source, admission also covers two overlapping 1 MiB copy/private-fingerprint buffers plus 64 KiB fixed margin. The maximum of this transient phase, source snapshot/decode and source-plus-bake workspace is checked alongside resident texture mips and reported separately in the Plan.6 receipt; the disjoint phases are not double-charged. Mandatory probe capacity is charged alongside texture mips and native frame/EXR/readback/held temporal workspace. It cannot be evicted/rebaked as optional geometry/light acceleration. Opt-in disjoint parallel bands borrow the same immutable probe; extra environment lookups have no new BVH work. All legacy per-frame ray and actual traversal limits remain, with exact cumulative held exposure accounting.

## Verified native result

The exact staged opaque scene-linear FLOAT32 EXRs still use `kimo.native-shot-return.1`; existing native ingest verifies every returned picture/clock and creates the record project. The native producer receipt uses `kimo.native-shot-composite-receipt.6`, actual prepared environment count and texture-set count 1, reviewed source declaration and hashes, chosen `render_sampling`, actual receiver irradiance, integration terms, retained capacity and stage workspace. Each sharp/held tap reports actual `environment_shaded_subsamples` (one lookup per visible CG subsample), existing direct receiver/ray/traversal stats and source identity. Ordinary returned picture remains a verified source-bound record project, not a generic retimed image blend. Review the retained `scene-plan.json`, probe and original TIFFs inside the facility folder for a new-directory rerender.

The native regression uses a deterministic genuine native color source *fixture* (not a claimed captured lighting probe): exact typed TIFFs and an independently modeled constant HDR radiance map. Sharp center CG, receiver fully blocked by known direct beam, and clear-source control verify per-channel `pi*L/(pi*L+E)` shadow ratio; weighted held output matches actual native sharp controls bit-for-bit. A matched constant-ambient Plan.2 controls old ray/receiver geometry. Independent probe tests compare split-sum to direct hemispheric quadrature at moderate roughness and analytically directional irradiance, near-mirror poles and explicit orientation. Source-only checks do not establish actual film quality or performance; only subsequent native gate and verified licensed real-stock demonstration do.

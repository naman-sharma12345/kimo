# Grade an original deep object through colored glass

`grade_verified_chromatic_deep_object_sequence` changes the radiance of named original samples. It does **not** change their visibility or extract a foreground you can recompose with ordinary scalar alpha. The output is a new, opaque scene-linear FLOAT EXR sequence that `ingest_verified_exr_sequence` can open.

Every deep frame is reviewed by absolute path, byte count and full SHA256. The native channels are R/G/B, A, AR/AG/AB, Z/ZBack (HALF or FLOAT), and exactly one named UINT identity or an explicitly routed low/high UINT pair. Original sample identities may share their low word. A standard embedded OpenEXR `idManifest` must provide one unambiguous shot/stable semantic map across all frames. Select complete component tuples, for example `[{"asset":"hero","material":"red"}]`. An object can legitimately be absent or invisible in a frame. Unknown sample identities, incomplete selections or changing maps are errors.

For each pixel:

1. In the requested, verified working basis, use all original depths and all component opacities. Solve simultaneous coincident points and homogeneous overlapping intervals independently for R, G and B, and separately for general A. Zero-opacity emission and signed HDR radiances are allowed. Concurrent completely opaque samples share the limiting event equally. The input must explicitly state `component_associated_scene_linear`.
2. Multiply only a selected original sample's associated component radiance by that component's gain from `gain_rgb` (binary32, 0..64). Unselected original emission, all original optical depths and all residual transmissions are unchanged. A per-frame SHA256 covers the exact binary64 R/G/B/general residual transmissions, interleaved per pixel in little-endian order.
3. Add the opaque backdrop component multiplied by its *remaining native component transmission*. General A never stands in for R/G/B. Each optical visibility weight is a binary64 numerical solution, not an exact transcendental; after solving, products of each derived weight, original binary32 radiance and binary32 gain, plus the background term, use an exact dyadic expansion and one nearest-even binary32 rounding. No intermediate channel beauty or selected layer is flattened and rounded. A finite final FLOAT is required.
4. Without a backdrop, require actual opaque input in **each of four sweeps at every pixel**. Near-unity coverage, binary64 underflow of residual transmission, and FLOAT opacity rounded to one are not proof of opacity. With a backdrop, require called-out, exactly registered lossless ordinary FLOAT RGB or RGBA with A exactly one everywhere. There is no synthesized hidden geometry, reveal, automatic color conversion or matte removal.

`frames[i].opaque_background`, if supplied, is `{"path":"<absolute EXR>","bytes":1234,"sha256":"<64 lowercase hex>"}`. All deep originals and backdrops are consumed from SHA-pinned private snapshots and fully rehashed at the final no-clobber publication gate. Outputs must be contiguous at the declared exact rational film rate, with bounded source count, pixels, samples, optical work, encoded and decoded data, and process/session memory. Known registered color/raster metadata must agree; unexpected channels or semantic metadata are refused rather than guessed. The project and editing history are not changed by rendering a package.

## Reproduce

The production engine has no dependency on the OpenEXR Python SDK. Independent verification uses ASWF OpenEXR 3.5.5 and NumPy:

    python tools/validation/chromatic_object_grade_reference.py --mcp PATH_TO_KIMO_MCP --out NEW_RESULT_DIR
    python tools/validation/chromatic_object_grade_stock.py --stock CLEAN_CC0_RGB16_MKV --inputs NEW_INPUT_DIR --prepare --mcp PATH_TO_KIMO_MCP --out NEW_RESULT_DIR

The stock workflow uses four actual CC0 background frames with separately **authored** deep pane/boat/wake samples and IDs. Its contacts are display-only sRGB previews. The measured outputs are actual FLOAT EXRs, re-opened independently and replayed before and after saving/reloading the native editable project. Independent SDK fixtures cover simultaneous opaque points, overlapping media, missing backdrops, true versus numerically rounded opacity, same-low-word ID pairs, signed/HDR/emissive samples and adversarial final FLOAT midpoint rounding. No vendor parity or captured scene depth is implied.

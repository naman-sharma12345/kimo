# Deep plates: merge, flatten and hold out without losing the depth samples

A beauty pass plus a single flat Z channel cannot describe a surface inside fog. A **deep** pixel stores zero or more samples, each with its own color, opacity and front/back depth. These engine commands read real single-part or explicitly selected multipart OpenEXR deep scanlines. They operate on files without changing a project or invoking Python.

| Command | Input fields | Output |
| --- | --- | --- |
| `merge_deep_exr` | `source_path`, `other_path`, `path` | Tidy **deep** EXR containing both sources, not a flattened stack. |
| `flatten_deep_exr` | `source_path`, `path` | Flat associated (premultiplied) RGBA EXR. |
| `holdout_deep_exr` | `source_path` (beauty), `holdout_path` (occluder), `path` | Flat associated RGBA EXR of **only the visible beauty**. No matte color is written. |

Example: merge a deep fog element and a deep CG character, then optionally mask them with a deep set reconstruction:

```json
{"source_path":"fog.exr","other_path":"actor.exr","path":"fog_and_actor.exr"}
```

```json
{"source_path":"fog_and_actor.exr","holdout_path":"set.exr","path":"visible.exr"}
```

For a multipart file, call `inspect_float_media` to find the desired file-order index in its `layers` array. Explicitly name each selected input with `source_part_index`, `other_part_index` or `holdout_part_index` as appropriate. The selector is mandatory for multipart files; single-part inputs default to index zero. Two inputs may refer to different parts of the same file:

```json
{"source_path":"shot.exr","source_part_index":1,"other_path":"shot.exr","other_part_index":2,"path":"merged.exr"}
```

The response reports the actual selected indices and names. Output is a single-part file, and unselected parts are not copied.

The flat output is **not** a straight-alpha Kimo timeline asset. For Kimo workflows that need straight RGBA and a zero-origin display window, use [explicit channel extraction](EXR_AOV_WORKFLOW.md) with `domain=color`, `alpha_mode=associated`. A flat pixel may legally emit color at zero alpha; that cannot be represented as ordinary straight RGBA. The deep compositor preserves it and extraction refuses that lossy conversion.

## Optical and registration contract

* Supply registered plates in the **same scene-linear color space and depth units**. No color or camera conversion is inferred. Required channels: base R, G, B, A, Z. Optional ZBack. An occluder supplied to holdout may omit RGB entirely (only A, Z and optional ZBack are needed). One scalar effective opacity per sample; RGB is already associated with it. Signed colors and highlights above one are retained. No separate coverage/opacity pair, per-channel AR/AG/AB or subpixel coverage masks.
* Finite nonnegative Z is nearer at smaller values. With no ZBack, or with ZBack ≤ Z, the sample is a point at Z. Otherwise the sample fills [Z,ZBack) with constant density. The display windows must be identical; a single-input flatten preserves its exact data window. Merge and holdout output the **union of the registered data windows**, including signed origins and overscan. Outside its own data window a plate supplies zero samples. No pixel is scaled/interpolated; a gap is transparent. Pixel aspect, screen window, worldToCamera, worldToNDC and view, when present, must match byte-for-byte. For color merges also require chromaticities, white luminance, adopted neutral, colorInteropID, ocioColorSpace and oiio:ColorSpace to match. Holdout disregards these color tags on the occluder: it never uses matte RGB, and an untagged alpha-only matte is valid. Output carries the beauty/source registration and color tags. Absence of these optional tags is not proof of registration or equal primaries. Other header metadata is not copied.
* We split volume intervals at other samples' endpoints, merge coincident points and volume pieces via optical depth and integrate front-to-back. At the same front depth, a point is in front of an interval beginning there. A surface inside a volume is attenuated by the fog in front, not by the whole original volume. Zero-alpha additive emission is supported. Translucent coincident media use optical-density weighting; exactly opaque samples dominate, and equally opaque coincident samples are averaged symmetrically. At alpha=1 the original finite density is unrecoverable. Multiple intermediate float32 deep writes can round near-opaque samples to opaque. A tidy deep output also loses the multiplicity of perfectly coincident opaque samples: merging three such inputs in different pairwise groupings need not give the same color.
* Holdout is absorption without a beauty contribution. The common depth sweep integrates beauty RGB and beauty opacity through the **combined** transmittance of beauty and matte. A matte in front cuts the beauty; one behind does not. A partially overlapping volume matte removes only the actually obscured contribution. An empty beauty is transparent, not black with the matte's alpha. This operator deliberately outputs a flat plate; it is not a re-editable deep matte/ID operation.
* Empty pixels flatten to transparent black. Internal arithmetic uses float64 and compensated accumulation. Output channels are float32. Nonfinite input/output, opacity outside [0,1] and overflow are errors, not silent clipping. Outputs are written to a staging file then published; failures do not replace a previous plate.

## Interchange and limits

Supports OpenEXR v2, deep data version 1, single-part or mixed multipart scanline, full-sampled HALF/FLOAT selected deep channels, **NONE, RLE or ZIPS** compression. Nonselected scanline siblings may be flat/deep and have other channel names or UINT channels and supported standard compression block layouts. Missing ZBack is fine. Extra channels are refused rather than silently discarded. Outputs are uncompressed increasing-Y float32 scanlines. Merged outputs contain RGBA, Z and ZBack and remain valid inputs. Flat outputs contain RGBA only. No tiles (including tiled siblings), sequences, arbitrary AOV routing, Cryptomatte, perceptual encodings, custom color conversion, multiview, deep DWA or GPU compute is claimed.

Processing streams one scanline per input/output. Bounds: 1 MiB cumulative header across all parts, 64 parts, 256 attributes and 256 channels per part, 262,144 total chunk offsets, 16,384 per raster dimension, session max_pixels, 4,096 combined samples per pixel (also enforced on output), session max_samples capped at 256M per deep part and deep output, at most 524,288 samples per row (less under lower memory budgets) and a 256M overlap-contribution work ceiling per operation. Counts, storage offsets, scanline coordinates, compressed/uncompressed sizes, decoded RLE/ZIPS stream lengths and samples are checked before use. All parts’ header structure, dimensions, channel declarations, chunk counts, physical bounds, part identities, row positions and nonoverlapping ranges are validated even if another part is selected. Unselected payload bytes are not read or independently decoded; this is not a full-file integrity certification. Session and process memory headroom are checked before parsing and again for actual row sizes. An over-budget file is refused, not truncated. This is frame preprocessing, not deep-native live timeline playback. The input must come from a deep-capable renderer; Kimo’s camera/scene interchange does not itself render a USD asset into a deep EXR. The renderer must match the camera, raster, stage scale and depth convention of both plates (camera-axis distance versus ray length). A nonlinear hardware/NDC depth buffer is not a physical depth in these units, and matching matrices do not establish matching depth conventions.

## Evidence

`cargo test --locked -p kimo-core --test deep_exr` uses tiny independently written Academy Software Foundation OpenEXR fixtures stored in `crates/kimo-core/tests/fixtures/deep/`. Their generator and optional SDK output reader are `tools/validation/deep_reference.py` (tested with OpenEXR 3.5.5 + NumPy). It exercises a point inside fog, coincident points, crossing volumes, compressed cumulative counts, empty pixels and scanlines, signed HDR, zero-alpha emission, tiny opacity, registered negative-origin plates, mismatched camera/color tags, malformed numbers/offsets/counts/payloads, refusal and destination preservation. Mixed single-file flat UINT-ID/deep HALF+FLOAT multipart fixtures prove explicit part selection, dissimilar data windows and untagged alpha-only matte input, cross-part corruption rejection including unselected parts, actual compressed RLE tables/payloads, and union bounds. Native unit tests also compare overlapping optical media against an independent 16,384-step numerical ray march.

* Regenerate: `python tools/validation/deep_reference.py --generate crates/kimo-core/tests/fixtures/deep`.
* Independent output check: write `merged.exr` by merging beauty and matte in that order, `flat.exr` by flattening merged, and `held.exr` by holding out beauty with matte; then `python tools/validation/deep_reference.py --verify <output_directory>`. The SDK independently decodes RGBA, ordered depths and camera/color metadata.
* For the mixed multipart fixture, select parts 1 and 2 for merge, flatten that result, and hold out part 1 with part 3. Produce the same three filenames and run `python tools/validation/deep_reference.py --verify-multipart <output_directory>`. This checks shifted registration, merged depth coordinates and the alpha-only occluder independently of Kimo.
* References: [Interpreting OpenEXR Deep Pixels](https://openexr.com/en/latest/InterpretingDeepPixels.html), [OpenEXR file layout](https://openexr.com/en/latest/OpenEXRFileLayout.html), [OpenEXR Python module](https://openexr.com/en/latest/python.html), [standard attributes](https://openexr.com/en/latest/StandardAttributes.html). Correctness for these fixtures is not a tool-parity or performance benchmark.

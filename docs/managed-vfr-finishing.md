# Finishing an original variable-frame-rate shot

Kimo can place, crop at the canvas edges, fade to a constant opacity, and grade an enrolled variable-frame-rate shot **without changing the picture selected at a cut**. Placement is on the original pixel grid, not a resize. This is an original-media workflow, not the proxy source monitor.

1. Use a native-size, current-quality project at an exact record rate (for example, 24000/1001). Import the source and make a top-level forward unity-speed picture clip. The bounded source profile is a single silent, progressive, square-pixel, 8-bit limited-range BT.709 YUV420P movie with explicit left chroma siting, genuinely irregular source PTS and a known exclusive end. The existing file, decoded-picture and duration limits still apply.
2. Set the project color pipeline: enabled, linear resampling, input gamut 0 / transfer 8 (BT.709), working gamut 0 (Rec.709) or 3 (ACEScg), and SDR output gamut 0 / transfer 1. No implicit tone mapping or other delivery transform is admitted. Set `project_set` with `{"auto_motion_blur":0}` before applying a creative edit.
3. Use `set_original_vfr_conform` with the asset ID and `enabled:true`. Kimo reviews the original bytes, explicit source time base, original presentation times, final exclusive bound and every native YUV frame hash. The held sample at source time *t* is the one for which `PTS[i] ≤ t < PTS[i+1]`; the final interval ends at the source's exclusive end. Exact rational source time is not rounded to a neighboring presentation tick.
4. On the enrolled clip, `set_property` accepts static integer `x` and `y` in pixels from minus to plus one canvas extent (positive x is right; positive y is down) and static `opacity` in [0,1]. Translation cuts off pixels outside the canvas. There is no edge extension, wrapping or invented image content. Fractional translation, scale, rotation, masks, other effects, layer references, expressions/keyframes, retimes and nested/multicam use remain outside this profile.
5. Optionally call `add_managed_linear_effect` once on the clip:

   ```json
   {"clip_id":"clip3","kind":"linear_grade","params":{"exposure":1,"gain_r":1.75,"gain_g":1.125,"gain_b":0.75,"offset":-0.03125,"contrast":1,"saturation":1}}
   ```

   The command supplies the explicit matching working gamut. It cannot silently reinterpret the grade after a gamut switch. The affine grade is `source_linear * 2^exposure * channel_gain + scalar_offset`, before canvas placement and normal alpha compositing. Stops are bounded to ±20, gains to 0–100, and the shared offset to ±16 in working-linear units. Contrast and saturation must be exactly one, explicit pivot (if supplied) must be the neutral default 0.18. RGB is not clipped to display range. The original was SDR-tagged: signed and over-white values in this workflow do not imply HDR acquisition.
6. Use `export_scene_linear_exr_sequence` with `alpha_mode:"associated"` for compositing or `"straight"` for an explicitly unassociated deliverable. This writes the original timeline frame number, working chromaticities and actual FLOAT32 RGBA. A one-frame sequence is a transparent still. In contrast, `render_float_exr` uses the ordinary opaque black canvas.

A creative managed binding needs project schema **27**. Removing creative properties/effects restores the ordinary managed schema-26 profile if there are no other newer features. No separate decode cache is required for a spatial edit: placement, opacity and grade occur after native source selection. A source relink, changed trim/grid, working gamut or map is not an equivalent cache entry. A same-size/time changed original is rejected during media preparation and staged publication.

The independent proof `tools/validation/managed_vfr_creative_stock.py` accepts `--engine`, `--stock` (the documented CC0 speedboat WebM), and a new `--out` folder. It uses FFmpeg for independent native decode, rational source selection, a separate analytic YUV/working-color oracle, and the official OpenEXR Python SDK for complete sample/coverage comparisons. Its optional `--baseline-refusal-only` run demonstrates the old binary's refusal on exactly the same media.

## Exact forward playback-rate conform (schema 28)

The managed verified original also accepts a canonical reduced forward rational multiplier using `set_speed`. The numeric value must equal the binary64 result of the intended integer numerator divided by denominator **exactly**; no neighboring float, decimal rounding or guessed source rate. Bounds are 1/4 through 4 times speed, denominator at most 1001, and absolute record extent within one million project frames. Common broadcast and film conform ratios include 960/1001, 1000/1001, 1001/1000, 1001/960, 24/25 and 25/24. Supply the exact canonical numeric division result.

Keep the source trim and duration within the reviewed original's exclusive end. Set a shorter absolute `trim_clip` duration before increasing speed if needed, or set a slower speed first and then extend the duration. The render clock queries native source time `source_in + record_local * (record_rate_den/record_rate_num) * speed_num/speed_den` as a single exact rational; **no interpolation** and no rounding to the next native tick. The already reviewed native picture covering that instant is held. A 24000/1001 project with speed 960/1001 steps through source time at exactly 40 ms per record frame; starting at 400 ms, a source gap [440, 520) selects the 440 ms picture at both 440 and 480 ms, then selects 520 ms at the next record frame. Half-open exclusive source ends remain exclusive.

The same W29 static pixel placement, grade and alpha profile applies after this source selection. The decode cache is rate-specific, independent of creative settings. Existing `split_clip` computes the new source-in from exact absolute record frame integers, preserving fractional native phase across repeated cuts, save/load and undo. `trim_clip` accepts absolute lattice source-in and record duration values. Compound and relative source edits affecting a retimed clip (including ripple/roll/slip, cutting it through grouped razor/lift/range extraction, inserting a gap inside it, or splitting it by section reorder) refuse; move the whole clip or use explicit split/trim. Reverse, freeze, time curves/remap, optical interpolation, and nested/unflattened multicam remain separate unsupported profiles. The source is silent: this is picture retiming, not audio stretch or pitch alteration.

Run `tools/validation/managed_vfr_retime_stock.py` with `--engine`, the licensed stock `--stock`, and a new `--out` directory. It compares actual native associated and straight FLOAT32 EXRs against independent source Fraction selection and color/coverage calculations for exact source boundaries, just-before-boundary fractions, repeated slow-motion pictures, fast-motion skipped pictures, splits, explicit trim, rate switches, and refusal invariance.

## Native 10-bit 4:2:0 and 4:2:2 originals (schema 29)

Managed native VFR can also admit explicitly tagged limited-range BT.709 progressive, left-sited **yuv420p10le** and **yuv422p10le** originals. The asset's v2 binding stores its native layout and separate full-frame 10-bit little-endian word hashes; v1's 8-bit layout, hashes and serialization remain unchanged. Each stream and decoded picture must have the same explicit format, gamut, matrix, transfer, limited range and chroma siting. Other layouts (including P010, 4:4:4, big-endian packed formats), center siting, full range, inconsistent or unspecified tags, HDR transfer/dynamic metadata remain outside this specific profile.

Source samples use limited-range code references Y=64…940, chroma centered at 512 with 896-code span. Every native 10-bit word is read directly (including the two extra low bits); upper padding bits must be zero. Subsampled chroma is reconstructed in encoded space with normalized Lanczos at explicit sample centers. For 4:2:2 only the horizontal axis is subsampled: each native row's chroma is retained without vertical resampling. The signed inverse BT.709 OETF and native Rec.709/ACEScg matrix then produce working FLOAT32 RGB with no unsigned RGB intermediate, no display transform and no RGB clamp.

This is high-bit **SDR** source ingest. Signed/over-white working values and artist exposure do not certify HDR acquisition or a reference display luminance. It does not infer unspecified camera metadata or silently convert a high-bit original to an 8-bit fallback. The project must retain its admitted managed color policy while any high-bit original is enrolled, even if a bound asset is unused.

The same source pin, native PTS, W30 exact forward rational speed and W29 static grade/pixel-grid placement contracts apply. A timeline can mix content-reviewed v1 8-bit 4:2:0 and v2 10-bit 4:2:0/4:2:2 clips at the same native project size and working gamut. Clear the high-bit bindings explicitly before reverting to the legacy unmanaged route.

The independent proof `tools/validation/managed_native_vfr_highbit.py` uses actual CC0 stock derivatives and lossless independently authored native 10-bit fixtures, source framehash/PTS verification, independent chroma/OETF/gamut calculations and official OpenEXR SDK FLOAT32 comparison. The stock input itself is 8-bit; the derivative proves ingest, not captured extra detail. The authored fixtures prove adjacent native sub-8-bit codes and alternating 4:2:2 chroma rows. Use `--engine`, `--stock`, and new `--out`.

## Explicit 10-bit BT.2100 HLG source, scene-relative (schema 30)

For a supported silent MOV/MP4 original, first enable the same current-quality
managed project as above. Keep the existing project input default (BT.709
gamut 0 / transfer 8). Then explicitly bind the HLG asset:

```json
{"asset_id":"asset1","enabled":true,"source_color":"bt2020_hlg_scene"}
```

Pass this to `set_original_vfr_conform`. Omission still means BT.709 SDR;
a filename or HDR-looking image never opts an asset in. The reviewed asset
must have limited-range left-sited progressive 10-bit 4:2:0 or 4:2:2 with
BT.2020 non-constant-luminance matrix, BT.2020 primaries and ARIB STD-B67
transfer on the stream and **every** presented picture. Contradictory
metadata, mastering side data, 8-bit HLG, PQ, display-referred modes and
unmanaged fallback are outside this contract.

The native code words and presentation clock are pinned before rendering.
Chroma is reconstructed at native sample positions, the BT.2020 matrix is
inverted, and the inverse HLG scene OETF runs **per encoded RGB channel**.
This is relative light: signal 0.5 maps to 1/12, signal 1 to approximately
1.0. Negative RGB ringing uses an explicit odd extension of the inverse
function, and values above nominal white are not clipped. This is not an
absolute-brightness master: there is no display OOTF, screen peak, diffuse
white rescale, or conversion to nits. Changing EXR white-luminance metadata
does not change light represented by native RGB samples. The engine transforms
to working linear Rec.709 or ACEScg (Bradford for the D60 white).

Bit-exact PTS selection, the bounded rational retimes, grades, opacity,
pixel-grid placement and hard canvas crops above remain the admitted edit
surface. A single timeline may cut between v1 SDR, v2 high-bit SDR and v3 HLG.
`inspect_color_pipeline` reports the reviewed per-asset source separately
from the project default; this does not enable general reference-display
delivery. The new binding carries a source-color identity and requires schema
30 even while unused. Legacy v1/v2 bindings don't gain a new color field.

Reproduce the independent full-frame proof (an empty output directory name
is required; dependencies: FFmpeg/ffprobe with 8/10-bit libx264, NumPy, Pillow
and ASWF OpenEXR 3.5.5 Python bindings):

```sh
python tools/validation/managed_native_scene_hlg.py \
  --engine /path/to/candidate/kimo-mcp --legacy-engine /path/to/W31/kimo-mcp \
  --stock /path/to/speedboat.webm --out /new/scene-hlg-proof
```

The original is [bellergy’s silent CC0 speedboat plate](https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm);
the authored HLG derivative is **not** 10-bit HDR camera acquisition. The driver
writes original native word/PTS checks, SDK-read FLOAT32 EXRs, mixed-cut and
legacy wire/pixel comparisons, same-stat mutation and actual per-picture transfer
change refusals, a stock contact sheet and a machine-readable result. Use
`--fixtures-only` without `--engine` to validate the fixture/legacy baseline
alone; such a preflight is not evidence that the candidate passed.

### Measured native checkpoint

![The stock plate in working Rec.709 and after a native ACEScg grade and hard crop](assets/native-vfr-hlg-stock-w32.png)

On native checkpoint `0140a6e7a34f` (Linux CPU), OpenEXR SDK 3.5.5 read 70
complete rendered frames for the direct, edited and mixed-cut comparisons:
21,700,608 FLOAT32 RGBA bytes matched the independent oracle without a single
differing word. This includes 18 actual stock-frame comparisons; the rest
include deliberately extreme codewords and SDR/HLG cuts. Changing reference
white from 100 to 203 changed the EXR header but not the source-derived pixels.
The control's neutral 10-bit luma codes 64, 502 and 940 produced 0, 0.083333336
and 1; code 32 was negative and code 1023 was above unity. The W31 candidate
comparison preserved 6,102 serialized legacy binding bytes and all 786,432
rendered legacy RGBA bytes on the same authored inputs. The mux with genuine
per-picture HLG→PQ metadata changes failed at ordinal 28 as expected. This is
a scoped ingest and editing proof, not a reference-display, camera, Windows,
GPU-performance or competing-editor benchmark.

[Full checkpoint measurements, failure receipts, source hashes and native binary identity](assets/native-vfr-hlg-proof-0140a6e7.json)

The integrated six-lane native checkpoint `511d07821c5f` independently
reproduced every frame hash and all of the above measurements, with zero
differing RGBA words. The stock contact sheet is byte-identical to the
first checkpoint. [Final integrated proof, SHA256 and receipts](assets/native-vfr-hlg-proof-511d0782.json).

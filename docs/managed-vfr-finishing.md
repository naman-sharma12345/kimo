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

## Verified mixed-camera optical aperture conform (schema 31)

Native originals need not share the record raster size. Specify a fixed,
reviewed aperture and destination in the existing `set_original_vfr_conform`
transaction. For example, a 1920×1080 record project taking an original
3840×2160 plate, using a 3456×1944 aperture and a 1728×972 record rectangle:

```json
{
  "asset_id":"asset1",
  "enabled":true,
  "reformat":{
    "canvas":[1920,1080],
    "source_rect":[192,108,3456,1944],
    "destination_rect":[96,54,1728,972],
    "filter":"pixel_area"
  }
}
```

The same source color admission remains mandatory; add
`"source_color":"bt2020_hlg_scene"` solely for the explicit reviewed scene-HLG
source profile above. Set the project current-quality managed working-linear
pipeline and `auto_motion_blur=0` first. All rectangles are integer pixel
**edge** coordinates `[left,top,width,height]`. They must lie entirely
inside the corresponding raster; both apertures must have exactly the same
square-pixel aspect. Source and canvas dimensions up to 4096 per axis remain
subject to the original input and working-set bounds. There is no implicit
centre crop, pixel aspect guess, squeeze, generic fit, or re-interpretation of
the original's native presentation clock.

* `pixel_area`: for unity/downsizing, each destination pixel integrates
  the rectangular footprint of the original reconstructed working-linear
  RGB raster. Per-axis overlap lengths are exact integer fractions of the
  source footprint, and the 2D filter accumulates both axes in float64 before
  a single FLOAT32 store. A unity-size aperture is an exact row copy.
* `lanczos3_magnify`: an explicit separately selected 1x–4x enlargement
  (strictly greater than one), normalized centre-sited separable Lanczos3.
  Boundary taps replicate the aperture's own edge; no reconstructed RGB
  texel outside it is read. This is spatial reconstruction, not invented
  camera detail. Negative and above-unity working RGB are preserved.
* Source chroma is first reconstructed on its **original** physical sample
  lattice; the source aperture then crops that reconstructed RGB raster.
  It does not move native 4:2:0 chroma sites or reinterpret the file headers.
* Outside the destination rectangle, all four prepared record-grid channels
  are zero. Top-level compositing, static integer translation, admitted affine
  grade, opacity and exact forward retime use this actual prepared raster.
  Scene-linear EXR sequence delivery can retain its transparency.

All clips referencing the same asset use the same explicit optical review.
Re-enrolling it with an explicitly supplied new geometry is atomic against
identical native source evidence and invalidates the prepared raster cache.
Omission cannot silently clear a previous aperture, and unrelated clip fit
or project raster changes are refused. To change raster dimensions, clear
the existing affected conform bindings explicitly and then review the new
geometry. The underlying original media pin remains. The optional reformat
field is part of the prepared-cache identity and stored project schema gate
even while unused; older v1/v2/v3 source bindings without this optional
editorial field retain identical wire representation.

The independent validation driver uses two real, silent licensed stock
sources (Mount Hood by Pastelitodepapa and speedboat by bellergy; CC0),
explicitly tagged/clocked derivatives, and adversarial authored native
10-bit controls. It compares complete SDK-read FLOAT32 EXRs to independent
exact rational footprint and analytic sinc reconstruction calculations.
A metamorphic pair changes only native luma outside the explicitly cropped
reconstructed raster; all magnified and downsampled output words must remain
identical. The older native binary must refuse mismatched-size originals and
the newer one must preserve existing v1/v2/v3 source and native render bytes.

```sh
python tools/validation/managed_native_aperture.py \
  --speedboat /path/to/speedboat.webm --mount /path/to/mthood.webm \
  --engine /path/to/candidate/kimo-mcp --legacy-engine /path/to/W32/kimo-mcp \
  --out /new/mixed-camera-proof
```

The stock derivatives do not claim additional captured detail, HDR camera
acquisition, an automatically measured optical centre, arbitrary perspective
or a universal GPU/performance result. This is an explicit square-pixel
aperture workflow for exact online picture selection.

### Measured native mixed-camera checkpoint

![Mixed-camera stock apertures, displayed at the same timeline resolution with true aperture transparency](assets/native-mixed-camera-apertures-w33.png)

On native checkpoint `0f96d386a3a1` (Linux CPU), OpenEXR SDK 3.5.5 read
100 complete rendered frames, including 50 comparisons on actual stock.
Across 16,384,000 FLOAT32 RGBA bytes, maximum absolute channel error versus
the independent area/analytic reconstruction/creative oracle was
9.5367432e-7, and all 382,120 transparent pixels were exactly zero in every
channel. The independently authored outside-aperture native luma variant
produced identical rendered RGBA hashes in both explicit magnification
and re-reviewed area shrink. A comparison with accepted W32 preserved
all 9,215 serialized v1/v2/v3 binding bytes and all 1,179,648 rendered
legacy RGBA bytes. Fifteen additional typed refusal receipts include
invalid geometry, generic fit, changed raster/lock/schema/clock, and
same-stat source corruption protecting a previous master and an unpublished
sequence; separate mismatch and old-reader refusals also passed.
This is measured scoped native aperture conform; not generalized
super-resolution, HDR-acquisition, GPU or competing-editor proof.

[Native checkpoint identity, full measured hashes and refusal receipts](assets/native-aperture-proof-0f96d386.json)

The final integrated W33 native checkpoint `cbad4f82fdc4` independently
reproduced every measured frame hash, complete oracle comparison, geometry
refusal and legacy binding/render identity above. The actual stock contact
sheet is byte-identical to the first native checkpoint.
[Final integrated native proof and binary identity](assets/native-aperture-proof-cbad4f82.json).

## Reviewed original-native picture timewarp (schema 32)

Once an original-native VFR picture is reviewed, Kimo can use one explicit
source-tick curve for multiple forward, freeze, reverse and changing-rate
segments. Unlike a nominal-FPS reverse or a generic retime, every record
frame must resolve to the reviewed native source presentation interval and
physical decoded YUV word hash. Existing native apertures and admitted
working-linear grades still apply. This profile is silent picture only;
it does not warp camera audio, estimate flow, blend neighboring frames or
invent intermediate images.

Start with the current-quality managed project, `auto_motion_blur=0`, and a
top-level, admitted unity-speed original-native picture clip. Read the
original source time base and actual exclusive native end from its conform
receipt. The tool `set_original_vfr_timewarp` accepts exact integer
record-frame key coordinates and source tick numerators sharing a single
explicit globally reduced denominator. For example on a 14-frame clip
whose source time base is 1/1000 and native exclusive end is 1200:

```json
{
  "clip_id":"clip3",
  "enabled":true,
  "tick_den":4,
  "keys":[
    {"record_frame":0,"source_tick_num":492},
    {"record_frame":3,"source_tick_num":1042},
    {"record_frame":5,"source_tick_num":1042},
    {"record_frame":9,"source_tick_num":321},
    {"record_frame":12,"source_tick_num":1683},
    {"record_frame":14,"source_tick_num":2004}
  ]
}
```

For local record frame `r` inside adjacent keys `a,b`, the source tick is
exactly

```
(a.source_tick_num * (b.record_frame-a.record_frame)
 + (b.source_tick_num-a.source_tick_num) * (r-a.record_frame))
 / ((b.record_frame-a.record_frame) * tick_den)
```

Integer arithmetic selects the native half-open interval containing that
rational source position. Equal source key positions hold a single source
position, descending positions reverse, and changing slopes produce
piecewise-constant changes in source velocity. Keys at **every** desired
record sample can author more detailed curves, without interpolating or
synthesizing new camera frames. Record keys must strictly increase from zero
to the clip's exclusive record length. Source positions must lie inside the
native extent, except the unsampled final key may equal its exclusive end.
Bounds: up to 4096 keys, one million record frames, source-tick numerator
within JSON exact safe-integer range, denominator <=1,000,000 and signed
source velocity at most 16× in either direction. To transport large exact
source tick numerators above 100,000,000 through the public numeric sandbox,
use canonical unsigned decimal strings (for example `"492000001"` with
`tick_den:1000000` represents exactly 492.000001 native ticks). Leading zeros,
signs, exponents, fractions in strings and values above 2^53−1 refuse.
Saved keys are canonical integer numerators, never rounded strings/floats.
The same decimal-string transport is admitted for explicit `native_in_tick`
on clear.

The native decoder sorts/deduplicates selected original ordinals solely for
efficient physical decoding, verifies each hash, then scatters each actual
working-linear picture into its authored record slots in order. It does
not reorder the timeline, drop repeated holds, or read a guessed neighbor
at a reversal.

The complete curve and the integer retained record window are stored with
the clip and tied to the original asset SHA and source/record clocks.
`split_clip` retains two half-open windows of one curve, with no reconstructed
or rounded split key. `trim_clip` can shorten or restore the retained right
extent within the original curve; generic source in-point edits are refused.
Record-grid moves and ordinary duplicate semantics preserve the map.
Re-author with complete explicit keys to change a curve. Generic speed,
reverse, frame interpolation, clock changes, automatic clip-time effects,
nested/layer-ref consumers, locked edits and removal of the native binding
are refused rather than silently substituting ordinary FPS media. Persistent
A/V-linked picture clips must be unlinked first.

Clear with an explicit integer original native tick from which ordinary
verified source-forward playback should resume:

```json
{"clip_id":"clip3","enabled":false,"native_in_tick":120}
```

The existing reviewed original source pin, native PTS/hash inventory and
aperture interpretation remain. Older clip serializations omit the new
field entirely and retain their original source/render bytes.

The independent proof uses two actual CC0 stock plates plus authored native
10-bit controls to exercise forward, hold, reverse and changing signed
slopes across genuine irregular authored presentation times. Python Fraction
determines every exact source tick and ordinal; independent native
working-linear and aperture calculations feed official OpenEXR SDK complete
frame comparisons. It verifies split/reload, trim/re-extension, a record
move, same-stat refusal, old-reader exclusion, and W33 unwarped v1/v2/v3
and optical aperture binding/render identity.

```sh
python tools/validation/managed_native_timewarp.py \
  --speedboat /path/to/speedboat.webm --mount /path/to/mthood.webm \
  --engine /path/to/candidate/kimo-mcp --legacy-engine /path/to/W33/kimo-mcp \
  --out /new/native-timewarp-proof
```

Stock plates are explicitly authored derivatives of licensed silent
footage, not additional camera detail or HDR acquisition. This is a
verified original-media temporal editing workflow, not an optical-flow,
subject-motion, sound-warp or competing-editor benchmark.

### Measured native timewarp checkpoint

![Actual stock output frames identified by record sample and original native presentation timestamp](assets/native-timewarp-stock-w34.png)

[Silent 40-frame clock-labelled native EXR stock review (8fps display-only playback)](assets/native-timewarp-stock-review-w34.mp4).

The first integrated W34 native checkpoint `b05cf09cbe70` (Linux CPU)
reproduced 326 complete SDK-read frames, including 220 actual stock
comparisons. Across 53,411,840 FLOAT32 RGBA bytes the maximum absolute
channel error versus the independent Fraction/working-linear oracle was
5.9604645e-8. All 1,073,984 transparent exterior pixels were exactly zero.
Repeated physical source ordinal frames, complete split/reopened pictures,
retained trim/re-extended pictures and moved right-window pictures preserved
their native hashes. Unmapped accepted W33 aperture/legacy wire bytes
(6,835 and 9,215) and rendered RGBA bytes (1,638,400 and 1,179,648) were
identical; 18 scoped typed refusal tests plus unreviewed-source and
old-reader refusals passed. This first run predates the public large-decimal
argument transport; the final integrated rerun must verify that route.
The silent stock review is a display-only, slowed sequence of the actual
native EXR output, not interpolated pictures.

[Measured first checkpoint and full output/refusal hashes](assets/native-timewarp-proof-b05cf09c.json)

The final integrated W34 native checkpoint `ac0082ee8ff4` independently
reproduced all 326 first-checkpoint frame hashes, additional refusal and
legacy binding/render measurements plus 20 extra full native frames
transporting the exact public decimal-string source numerators
`492000001` and `640000003` over denominator 1,000,000. These selected
the independently computed rational native intervals without raising the
numeric sandbox. Across all 346 complete rendered frames (240 actual
stock comparisons; 56,688,640 FLOAT32 RGBA bytes), maximum absolute channel
error remained 5.9604645e-8. All 1,146,784 transparent exterior pixels were
exact zero; 22 scoped negative cases, unreviewed material and old-reader
refusals passed. The original stock contact and silent review are
byte-identical to the first checkpoint.
[Final integrated native measurements and binary identity](assets/native-timewarp-proof-ac0082ee.json).

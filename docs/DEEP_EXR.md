# Deep plates: merge, flatten and hold out without losing the depth samples

A beauty pass plus a single flat Z channel cannot describe a surface inside fog. A **deep** pixel stores zero or more samples, each with its own color, opacity and front/back depth. These engine commands read real single-part or explicitly selected multipart OpenEXR deep scanlines and single-level tiles. They operate on files without changing a project or invoking Python.

| Command | Input fields | Output |
| --- | --- | --- |
| `merge_deep_exr` | `source_path`, `other_path`, `path`, optional `tile_size` | Tidy **deep** EXR containing both sources, not a flattened stack; default scanlines, or true one-level tiles. |
| `flatten_deep_exr` | `source_path`, `path` | Flat associated (premultiplied) RGBA EXR. |
| `holdout_deep_exr` | `source_path` (beauty), `holdout_path` (occluder), `path` | Flat associated RGBA EXR of **only the visible beauty**. No matte color is written. |
| `merge_deep_stack` | `plates` (2–16), `path`, optional `tile_size` | All original inputs in a single simultaneous deep sweep; one tidy scanline or tiled deep EXR. |
| `flatten_deep_stack` | `plates` (at least one), optional `holdouts`, `path` | One flat associated RGBA integration of all original beauty and matte samples, at most 16 combined input plates. |
| `subset_deep_exr` | `source_path`, `path`, optional `data_window`, `depth_range`, `role`, `tile_size` | Original deep samples at registered pixels, optionally clipped to a physical depth slab; scanline or tiled RGBA/Z, or A/Z-only holdout. |
| `convert_deep_color` | `source_path`, `path`, `from_space`, `to_space`, optional `matrix`, `exposure_stops`, `tile_size` | Scene-linear gamut conversion of every original associated deep sample, retaining original alpha/depth/order. |
| `extract_deep_channels` | `source_path`, `path`, optional `channels`, `data_window`, `metadata_keys`, `preserve_color_metadata`, `tile_size` | Native UINT/HALF/FLOAT sample bits and original channel names/order at exact registered pixels; no optical interpretation. |
| `join_deep_channels` | `inputs` (2–8), `anchors` (1–8), `path`, optional `allow_reorder`, `metadata_keys`, `tile_size` | Reassemble disjoint native deep AOV channel sets by a proven exact unique per-pixel anchor tuple, with primary sample order. |
| `remap_deep_density` | `source_path`, `path`, `opacity_channel`, `density_scale`, declared `color_passes` for beauty, optional `role`, `scope`, `metadata_keys`, `tile_size` | Scale optical density and associated radiance; retain original sample topology, native depths/IDs and unedited AOV bits. |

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

The response reports the actual selected indices, names and storage types. Output is a single-part file, and unselected parts are not copied. Inputs may mix scanlines and different tile sizes without changing the registered image coordinates. Optional `tile_size: [width, height]` writes a genuine tiled deep output (not a tiled wrapper around a flat image):

```json
{"source_path":"shot.exr","source_part_index":1,"other_path":"shot.exr","other_part_index":2,"path":"merged_tiled.exr","tile_size":[64,64]}
```

All flattened operations always write scanlines; tile_size applies only to deep outputs.

### Select an actual deep color pass

A studio deep part may contain several layered color passes, object hashes, normals, motion vectors and utility channels. Selection by part index does not select a pass *within* the part. To avoid silently losing AOVs, a part with extra channels is refused by default. Explicitly route the required distinct case-sensitive channel names with `source_channels` and, for merge, `other_channels`:

```json
{"source_path":"shot.exr","source_part_index":1,"source_channels":{"r":"beauty.R","g":"beauty.G","b":"beauty.B","a":"beauty.A"},"path":"beauty_flat.exr"}
```

For an alpha-only occluder with a named opacity layer, use e.g. `holdout_channels:{"a":"coverage.A"}` with `holdout_deep_exr`. Base `Z` remains mandatory on every selected part and `ZBack` is optional; neither can be reassigned to a color channel. The selected RGBA values must already be scene-linear and associated with the selected opacity. This is explicit routing, not automated layer-alpha inference or arbitrary color/AOV conversion. The output contains only the routed RGBA and (for deep merge) Z/ZBack. A result includes both actual source/other channel mappings and how many unused channels were omitted by the explicit choice. Unselected channels may be flat numeric or deep utility channels with nonfinite data/UINT IDs: those sample bytes are bounded and decoded as necessary for the compression stream, but never converted, interpreted, preserved, or claimed as colors. Routed color, opacity and physical depth channels must be finite HALF/FLOAT; selecting a UINT or an invalid sample fails. To retain multiple AOVs, keep the original deep plate and route the individual passes separately.

The flat output is **not** a straight-alpha Kimo timeline asset. For Kimo workflows that need straight RGBA and a zero-origin display window, use [explicit channel extraction](EXR_AOV_WORKFLOW.md) with `domain=color`, `alpha_mode=associated`. A flat pixel may legally emit color at zero alpha; that cannot be represented as ordinary straight RGBA. The deep compositor preserves it and extraction refuses that lossy conversion.

## Composite a whole shot stack in one operation

For multiple CG passes and set mattes, avoid making a chain of temporary pairwise deep renders. Supply the **original** plates together:

```json
{"plates":[{"source_path":"actor.exr"},{"source_path":"snow.exr"},{"source_path":"fog.exr"}],"holdouts":[{"source_path":"set.exr"},{"source_path":"foreground.exr"}],"path":"shot_visible.exr"}
```

Use `flatten_deep_stack` for this example. Use `merge_deep_stack` when the result must stay deep; omit holdouts and, if desired, supply `"tile_size":[64,64]`. Each entry supports `part_index` and explicit `channels` with the same color route (r/g/b/a) or matte route (a only) described above:

```json
{"plates":[{"source_path":"shot.exr","part_index":1,"channels":{"r":"beauty.R","g":"beauty.G","b":"beauty.B","a":"beauty.A"}},{"source_path":"shot.exr","part_index":2}],"path":"shot_comp.exr"}
```

One combined optical sweep considers all original intervals and coincident points at once, and directly integrates in float64 or writes one float32 tidy deep plate. For three perfectly coincident opaque points of associated RGB (3,0,0), (0,6,0), (0,0,9), the simultaneous result is (1,2,3). Merging the first two into a tidy sample and subsequently merging the third would instead produce (0.75,1.5,4.5), because the first intermediate lost original multiplicity. Direct flatten also avoids intermediate alpha rounding. The final tidy deep output is still subject to the documented opacity and multiplicity loss if used in a future merge, so retain the original plates. Multiple mattes extinguish beauty inside the same physical depth integration. Sequential flat masks cannot reconstruct this visibility, and merging matte data into an editable deep result is deliberately refused. Flatten has no tiled-output option.

The first beauty supplies agreed camera/color registration and optional frame label; every defined frame label across every beauty and holdout must agree, including when the first beauty is untagged. Absent metadata is not evidence of alignment. Each source contributes samples at its own absolute registered pixel coordinates and the output covers their data-window union. Nothing is resampled. Status lists the true part name/index, storage, routed channels and omitted channel count, raw decoded bytes and original sample counts. No intermediate deep writes are performed. The stack is a frame operation, not deep retiming or extrapolation.

Stack limits are **aggregate**, not multiplied by input count: 16 inputs total, session max_samples (capped at 256M originals and independently for output), 16 GiB original selected decoded bytes, 262,144 validated chunks across source opens (including validation of unselected multipart siblings), 1,048,576 aggregate row samples, 4,096 combined originals or output samples per pixel and 256M raster pixel-input visits. The existing per-input row/tile-strip/byte limits and 256M overlap work ceiling still apply. All retained chunk tables, row/tile-strip decode plans, output strip and compositing scratch are charged under the same operation memory budget. Sources are checked for exact consumption and modification before publishing. Invalid registration, a malformed plate, or an insufficient aggregate budget preserves the previous destination rather than publishing partial pixels.

## Isolate part of a deep plate without flattening or tidying it

Use `subset_deep_exr` to pull a registered region or a physical depth slab out of a deep shot. Unlike merge (which tidies), this operation retains the original per-pixel sample sequence, including unsorted depths and multiple distinct opaque samples at identical depth. The optional inclusive absolute `data_window: [xmin,ymin,xmax,ymax]` crops or pads only the data coverage; the display window, camera registration, color tags and optional timeCode stay the same. A requested region outside the original data window has no samples. The region may be larger, smaller, partly overlapping or entirely disjoint, subject to normal dimension, pixel and memory limits. No pixel-center movement or resampling takes place.

```json
{"source_path":"fog.exr","data_window":[-64,0,1919,1080],"path":"fog_overscan.exr","tile_size":[64,64]}
```

An optional `depth_range:[near,far]` restricts the original physical depth coordinates to a half-open slab `[near,far)`. Values are represented in float32 (as the EXR depths are), must be finite/nonnegative, and near must be strictly smaller than far **after** conversion. A point on near is kept; a point on far is removed. A homogeneous volume crossing either boundary is shortened to the intersection, rather than dropping it or retaining its original whole-interval opacity. If the retained length fraction is f and the original opacity is a, the new opacity is `1-(1-a)^f`; associated RGB is multiplied by new-opacity/original-opacity. The computation uses float64 log1p/expm1 to avoid cancellation of tiny positive opacity. At zero opacity, additive radiance is scaled by f. At exactly one opacity the finite original density is unrecoverable; the defined opaque homogeneous model remains opaque with unchanged associated color over every nonempty intersection. This is volume isolation, **not** occlusion through the removed foreground, a depth-key applied to a flattened image, or an inferred heterogeneous/subpixel density. Output gets one float32 storage rounding; retain the original plate for subsequent independent slicing.

```json
{"source_path":"fog.exr","depth_range":[12.5,30.0],"path":"mid_fog.exr"}
```

The default role is beauty and outputs float32 RGBA, Z and ZBack. For an opacity/depth-only matte, `role:"holdout"` writes **only A, Z and ZBack**, without fake RGB. Use `source_part_index` for multipart and `source_channels` for explicit layered routing, e.g. `{"a":"coverage.A"}` for a matte. These outputs remain valid real deep holdout inputs; a selected matte drops RGB intentionally. Exact valid retained HALF/FLOAT sample values are represented losslessly as float32 when no depth restriction shortens them, with the normal point convention (missing ZBack or ZBack ≤ Z becomes ZBack=Z). Original compression, arbitrary AOVs, unrecognized header metadata and original HALF channel storage are not retained. The report includes source/target windows, selected part, true kept/removed/clipped sample counts and channel mappings.

```json
{"source_path":"shot.exr","source_part_index":3,"source_channels":{"a":"coverage.A"},"role":"holdout","depth_range":[12.5,30.0],"path":"set_slab.exr","tile_size":[64,64]}
```

The operator streams the source and output, calculating absolute-coordinate overlap rather than iterating over gaps between distant windows. Every selected original row/chunk is decoded and validated, even those entirely discarded by the new data window; unselected multipart sibling payloads remain outside the integrity check. A malformed source sample outside the visible crop therefore cannot silently succeed. Per-row input decode/strip and output storage share one memory budget, including padded count storage when no samples survive. Empty subsets still write valid deep files. The previous destination survives any validation or writing failure.

## Bring original deep color into the same studio working space

Use `convert_deep_color` before merging plates that came from different scene-linear render spaces. This is a **homogeneous linear RGB** transform applied to each original associated color sample, not a flat image grade, unpremultiplication, gamma/transfer conversion, OCIO view transform, gamut clip or tone map. Alpha, Z, ZBack and original sample order/multiplicity remain unchanged under the normal deep point convention. Signed radiance, HDR above one and additive RGB at alpha zero survive. Since the operation is linear, transforming original colors before depth compositing is mathematically equivalent to transforming the associated flat colors afterward (up to float32 storage rounding). Nonlinear looks or offsets do not generally commute with deep compositing and are intentionally unsupported.

The explicit `from_space` and `to_space` must use one of these [ASWF Color Interop Forum scene-linear IDs](https://github.com/AcademySoftwareFoundation/ColorInterop/blob/main/Recommendations/01_TextureAssetColorSpaces/TextureAssetColorSpaces.md):

| ID | Color space |
| --- | --- |
| `lin_rec709_scene` | Linear Rec.709 / sRGB primaries, D65 |
| `lin_rec2020_scene` | Linear Rec.2020, D65 |
| `lin_p3d65_scene` | Linear P3-D65 |
| `lin_ap1_scene` | ACEScg/AP1, D60 |
| `lin_ap0_scene` | ACES2065-1/AP0, D60 |

Kimo's existing double-precision gamut engine calculates the RGB-basis matrix from these fixed standard chromaticities, with the ASWF-recommended Bradford adaptation between D60/D65. AP0/AP1 conversion agrees with the [normative ACEScg matrix](https://docs.acescentral.com/encodings/acescg/). The operator does not infer the source, run a camera IDT, declare a scene-linear image to have been captured by a calibrated camera, or claim full OCIO/ACES container certification.

```json
{"source_path":"character_rec709.exr","path":"character_acescg.exr","from_space":"lin_rec709_scene","to_space":"lin_ap1_scene","tile_size":[64,64]}
```

The caller explicitly declares the source space even if metadata is absent. Existing `colorInteropID` and chromaticity declarations must agree with that source, including matching optional shared multipart chromaticities. Known standard aliases in `ocioColorSpace` or `oiio:ColorSpace` (canonical IDs, Linear Rec.709 (sRGB)/Linear Rec.709, Linear Rec.2020, Linear P3-D65, ACEScg / ACES - ACEScg, ACES2065-1 / ACES - ACES2065-1) must also agree. Ambiguous labels such as "Linear", custom config aliases, display/log/noncolor IDs or contradictory metadata **fail closed**. The output rewrites both `colorInteropID` and `chromaticities` to canonical destination values and does not copy config-specific aliases or ACES image-container compliance flags. A positive declared `whiteLuminance` is retained as a unit; nominal adoptedNeutral moves with the white point, a non-nominal adoptedNeutral is preserved only if white point does not change, otherwise the request is refused pending explicit adaptation. Camera/display/data registration, view and optional inherited frame label are retained.

Optional `matrix` is a creative homogeneous 3×3 linear RGB operator in **destination primaries**, applied after the gamut conversion (coefficients finite in [-16,16]). Optional `exposure_stops` scales radiance by 2^stops (finite in [-20,20]). There is no additive offset or alpha change. An exact identity avoids even RGB arithmetic. This allows creative channel mixing in scene-linear space without claiming a different color-space definition.

```json
{"source_path":"cg.exr","path":"graded_cg.exr","from_space":"lin_ap1_scene","to_space":"lin_ap1_scene","matrix":[[1,0.05,0],[0,1,0],[0,0,0.95]],"exposure_stops":0.5}
```

Explicit multipart part selection and beauty channel routes are supported; extra AOVs are refused unless routed out explicitly, as with the previous deep operators. The original input sample sequence is read and transformed in place row-by-row or tile-strip-by-tile-strip. Input raw-byte/sample/chunk budgets, the combined reader/writer memory plan, actual current allocations and output limits are enforced; a nonfinite/overflowing transformed sample fails before publication. Status reports the exact source/destination, actual metadata checks (or explicit declaration only), removed format/config color labels, gamut/creative/effective matrices and original/emitted sample counts.

## Extract native deep utility passes without interpreting the bits

A deep utility plane may be an exact UINT object hash, a HALF normal component, a FLOAT position or a bit-encoded identifier. Treating every channel as associated RGB, converting to FLOAT, replacing NaNs with zero or merging coincident samples would destroy essential data. `extract_deep_channels` instead reserializes **original native samples**, preserving each retained pixel's original sample count/order and each selected channel's exact native UINT/HALF/FLOAT bytes, name, pixel type and pLinear flag. This includes full 32-bit hashes, signed zero, subnormals, NaN payloads (including signaling payload bits) and infinity. No float cast, alpha/Z validation, reordering, normalization, flattening, ID interpretation, gamut conversion or range clipping is performed. A utility-only part without beauty, alpha or depth channels is legal. This operation is structural interchange, not a promise that the result is a valid optical beauty or matte; optical commands separately enforce their physical input semantics.

```json
{"source_path":"shot.exr","source_part_index":2,"channels":["object.ID","P.X","P.Y","P.Z"],"path":"deep_positions.exr","tile_size":[64,64]}
```

The list is optional (default all original channels). Names must match exactly and be unique; file-order/lexicographic channel order is retained regardless of request order. Channel-name bytes are copied exactly, including long EXR names. The optional inclusive absolute `data_window:[xmin,ymin,xmax,ymax]` crops or pads coverage only, retaining the original data at its absolute coordinates and original display/camera registration. Outside the selected input data window there are zero samples. No interpolation, depth clipping or filtering/merging of utility samples is implied. The default output is uncompressed deep scanlines; `tile_size:[width,height]` writes real one-level deep tiles, without converting native types.

Known registration metadata (including inherited multipart frame labels and camera matrices) is retained. Part-wide color metadata is copied by default for an all-channel copy, omitted by default for a channel subset since it may not describe the selected utility channels, or explicitly retained with `preserve_color_metadata:true` if that is what the caller intends. This is copying original declarations, not validating the selected channels as colors. Optional `metadata_keys` names up to 64 explicit custom nonstructural header attributes, copied exactly as opaque type/name/value bytes from the selected input. For example, an existing studio object-ID dictionary can be carried along:

```json
{"source_path":"shot.exr","source_part_index":2,"channels":["object.ID"],"metadata_keys":["studio.objectDictionary"],"path":"deep_ids.exr"}
```

The writer regenerates structural headers (channel list, windows, codec, line order, version, chunk table, tile size and part type) and does not copy old part-name, deep-image-state or ACES-container compliance claims. Structural and color attributes cannot be smuggled in as custom keys. Unrecognized custom metadata is not copied unless explicitly requested; its semantics and references to omitted channels/regions are not verified. This is not a Cryptomatte interpretation, manifest generator, object picking, ID merge or arbitrary AOV compositing operator.

The original parser's validated part/offset/count tables and exact NONE/RLE/ZIPS byte decompression are shared with optical operations. All selected original rows/chunks must be structurally consumed, even outside a disjoint crop; malformed counts, offset redirects, compressed lengths or truncated payloads fail without replacing the prior destination. Unselected sibling payload bytes remain outside the integrity check. General source header/channel/part/sample/pixel limits still apply, with additional native-byte accounting: selected row/tile-strip planes, plane headers, maximum decoded chunk and retained output planes are admitted together under the session/process memory budget, irrespective of samples' native width or channel count. Output chunk bytes and total decoded-byte size are also bounded; a giant channel-rich strip must use smaller tiles or scanlines rather than truncate samples. Long attribute and channel names receive the actual EXR long-name format flag; metadata/header extents are bounded.

## Reassemble original deep AOVs by verified per-sample keys

Different DCC outputs or intermediate channel extractions may hold different data attached to the same deep samples. Equal pixel windows and even identical sample counts **do not establish which normal, object hash, velocity or beauty value belongs to which sample**. Use `join_deep_channels` when the caller can declare one or more actual native channels that together identify each original sample uniquely **within its pixel**. For example, a DCC's native per-sample UINT ID plus its exact original Z and ZBack are a useful key tuple:

```json
{"inputs":[{"source_path":"beauty.exr"},{"source_path":"normals.exr"},{"source_path":"motion.exr"}],"anchors":["sample.ID","Z","ZBack"],"path":"deep_all_aovs.exr","tile_size":[64,64]}
```

Every selected input must have each anchor with exactly the same channel name, native UINT/HALF/FLOAT type and pLinear flag. At every registered pixel, all counts must agree; the anchor tuple of native sample **bits** must be unique in the primary input and correspond one-to-one to all others. The first input defines output sample sequence. Identical anchor order is required by default; use `allow_reorder:true` only to authorize exact key-based gathering of other source samples into that primary order. No sorting by approximate Z, nearest match, guessed object identity, sample interpolation, coverage-weighted ID combination, or optical merge is performed. Coincident samples at the same depth often have distinct IDs; using only Z/ZBack then produces duplicate keys and is refused. A caller-supplied anchor names the intended cross-source identity; matching unique keys does not prove lineage if independently manufactured ID schemes happen to collide. A persistent DCC sample ID, when available, is preferable to surface/object ID alone.

For exact round trips from a single unmodified original, extract disjoint channel lists with `extract_deep_channels` and retain the same unique anchor channels in every extraction. Preserve the same color-metadata policy on each so their declared part-wide metadata agrees. The join accepts 2–8 registered deep inputs (explicit `part_index` for multipart), at most 256 distinct native output channels and 1–8 unique anchor names. Anchor channels appear exactly once in the output, from the primary. Other duplicate channel **names** are refused even if their values might happen to agree; use explicit disjoint extraction first instead of guessing which value to keep. Channel names, types, pLinear flags, exact original retained bytes, per-pixel membership and primary sample order are preserved. The result may carry utility-only or mixed beauty/utility channels; optical operators still require explicitly routed beauty and independently valid physical sample values.

```json
{"inputs":[{"source_path":"shot.exr","part_index":0},{"source_path":"shot.exr","part_index":1}],"anchors":["sample.ID","Z","ZBack"],"allow_reorder":true,"metadata_keys":["studio.sampleDictionary"],"path":"reassembled.exr"}
```

All registered data/display windows and known camera, aspect, view, frame-label and color metadata must agree **including absence**. This is deliberately stronger than optical merge; no union/padding or unknown time-label substitution occurs. Explicit custom metadata keys must be present with byte-identical type/value in every input. The same native raw-output header policy applies, and unknown custom references are not interpreted. Every selected source count table and byte payload must be consumed exactly and each file remains stable until the output is staged and published. Mismatched counts, missing key, changed native anchor bits/types, duplicate keys, conflicting metadata and resource-limit failures preserve the prior output. Status reports actual source/channel mappings, original and output counts, anchor names, whether reordering was authorized and the actual number of reordered pixels, input-pixels and relocated samples.

All validated chunk/sample/decoded-byte budgets are **aggregate** over the inputs, not multiplied by source count, including validation of unselected multipart siblings. The operation caps aggregate validated chunks at 262,144, selected raw sample bytes at 16 GiB and original sample×anchor contributions at 256M. Exact key sets/maps are limited by 4,096 samples per pixel and the 8-anchor width (maximum 32 bytes per key); one-sample pixels avoid map allocations. All retained input tile strips, decoded native planes, output strip and per-row key/output scratch are admitted together under the same session/process memory limits. Genuine native scanline or one-level tiled outputs use the same structural limits as raw extraction. Counts/header bytes are not included in the 16 GiB raw-sample byte bound and are separately constrained.

## Adjust deep fog or matte density without losing sample identity

A deep compositing grade may need to thin a renderer's fog or strengthen a deep set matte without flattening the shot or deleting per-sample IDs. `remap_deep_density` changes an explicitly declared scalar opacity and associated scene-linear RGB source contribution(s), retaining **all original sample lists, depths, native IDs and unedited utility/AOV channel bits**. This is a homogeneous optical-density adjustment: for a nonnegative finite multiplier d (0 to 64), the original extinction transmittance `T=1-A` becomes `T^d`. New opacity is `A'=1-(1-A)^d`. For 0<A<1, associated radiance is multiplied by `A'/A`, retaining the original homogeneous source radiance function rather than multiplying premultiplied color and alpha by an arbitrary common constant. Use float64 log1p/expm1 to avoid tiny-opacity cancellation. At A=0, pure additive emission scales by d (the continuous zero-extinction limit of the factor). At exactly A=1, d>0 leaves the defined opaque homogeneous limit opaque. At d=0, extinction and selected emitted RGB become zero, **but the sample, its depth/ID, and every unedited channel are still present** so raw correspondence is not lost. No display, gamma, tone or transfer transform is applied.

```json
{"source_path":"fog.exr","path":"thinner_fog.exr","opacity_channel":"A","color_passes":[{"r":"R","g":"G","b":"B"}],"density_scale":0.5,"tile_size":[64,64]}
```

Default `scope:"volumes_only"` affects true intervals with finite nonnegative Z and ZBack>Z; ordinary point samples (including implicit/missing ZBack) retain their original effective opacity and associated RGB values. Explicit `scope:"all_samples"` applies the same optical-thickness law to point samples as well. This is a caller-selected remapping of the points' **effective** extinction, not an inferred geometric coverage/opacity split. Use that option only when appropriate for the renderer's point semantics.

For beauty, declare 1–8 distinct associated RGB triples sharing the selected opacity. In a layered plate with multiple associated contributions, all triples using that alpha must be explicitly listed; unselected channels are intentionally left untouched and treated as independent or utility data. There is no safe automatic guess about pass associations. The selected colors must already be scene-linear; an explicitly incompatible data/display/nonlinear Color Interop ID is rejected. All selected channels must be finite HALF/FLOAT, selected alpha in [0,1], and base Z and optional ZBack finite and nonnegative. Numeric validation covers selected samples even if not changed by the volume scope. Unselected utility samples are structurally validated/copied as native bytes, not coerced, mathematically interpreted or tested for optical validity.

```json
{"source_path":"fog_aovs.exr","source_part_index":1,"path":"fog_hd.exr","opacity_channel":"A","color_passes":[{"r":"beauty.R","g":"beauty.G","b":"beauty.B"},{"r":"lighting.R","g":"lighting.G","b":"lighting.B"}],"density_scale":0.75,"metadata_keys":["studio.sampleDictionary"]}
```

For an A/Z-only holdout, declare `role:"holdout"`, omit `color_passes`, and choose the explicit opacity channel. The selected scalar matte alone is remapped, so no synthetic RGB is emitted. To avoid accidental invalid association, the operator refuses matte-only mode if obvious corresponding RGB channels are present (extract the actual matte first, or declare the associated beauty passes). Other unselected native data are retained, including sample IDs, with no claim about their optical semantics.

```json
{"source_path":"deep_matte.exr","path":"denser_matte.exr","role":"holdout","opacity_channel":"A","scope":"all_samples","density_scale":2}
```

The default output is real uncompressed deep scanlines; optionally write one-level tiles. All original channels retain their exact names, order, pLinear and native type except selected HALF color/opacity channels are promoted globally to FLOAT for a nonidentity remapping (including untouched points, represented losslessly as FLOAT). A density multiplier of exactly 1 is a true native-byte identity after selected physical validation, without promotion. Finite FLOAT optical remapping rounds once to FLOAT; nonfinite/overflow is an error. Z/ZBack are never normalized, clipped or replaced by this operator. Exact registration and source color-space declarations remain; optional explicit custom metadata keys use the raw extraction policy. Structural header fields are rebuilt without copying deep-image-state or ACES-container claims.

The operation streams original native sample planes, replacing only explicitly selected planes. Input/output strip, promoted output bytes and selected-plane scratch are admitted together under the same bounded memory plan, with output raw chunk and total sample-byte bounds checked after promotion. Original input sample counts, exact native structure, sample order and file stability are verified before publication. Result reports total/volume/point/remapped counts, edited channels, promoted channels and unchanged native channel count. No sample correspondence re-inference is needed: the original sample-ID/depth anchors can be used by `join_deep_channels` to reassemble auxiliary passes after density grading. This is not a heterogeneous volume simulation, depth-dependent opacity transfer, or arbitrary nonlinear deep grade.

## Original-sample visibility and editable contribution mattes

`annotate_deep_visibility` adds a **new FLOAT utility channel** containing the scalar contribution weight for each original sample of a selected deep plate. It optionally adds a second FLOAT channel containing that sample's visible-alpha contribution. This makes it possible to derive object/instance mattes by summing contributions for the actual original sample IDs, or isolate separately associated lighting contributions, without replacing original depths, opacity, AOVs or IDs, splitting/collapsing intervals, sorting original records, or pretending a flat mask is deep data.

```json
{"source_path":"character_and_fog.exr","source_part_index":0,"path":"character_visibility.exr","opacity_channel":"A","visibility_channel":"vis.weight","visible_alpha_channel":"vis.alpha","holdout":{"source_path":"environment_matte.exr","opacity_channel":"coverage.A"},"metadata_keys":["studio.sampleDictionary"],"tile_size":[64,64]}
```

With no holdout, all original samples of the primary plate mutually extinguish one another. With a holdout, its selected alpha and physical Z/ZBack contribute only extinction, not radiance or visible beauty alpha. The primary's registered data window is unchanged. Both plates' declared display window, aspect, camera, view and mutually present time code must agree; their data windows may be shifted or disjoint. Absolute EXR pixel coordinates establish correspondence. A matte pixel outside the primary does not create new beauty samples; every selected matte alpha/depth in the file, including outside the primary raster, is still validated. Incompatible camera/raster or depth conventions must be corrected in the inputs first; absent metadata cannot establish correspondence. Depth must use the same nonnegative physical convention and units (not nonlinear device depth).

**Weight, not opacity replacement.** Write `W_i` for the new coefficient, `A_i` for original alpha, and `C_i` for any original associated scene-linear RGB contribution with that alpha. The mathematically visible RGB and beauty alpha are `sum_i W_i * C_i` and `sum_i W_i * A_i`. The optional visible-alpha channel already contains `W_i * A_i`; simply sum those values across the corresponding samples, or across the chosen ID subset for an object contribution matte. Do not multiply by original alpha again and do not feed these values back through an OVER/flatten operation; that would extinguish contributions twice. The coefficient is not a normalized object label, point coverage inference, a sample's intrinsic opacity, a depth-independent blur, or a physical shadow/lighting solution. It is specific to the input stack's camera ray and optical state. Recompute after edits that affect sample opacity, depth or topology. It applies only to associated radiance passes sharing the declared opacity and to that opacity's contribution; do not apply it to arbitrary normal, motion, unassociated RGB, unrelated alpha, or ID values themselves.

The exact model uses the engine's single simultaneous optical-depth endpoint sweep. For a finite homogeneous sample with `0<A_i<1`, `tau_i=-ln(1-A_i)`. On an overlapping elementary interval with fraction `f_i` of that original sample and total optical depth `q`, the sample weight increment is `T_before * (tau_i/A_i) * f_i * [-expm1(-q)/q]`. For alpha-zero emission use `f_i` by continuous limit; there may be visible signed RGB despite zero visible-alpha contribution. Coincident point samples use the same finite optical mixture with fraction 1. Exact alpha-one samples retain the compositor's defined opaque limiting rule: concurrent opaque samples share equal contribution; a concurrent opaque holdout contributes no visible beauty and participates in the denominator. A point at an interval's front precedes that volume. All accumulation and attenuation are FLOAT64 internally; new channels round to FLOAT32 only on output. Stored weights are bounded [0,1] (including zero/one from output quantization); summing stored weights times source RGB reconstructs the optical flatten up to FLOAT32 coefficient/alpha rounding, possibly including underflow for extreme optical depth. The optional visible alpha is computed from the unrounded coefficient before FLOAT32 storage. Original RGB is untouched, including signed values or NaN payloads in utility channels; only named opacity and physical depths are numerically validated. The operator cannot verify arbitrary RGB pass association or encoding.

The exact selected opacity and base Z[/ZBack] must be finite HALF/FLOAT, with alpha in [0,1]; ZBack<=Z or absent ZBack means a point. Every original native channel name/type/pLinear/sample bit and primary sample order/count is retained. The new names must be distinct from each other and all original names; nonempty ASCII letters/digits/underscore/dot/hyphen, at most 255 bytes, no reserved base R/G/B/A/Z/ZBack. They are FLOAT with pLinear true. The usual structural header rebuilding and explicit custom metadata policy applies, not automatic copying of arbitrary metadata. Output is uncompressed deep scanlines or ONE_LEVEL tiles. Both source and matte payloads are bounded by aggregate raw-sample-byte (16 GiB), session sample count and chunk checks, the 4,096 combined original-samples per overlapping pixel bound and 256M charged overlap/point work budget. Retained strips and exact row scratch must fit the session/process memory bounds. On malformed selected values, duplicates/collisions, resource errors or input changes the previous output is preserved by staged publication.

Independent proof: `visibility.exr` is SDK-authored mixed tiled/scanline, genuinely shifted matte and native UINT IDs, HALF/FLOAT utility payloads. Run `annotate_deep_visibility` with primary part 0, `opacity_channel:"A"`, `visibility_channel:"vis.weight"`, `visible_alpha_channel:"vis.alpha"`, `metadata_keys:["studio.sampleDictionary"]` to `self.exr`; repeat adding `holdout:{"source_path":"visibility.exr","part_index":1,"opacity_channel":"A"}` and `tile_size:[3,2]` to `held.exr`. Then run `python tools/validation/deep_reference.py --verify-visibility <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep/visibility.exr`. The independent SDK checks the exact original native sample bits/order, and direct per-sample depth quadrature of total raw-ray transmittance (not the engine's bin-splitting loop), opaque tie limits and shifted registration. Native tests also validate reconstructed associated RGBA against actual engine flatten/holdout and rejected malformed matte samples outside the primary raster. This is a defined optical contribution operation, not a claim of arbitrary deep-renderer parity or a measured performance superiority.

## Render exact deep object or instance contribution mattes

`render_deep_id_mattes` computes one or several ordinary **named scalar FLOAT coverage AOVs** from original deep sample identities. Pick the exact renderer-supplied ID channel and explicitly declare its native domain. Every original sample, even one whose ID is not selected, contributes the same optical extinction as the full beauty. An optional registered deep holdout contributes extinction only. For a selected group of IDs the coverage value at each registered primary pixel is

`mask(group) = sum(original_i with ID_i in group) W_i * A_i`

where `W_i` is the same simultaneous visibility coefficient defined above and `A_i` is the selected original effective opacity. The engine computes the weights from the live original deep data and holdout in one joint pass. It doesn't read or trust a previously saved visibility AOV after a density/depth/coverage change. Original ID words are never averaged, interpolated, color-converted, normalized or used as alpha. A repeated ID on two original samples is valid, and both contributions sum; alpha-zero emission may be visible RGB but contributes zero coverage. Selecting all identities gives the optical compositor's visible beauty alpha up to FLOAT32 output rounding, including when an opaque concurrent holdout shares extinction. This is a camera-ray contribution matte, not a geometric silhouette or a new lighting/shadow solution.

```json
{"source_path":"shot_deep.exr","source_part_index":0,"path":"shot_mattes.exr","opacity_channel":"A","id_channel":"object.ID","id_domain":"uint32","groups":[{"channel":"character.mask","ids":["0xffffffff","0x01000001"]},{"channel":"props.mask","ids":["0xdeadbeef"]}],"holdout":{"source_path":"set_deep.exr","opacity_channel":"A"}}
```

* `id_domain:"uint32"` requires an actual UINT channel, while `id_domain:"float32_bits"` requires an actual FLOAT channel interpreted **only as an opaque 32-bit word**. The selection uses fixed `0x` plus eight hexadecimal digits, e.g. `0x0000002a` for UINT 42. For FLOAT bit-encoded renderer labels, use the exact source bits rather than re-parsing a decimal float; `0x80000000` and `0x00000000` are distinct labels, as are distinct NaN payloads, infinity or arbitrary bit patterns. This operator does not implicitly understand a Cryptomatte manifest, renderer ID names, float numerical IDs, HALF identifiers, or hash one representation into another. Do not select optical depth or opacity as an identity channel. The caller must know that the selected primary channel actually represents a categorical ID.
* For a 64-bit renderer ID stored as **two UINT channels**, set `id_domain:"uint64_pair"`, `id_channel:"id.low"`, and `id_high_channel:"id.high"` (use the actual channel names). Supply exactly **16** hexadecimal digits per ID, e.g. `"0x80000001ffffffff"`. The high word comes first in this hex string. Neither channel name order nor native channel-table order determines significance. Both channels must exist on the same sample, be distinct native UINTs and not overlap selected optical roles. Single-word domains reject a high channel; specifying a 64-bit value as a JSON number is not supported. The paired form applies identically to `mask_deep_ids` keep/remove.

* Define 1–32 distinct output channel names and 1–256 explicit IDs per group (at most 4,096 total memberships). Exact duplicate words inside a group are rejected, even with different letter case. The same ID may intentionally belong to multiple groups; every group is a union of selections, and separate overlapping groups must **not** be added as if disjoint. Missing selected IDs produce zero coverage rather than an invented match. Output channel names are printable ASCII letters/digits/dot/underscore/hyphen, at most 255 bytes. `A` is permitted for conventional alpha routing; arbitrary descriptive names keep multiple coverage AOVs together in one file.
* Output is **flat**, genuinely uncompressed scanline OpenEXR (not deep), with one native FLOAT pLinear data channel per group, registered primary data/display windows and camera/aspect/view/time metadata. Source files are not edited; use `annotate_deep_visibility` if you need a new native deep file retaining original sample lists with explicit visibility weights. This flat file contains a `kimoDeepIdMatte` JSON string attribute identifying the exact native domain, ID lists, optical alpha/holdout routing and model. Original color tags are removed and `colorInteropID:"data"` written; explicitly requested nonstructural custom metadata may be copied without interpreting it, except it cannot override the generated manifest. To use a named matte in a conventional grayscale layer, route the same channel to RGB via `extract_exr_channels` with `part_index:0` and `domain:"data"`; the existing engine can then consume a raw matte without applying color conversion.
* The output represents original associated-alpha contribution; no additional multiplication by alpha or OVER compositing of the selected data AOV is necessary. An isolated object that cannot be seen through an opaque occluder has zero visible coverage, not its unoccluded silhouette. The same physical model, explicit camera/depth convention, shifted matte registration, full selected alpha/depth validation, aggregate input bytes/chunks/sample limits and staged publication apply as for visibility annotation. Reader selects only needed native channels after checking original raw layout; every selected matte row, including outside primary, is validated. A row-streamed named FLOAT writer avoids frame-wide group arrays and caps raw flat sample bytes at 16 GiB. Group calculations use compensated FLOAT64 accumulation and round once per output pixel/channel. Combined 4,096-sample pixel limit and shared 256M overlap/identity lookup/membership-contribution work budget are enforced under session/process memory limits.

Independent proof: `id_mattes.exr` is SDK-authored with genuine native UINT and FLOAT-bit categorical IDs (including different signed-zero and NaN payload labels), overlapping volumes, opaque ties, alpha-zero emission, tiny alpha, shifted holdout and repeated IDs. Example exact groups and SDK integration recipes are `ID_UINT_GROUPS` and `ID_FLOAT_GROUPS` in `tools/validation/deep_reference.py`. Render UINT groups for part 0 from `object.ID` / `uint32` to `uint.exr`; repeat with registered holdout part 1 `opacity_channel:"A"` to `uint_held.exr`; render FLOAT groups from `object.floatBits` / `float32_bits` with the holdout to `float_held.exr`. Run `python tools/validation/deep_reference.py --verify-id-mattes <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep/id_mattes.exr`. The official SDK decodes real flat named AOVs and independently integrates original visibility per sample using depth quadrature, selects exact raw words and sums group contributions. Native tests additionally check original source bytes unchanged, actual deep contribution and optical beauty-alpha reconstruction, actual named raw-data channel extraction, ID-domain/duplicate/group errors and transactional admission. Native Scene3D/USD authoring does not yet render actual deep samples; external registered deep-capable renderer output is required for this workflow.

## Break a complete original deep stack into visible contribution AOVs

A shot compositor often needs separate post-occlusion radiation and coverage for every original plate (character, set, atmosphere, effects), not a single irreversibly merged RGBA. `render_deep_stack_contributions` uses **one joint optical-depth sweep of up to 16 original registered inputs** (at least one beauty, optional pure-extinction holdouts), with explicit per-input labels, and writes real named flat FLOAT contribution AOVs. For each beauty input `label`, channels `label.R/G/B/A` are that original plate's visible associated scene-linear RGB and visible beauty-opacity contribution through the entire original stack. For each holdout only `label.A` is written, measuring that holdout's own absorbed ray opacity contribution; it emits no RGB and does not count toward beauty alpha. A separate FLOAT scalar `ray.T` (user-renamable) is the optical transmittance left after **all** original samples. Optional ordinary root `R/G/B/A` (default `include_total:true`) gives the same final associated beauty as a one-pass optical flatten with no intermediate deep writes.

```json
{"plates":[{"label":"character","source_path":"shot.exr","part_index":0},{"label":"fog","source_path":"shot.exr","part_index":1,"channels":{"r":"fog.R","g":"fog.G","b":"fog.B","a":"fog.A"}}],"holdouts":[{"label":"set","source_path":"matte.exr","channels":{"a":"coverage.A"}}],"path":"shot_contributions.exr","include_total":true,"transmittance_channel":"ray.T"}
```

All original samples participate simultaneously in extinction even if their beauty radiance is zero. Each original plate's contribution is a sum of the established per-sample coefficient `W_i` times original associated RGBA, with holdout RGB identically zero and holdout alpha accumulated separately. The `W_i` formula and coincident/opaque/alpha-zero limits are exactly those of the original-sample visibility operation. In exact arithmetic:

* `total RGB = sum(beauty[label].RGB)` and `total A = sum(beauty[label].A)`;
* `ray.T + sum(all beauty and holdout AOV alphas) = 1`;
* a holdout-only ray has zero beauty RGBA but nonzero holdout absorbed opacity; a purely emissive zero-alpha ray can have signed HDR RGB with zero coverage; a completely empty ray has `ray.T=1`.

Each plate's original associated signed radiance is accumulated in FLOAT64 with compensated sums and rounded once at the actual FLOAT32 output boundaries. There is no normalization, averaging of distinct plate labels, pairwise-repeated opaque merging, remapping to display values, or flattening an ID. The ordinary total (if requested) is accumulated with the exact native optical `Flat` bin accumulator during the same sweep, independently of the per-plate sums. Never reconstruct the total from rounded separate plate AOVs when exact native beauty is required. FLOAT32 coefficient/radiance rounding and underflow may lose a small absolute contribution, and cross-plate cancellation of enormous opposite-signed radiance can turn that into a large relative discrepancy (even a representable result of 1 becoming 0 when adding the two stored channel values ±FLOAT32_MAX). The native total retains the same compensated cancellation behavior as the original one-pass flatten, without rerendering the stack. If one requested per-layer channel or the optional total cannot fit finite FLOAT32, the command fails closed and does not clip HDR. A user who wants only independently representable passes may explicitly omit the total. The attribution is specific to this exact stack; it must be recomputed after changing opacity, depth, geometry or input membership. Summing a subset removes that plate's already visible contribution **without** revealing other sources previously occluded by it; arbitrary re-compositing with OVER would extinguish twice. This is not an editable deep replacement, independent intrinsic-color grade, spectral transmittance or arbitrary relighting.

Inputs obey the original deep stack contract (same display window, pixel aspect, camera, view, depth convention and matching defined time code, matching beauty color declarations; holdout color declarations do not affect extinction). Explicitly data/display/nonlinear beauty Color Interop IDs are rejected. A matching arbitrarily named explicit `lin_<basis>_scene` tag is allowed without gamut conversion. Recognized standard scene-linear OCIO/OIIO aliases must agree with any Color Interop ID, each other, and any recognized standard basis's declared chromaticities; an unknown or ambiguous config alias (e.g. `Linear`) must be explicitly normalized by the caller before this profile. An explicit ACES container flag cannot conflict with the declared basis, and declared white luminance must be positive. Untagged inputs must already be associated scene-linear beauty. These extra checks apply to the new contribution AOV profile, not a silent change to legacy optical flatten/merge. Coordinate correspondence is absolute, no resampling; output data window is the registered union of all selected plates, including overscan and holdout-only regions. Source sample lists/order/native bits and original files are not changed; output is FLAT contribution AOVs, not deep. Explicit labels must be unique, 1–253 ASCII letters/digits/underscore/dot/hyphen, and derived AOV names may not conflict. The transmittance channel name must be distinct and must not be one of the standard `R/G/B/A` channels. Beauty RGB channels retain the common declared scene-linear metadata and pLinear false; coverage and transmittance channels are FLOAT pLinear true data. The reconstructed flat header inherits recognized registration/color metadata and embeds a `kimoDeepStackContributions` JSON attribute describing actual selected parts, layer labels/routes/roles and output names, without source paths. Arbitrary custom deep attributes are not copied. Use explicit named-channel routing for these AOVs; when mapping only coverage or residual T to Kimo’s `extract_exr_channels`, select `domain:"data"` rather than a color transform. A deep contribution RGB AOV with nonzero radiance at zero coverage is legal associated data. Kimo’s ordinary straight-RGBA EXR extraction and registered beauty import explicitly refuse unassociating that case rather than silently discarding original emission. Preserve its associated EXR or route separate signed radiance and scalar coverage to an explicitly additive workflow; never falsely label it a conventional straight RGBA layer. Native Scene3D flat Z/coverage/normal and shadow plate profiles are distinct, not substitutes for original deep samples.

The same bounded original stack reader and row admission are shared with `merge_deep_stack` / `flatten_deep_stack`: aggregate declared selected bytes (16 GiB), sample count, validated chunks (262,144 including sibling chunk headers), union pixel/visit budget, combined 4,096 original samples per pixel and 256M charged overlap/attribution work units. The named FLOAT writer is shared with ID matte rendering, consumes only one raster row of channels at a time, bounds aggregate output raw bytes at 16 GiB, and independently validates finite values and complete rows. Inputs are checked stable before final staged publication; malformed samples, invalid routes/labels, registration/memory/byte/sample/work limits or output overflow leave any prior output untouched. No weakening of the raw-parser admission tests or memory security contract.

Independent proof: `contribution_stack.exr` is official SDK-authored with five original mixed tiled/scanline plates, explicitly routed alternate beauty/holdout names, shifted windows, a three-beauty plus concurrent holdout opaque tie, pure emission, extinction-only overscan, empty pixels, and overlapping homogeneous slabs. The input arrays/labels/origins are `CONTRIB_GRIDS`, `CONTRIB_LABELS`, `CONTRIB_ORIGINS` in `tools/validation/deep_reference.py`. Run `render_deep_stack_contributions` with beauty parts 0,1,2 labels `character`, `fill`, `emission`; part 1 channels `comp.R/G/B/A`; holdout parts 3,4 labels `foreground`,`set`; part 4 opacity `matte.A`; default `ray.T` to `breakdown.exr`. Repeat with `include_total:false` to `passes_only.exr`. Then `python tools/validation/deep_reference.py --verify-contributions <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep/contribution_stack.exr` independently decodes the named FLOAT EXR, integrates each original layer separately against the entire raw ray by direct depth quadrature, compares RGB/opacity and physical residual transmittance, metadata and shifted union. Native tests also compare actual `flatten_deep_stack`, 16-layer opaque multiplicity boundary, and fail-closed finite output overflow. A separate SDK-authored `contribution_cancel.exr` fixture has original alpha-zero emission samples `+FLOAT32_MAX`, `+1`, `-FLOAT32_MAX` at distinct depths in two original plates. Render parts 0/1 labelled `positive` and `negative` with total enabled to `cancel.exr`, then run `python tools/validation/deep_reference.py --verify-contribution-cancel <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep/contribution_cancel.exr`. The SDK independently sums the original signed values with `math.fsum`; root `R=1` must remain exact while the two separate FLOAT contribution AOVs necessarily round to opposite maximum values. Native Scene3D still does not emit original deep plates; deep-capable external renderer output is required.

## Optically isolate or remove original deep sample identities (still editable deep)

`mask_deep_ids` is a native deep edit, not a flat visible-coverage extraction. Choose explicit original categorical ID words, and choose `mode:"keep"` (mute all other IDs) or `mode:"remove"` (mute matching IDs). It sets the selected scalar effective opacity and every declared associated RGB component on those **muted original samples** to their native all-zero word. This removes both their own emitted radiance and their extinction from subsequent optical composition. All original sample lists, depths and IDs remain in the new deep file. Unmuted samples keep **every original native word bit-for-bit**, including original FLOAT/HALF types, signed zero and arbitrary native utility NaN payloads. Muted samples retain every other native channel's bits. FLOAT and HALF both exactly represent +0, so no channel promotion or rounding of unmuted values occurs. Original source files are untouched; output is genuinely deep uncompressed scanline or one-level tiled EXR, not a depth-painted flattened layer.

```json
{"source_path":"shot_deep.exr","source_part_index":0,"path":"selected_character.exr","id_channel":"object.ID","id_domain":"uint32","ids":["0xffffffff","0x01000001"],"mode":"keep","opacity_channel":"A","color_passes":[{"r":"R","g":"G","b":"B"},{"r":"lighting.R","g":"lighting.G","b":"lighting.B"}],"tile_size":[64,64]}
```

* Use explicit `id_domain:"uint32"` for native UINT categorical labels or `id_domain:"float32_bits"` for renderer-supplied opaque FLOAT-word labels. For these single-word domains IDs must be distinct `0x` plus eight hexadecimal digits (1–4,096 words), matched to raw native bits exactly, with no numerical FLOAT comparison, no implicit name/hash lookup, no inferred coverage weighting. Different signed-zero or NaN payload words are different IDs. Duplicate words, even using different hex letter case, are rejected. The selected ID channel cannot be selected opacity, selected associated radiance or either physical depth. A selected absent ID is a valid result: removal matching zero original samples leaves every native sample word unchanged, while keeping an entirely absent group produces a zero-optical-contribution result with all original IDs/depths still present. Actual matched/muted/unmuted counts are reported.
* Beauty requires 1–8 explicitly declared associated scene-linear RGB triples sharing the selected opacity, with distinct FLOAT/HALF components, and the stricter contribution scene-linear metadata contract (no known contradictory, ambiguous or nonlinear declarations). If the selected opacity is `A` or a named `prefix.A`, all existing obvious corresponding `R/G/B` or `prefix.R/G/B` components must be declared before opacity can be muted. Every other RGB pass sharing that alpha must also be listed explicitly; arbitrary pass associations are not inferred. An unedited conventional `R/G/B` or `prefix.R/G/B` component with no distinct matching FLOAT/HALF alpha is ambiguous and must either be included in the associated triples or explicitly listed in `independent_color_channels` (1–256 categorical caller declarations, no duplicates) as truly independent/utility. This catches accidentally omitted layered radiance passes without muting normal/data channels by guesswork. An existing different corresponding FLOAT/HALF alpha allows that independent pass to stay intact only if that exact channel is not explicitly assigned as a native ID, physical depth or any selected edited optical component; the obvious selected-opacity corresponding RGB cannot be declared independent to evade validation. Explicitly declared independent words remain native untouched, not reinterpreted. Other non-color-named native channels are treated as independent or utility bits. For a true alpha-only holdout, set `role:"holdout"`, omit RGB triples, and select the matte opacity; apparent corresponding RGB passes are refused. All selected optical values (opacity in [0,1], finite associated RGB including legal signed zero-alpha emission, finite nonnegative Z/ZBack) must be valid on **every** original sample even if it will be muted, so a malformed sample cannot be hidden by selection. Optional/missing ZBack or ZBack<=Z retains ordinary point semantics.
* This is deliberately different from `render_deep_id_mattes`, which reports the **visible** contribution of selected identities through the unchanged original stack. Muting a foreground occluder removes its extinction, so a later deep merge/flatten may reveal a previously hidden **original retained sample** that is actually present, including alpha-zero additive emission. It never recovers surfaces or samples the renderer did not record. Kept samples do not retain their old visible weights; recompute any optical visibility/coverage/lighting utility AOV that depends on the changed stack. All unselected native data bits are retained, not semantically recomputed. Muted samples still have their original depth/ID records, so depth/identity-only structural tools may report them; this is optical muting, not physical sample deletion or a claimed object reconstruction. Keep the original source for any future undo/recovery of muted values.
* Output header retains the common registered primary windows and known metadata under the raw writer policy, plus explicitly requested allowed custom attributes. The native `kimoDeepIdMask` JSON attribute records exact source part, ID domain, mode/IDs, optical roles and selected RGB passes. It cannot be replaced by copied custom metadata. Source and total raw decoded bytes (16 GiB), per-pixel/row/tile/aggregate selected samples, row-strip memory/live limits, and 256M charged ID lookup/validation/zero-write work units are bounded under the same staged density writer/reader. Muted words are updated in place on one decoded row without an extra transformed sample array. No partial publication on malformed input, invalid domain/association, work/memory refusal or source stamp change. Legacy `remap_deep_density` behavior remains intact.

Independent proof uses the same SDK-authored `id_mattes.exr` native UINT and FLOAT-bit labels, mixed HALF/FLOAT selected colors, utility NaN payloads, explicit repeated IDs and overlapping optics; `density.exr` part 1 provides a real alpha-only HALF-opacity holdout. With beauty part 0 and opacity `A`, both explicit triples `R/G/B` and `lighting.R/G/B`, and `metadata_keys:["studio.sampleDictionary"]`, produce `keep_uint.exr` (`mode:"keep"`, `id_channel:"object.ID"`, `id_domain:"uint32"`, IDs `["0xffffffff"]`, `tile_size:[3,2]`), `remove_float.exr` (mode remove, `object.floatBits`, float32_bits, IDs `["0x80000000","0x7fc01234"]`, scanlines), `absent_remove.exr` and `absent_keep.exr` (object.ID / uint32 / `["0x12345678"]`, respective mode, latter `[3,2]` tiles). For `holdout_half.exr` use `density.exr` part 1, mode remove, ID `sample.ID` uint32 `["0xdeadbeef"]`, role holdout, opacity `A`, same metadata keys and tile size. For `independent_kept.exr` use `id_mask_independent.exr` part 0, mode remove, `object.ID` uint32 `["0xffffffff"]`, the same two associated triples and opacity, explicitly `independent_color_channels:["normal.R","normal.G","normal.B"]`, scanlines. This genuine SDK fixture also has a separate `aux.R/G/B/A` pass with its own alpha and an independent signed-normal HALF negative-zero word; verify these remain exact in muted samples. Route actual associated RGB flatten of the first, second and absent-keep outputs to `keep_flat.exr`, `remove_flat.exr`, `absent_keep_flat.exr`; the first lighting triple to `keep_lighting_flat.exr`. Run `python tools/validation/deep_reference.py --verify-id-mask <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep/id_mattes.exr --matte-source crates/kimo-core/tests/fixtures/deep/density.exr`. The official SDK checks every output original word, pLinear/type/list/order, exact muted native +0, distinct signed-zero/NaN identity matching, absent-ID semantics and actual flattened sample values. Native tests additionally demonstrate previously occluded but originally rendered additive emission now visible, invalid selected RGB/alpha/depth refusal even when the sample would be muted, explicit associated channel/identity-typing refusals and unchanged prior publication. Native Scene3D authoring still does not render true original deep sample lists; this is an external-input workflow.

## Lossless compressed native deep output

For large studio plates, every command that emits a native deep file now accepts `compression:"zips"`: `merge_deep_exr`, `merge_deep_stack`, `subset_deep_exr` (beauty and alpha-only holdout), `convert_deep_color`, `extract_deep_channels`, `join_deep_channels`, `remap_deep_density`, `annotate_deep_visibility`, and `mask_deep_ids`. Omit the key or select `"none"` to keep the original streaming uncompressed writer. The report returns the selected output compression. This option never changes the operation's sample interpretation, actual native channel types, ordering, associated radiance/opacity semantics, registration or custom metadata policy. A genuinely raw/native operation remains bit-exact even for native UINT IDs, FLOAT/HALF signed zeros, NaN payload utility words and finite scene-linear HDR. Optical operations still have their own documented arithmetic and FLOAT32 storage contract; compression itself causes no quantization. Flat outputs retain their existing uncompressed profiles; asking for this new option on a flat-only command is rejected.

```json
{"source_path":"shot_deep.exr","source_part_index":0,"path":"shot_packed.exr","compression":"zips","tile_size":[64,64],"metadata_keys":["studio.sampleDictionary"]}
```

Each scanline or real tile separately encodes its cumulative sample-count table and its native sample data using OpenEXR ZIPS byte shuffle, predictor and zlib stream. Compression is **lossless** and uses a raw-byte fallback for any block not strictly smaller than its own original bytes, exactly corresponding to the OpenEXR equal-size fallback convention. Empty sample blocks are stored with size zero. ZIPS tile count tables always use clipped real width/height (even when the count block falls back to raw); the default NONE profile keeps deterministic nominal tile count padding. The native logical row/channel/sample layout is unchanged; no file-wide temporary sample array, no external codec process, no new runtime SDK dependency and no guessed optical AOV treatment. Within a fixed implementation/build the writer emits deterministic block order and bytes; compressed streams need not have identical bytes to a different SDK/version to decode identically. ZIPS is not the 16-row flat ZIP compression type, DWA, or an approximation.

The shared encoder admits each actual count/payload block (at most 4 MiB count bytes and 128 MiB decoded sample bytes, subject to existing tighter admission limits), includes both raw/reordered/bounded-packed blocks and fixed compressor overhead in the temporary memory budget, accounts for the current writer row/strip and actual process/session live memory, and uses a fixed output buffer that cannot grow on incompressible input. Previous deep parser count, chunk, aggregate sample/decoded-byte, exact bounded compressed decode and offset validation remain intact. Staged publication leaves any previous file untouched on unsupported codec, encoding/allocation failure or malformed input. ZIPS is optional because compression costs CPU and incompressible plates need little/no disk reduction; individual blocks may still occupy raw bytes.

Independent proof: `zips_output.exr` is authored using the official OpenEXR SDK and contains two identical native UINT/HALF/FLOAT utility parts (NONE scanlines, ZIPS one-level tiles), with a strongly repetitive band, high-entropy native ID band, true empty pixels, separate signed-zero/NaN/subnormal utility bit patterns and a one-pixel final edge tile. Use `extract_deep_channels` with `source_part_index:0`, `preserve_color_metadata:true`, `metadata_keys:["studio.sampleDictionary"]` to produce `scan_none.exr` and `scan_zips.exr` with respective codecs; select part 1 with ZIPS and `tile_size:[32,2]` for `tile_zips.exr`; select part 0 with ZIPS, same tile size and `channels:["object.ID"]` for `tile_ids.exr`. Run `python tools/validation/deep_reference.py --verify-zips-output <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep/zips_output.exr`. The independent SDK reads every original and output native word/type/order/registration, and a separate Python zlib/EXR predictor oracle reads actual chunk headers and proves compressed/raw-fallback count and sample blocks, including empty payloads and clipped edge counts. Native tests additionally normalize every supported deep-output operation's NONE and ZIPS versions back to NONE and compare exact whole-file bytes, test deterministic writes, codec/refusal and checksum corruption with prior output preservation, and bound compressor scratch before allocation. No unverified claim of lossy file-size gains or reconstruction of missing samples.

## Assemble original native parts into one real multipart deep EXR

`assemble_deep_parts` packages 2–16 distinct, explicitly selected native deep parts into a single actual multipart OpenEXR container. This is **not** an optical merge, channel join by sample ID, flat multi-layer image, color conversion or recompression. Each original part remains an independent named deep part in the exact requested output order. It keeps its original data window, complete native channel declaration (including UINT/HALF/FLOAT, names, pLinear and sampling), original one-level tiled or scanline storage, tile size and NONE/RLE/ZIPS compression. Every originally stored compressed/raw cumulative-count and sample payload byte is copied **exactly** after decoding and validating those same bytes from the original source. All sample counts, original possibly unsorted per-pixel sample order and every native ID/utility/radiance word remain unchanged, including raw fallback blocks, SDK count padding and NaN/signed-zero utility payloads. There is no hidden intermediate decode-to-RGBA transformation. Header names/offsets and multipart part prefixes are new, and physical chunk order is normalized to increasing Y; it is not a byte-for-byte clone of the whole original file.

```json
{"parts":[{"name":"shot.beauty","source_path":"character.exr","part_index":1,"metadata_keys":["studio.sampleDictionary"]},{"name":"holdout","source_path":"set.exr"},{"name":"sample utility IDs","source_path":"utilities.exr","part_index":2}],"path":"shot_combined.exr"}
```

* Each input is a whole selected deep part. A multipart source requires its explicit file-order `part_index`; a single-part source defaults to 0. The selected source must actually be deep; flat multipart siblings are supported only in the input and are not copied. Exact unique output names must be nonempty printable strings of at most 255 UTF-8 bytes; duplicate source part selection, output names, malformed source, invalid path or destination aliasing any source are rejected. To change compression/tiling or choose a channel subset, first use `extract_deep_channels` (optionally lossless `compression:"zips"`); package the resulting file(s). Packing itself never recompresses and can preserve already valid RLE even though the computed-output writer only produces NONE/ZIPS.
* OpenEXR requires identical file-wide display windows and pixel aspects. Optional shared `chromaticities` and `timeCode` must also agree byte-for-byte by default, including defined/missing status, using their effective values after standard within-source multipart inheritance. If every defined value agrees, explicitly setting `inherit_missing_shared_metadata:true` permits those missing tags to inherit that one defined file-wide value; conflicting defined declarations always fail. The report names additional output-level tags actually inherited by each output part. This option requires the caller's knowledge that the common metadata is appropriate; propagation does not prove that unknown source primaries or frame labels were correct. Data windows may differ, per-part declared color IDs/white luminance/adopted neutral, camera matrices, view and screen window remain independent, and only the standard file-wide fields are constrained. Packaging registered or unregistered independent cameras/plates does not assert optical registration or infer a common physical depth convention. Each source may retain its `colorInteropID:"data"` even where a separately authorized common chromaticities tag is inherited.
* Recognized camera/color/frame metadata and requested permitted nonstructural custom attributes are retained per part, not arbitrary unrequested attrs. Existing `deepImageState`, `acesImageContainerFlag` and unsupported structural flags are not copied as certification of the new container. Original stored sample bytes are interpreted opaquely, so there is no selected numeric RGBA/alpha/depth admissibility claim; use the ordinary explicit optical tools separately. Original source files are untouched. Reopen any output part using existing explicit part selection in `extract_deep_channels`, optical merge/flatten, ID masks or other native deep commands.
* Every source's complete header/offset/chunk addressing is checked under the existing SDK-compatible reader; the actually selected original packed count/sample bytes undergo the exact bounded count-table and NONE/RLE/ZIPS decode checks before copying. The owned byte buffers that pass validation are used directly for writing, not reread later without validation. Unselected sibling payload bytes are not decoded or packaged, so this is not a certification of all original sibling data. Full selected source sample limits include aggregate per-tile-row sample limits even though packaging doesn't allocate a stitched row. Original source file stamps are rechecked before final staged publication. This is a timestamp/length stability check, not a cryptographic full-source snapshot against an adversary preserving stamps; the actual selected packed blocks written are always the ones that were decoded and validated. Invalid selected checksum/counts, offsets/part identities, conflicting shared fields or resource refusal cannot replace a previous output.
* Aggregate bounds include up to 16 selected parts, cumulative output header ≤1 MiB/256 attributes per part, 262,144 total source chunk validations and selected output chunks, session original sample budget capped at 256M, 16 GiB selected raw decoded sample bytes and separately 16 GiB original stored count+sample payload bytes, 256M selected raster pixel visits, and existing per-part data/display dimension, per-pixel/row/tile and decoded-chunk limits. The output offset table is admitted alongside retained source tables; each operation holds at most one checked original compressed/raw chunk and bounded decoded scratch, with session/process memory and actual LIVE headroom admission. No unbounded frame-wide sample array, external process, intermediate full-file copy, original recompression or silent partial publication.

Independent proof: `raw_channels.exr` contains SDK-authored UINT/HALF/FLOAT utility parts with true ZIPS, RLE and NONE payloads, unusual native bit patterns and long names. `assemble_parts.exr` is independently SDK-authored with an unselected flat ZIP sibling, genuine NONE scanline and tiled deep parts, different signed data origins, independent camera matrices and decreasing physical chunk order. `assemble_optional.exr` and `assemble_conflict.exr` cover genuine missing/shared chromaticities and contrasting frame labels. For standard assembly, select `raw_channels.exr` part 0 name `data.zips` (custom keys `studio.sample.dictionary.long.attribute`, `studio.sampleScale`), `assemble_parts.exr` part 1 name `surface beauty` (custom key `studio.sampleDictionary`), raw part 1 name `data.rle` (custom key `studio.sample.dictionary.long.attribute`), and assemble part 2 name `volume beauty` (custom key `studio.sampleDictionary`) to `assembled.exr`. For explicit optional inheritance, select raw part 2 name `raw data` (same long custom key), `assemble_optional.exr` part 0 name `linear beauty` (custom key `studio.sampleDictionary`), with `inherit_missing_shared_metadata:true`, to `inherited.exr`. Run `python tools/validation/deep_reference.py --verify-assembly <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep`. The official SDK reopens every actual output part and compares original coordinates, true codec/type, pLinear and every native sample bit; an independent direct chunk-table/parser verifies every original compressed/raw body byte, exact chunk coordinate, correct multipart part prefixes and monotonically written global offsets. Native tests additionally round-trip each part through the actual native channel extraction, verify deterministic output, reject duplicate/wrong selected part or shared metadata, test valid-but-corrupted compressed checksum/counts, explicit optional inheritance only, and unchanged prior publication. No claim of accepting flat output parts, unselected payload integrity or optical deep merge.

## Optical and registration contract

* Supply registered plates in the **same scene-linear color space and depth units**. No color or camera conversion is inferred. Required channels: base R, G, B, A, Z. Optional ZBack. An occluder supplied to holdout may omit RGB entirely (only A, Z and optional ZBack are needed). One scalar effective opacity per sample; RGB is already associated with it. Signed colors and highlights above one are retained. No separate coverage/opacity pair, per-channel AR/AG/AB or subpixel coverage masks.
* Finite nonnegative Z is nearer at smaller values. With no ZBack, or with ZBack ≤ Z, the sample is a point at Z. Otherwise the sample fills [Z,ZBack) with constant density. OpenEXR multipart display windows and pixel aspect ratios must agree across all parts, including unselected parts. Shared optional chromaticities and timeCode are inherited from other parts of the same file when omitted in the selected header; conflicting declarations anywhere fail. The display windows of separate compositing inputs must be identical; a single-input flatten preserves its exact data window. Merge and holdout output the **union of the registered data windows**, including signed origins and overscan. Outside its own data window a plate supplies zero samples. No pixel is scaled/interpolated; a gap is transparent. Pixel aspect, screen window, worldToCamera, worldToNDC and view, when present, must match byte-for-byte. For color merges also require chromaticities, white luminance, adopted neutral, colorInteropID, ocioColorSpace and oiio:ColorSpace to match. Holdout disregards these color tags on the occluder: it never uses matte RGB, and an untagged alpha-only matte is valid. When both inputs supply timeCode, their labels must also agree. Absence of a timeCode on one input is not proof of temporal alignment. Output carries the beauty/source registration, declared color tags and timeCode (if defined or inherited). Absence of these optional tags is not proof of registration or equal primaries. Other header metadata is not copied.
* We split volume intervals at other samples' endpoints, merge coincident points and volume pieces via optical depth and integrate front-to-back. At the same front depth, a point is in front of an interval beginning there. A surface inside a volume is attenuated by the fog in front, not by the whole original volume. Zero-alpha additive emission is supported. Translucent coincident media use optical-density weighting; exactly opaque samples dominate, and equally opaque coincident samples are averaged symmetrically. At alpha=1 the original finite density is unrecoverable. Multiple intermediate float32 deep writes can round near-opaque samples to opaque. A tidy deep output also loses the multiplicity of perfectly coincident opaque samples: merging three such inputs in different pairwise groupings need not give the same color.
* Holdout is absorption without a beauty contribution. The common depth sweep integrates beauty RGB and beauty opacity through the **combined** transmittance of beauty and matte. A matte in front cuts the beauty; one behind does not. A partially overlapping volume matte removes only the actually obscured contribution. An empty beauty is transparent, not black with the matte's alpha. This operator deliberately outputs a flat plate; it is not a re-editable deep matte/ID operation.
* Empty pixels flatten to transparent black. Internal arithmetic uses float64 and compensated accumulation. Output channels are float32. Nonfinite input/output, opacity outside [0,1] and overflow are errors, not silent clipping. Outputs are written to a staging file then published; failures do not replace a previous plate.

## Interchange and limits

Supports OpenEXR v2, deep data version 1, single-part or mixed multipart scanline and **ONE_LEVEL** tiled deep/flat inputs, full-sampled HALF/FLOAT selected optical deep channels, **NONE, RLE or ZIPS** compression. Raw native operations additionally support UINT and opaque native HALF/FLOAT utility channels. Nonselected single-level tiled or scanline siblings may be flat/deep and have other channel names or UINT channels and supported standard compression block layouts. Missing ZBack is fine for optical inputs. Extra channels are refused by an optical operation unless the caller explicitly routes a pass and chooses to omit the others; native raw operations preserve all or explicitly selected channels. Optical output is increasing-Y float32 scanlines, or one-level deep tiles on request. Native computed deep-output writers support optional lossless ZIPS; NONE remains the default. Exact native multipart assembly retains each original selected part’s storage and NONE/RLE/ZIPS payloads. Flat outputs remain uncompressed. Merged outputs contain RGBA, Z and ZBack and remain valid inputs. Flat outputs contain RGBA only. No MIPMAP/RIPMAP levels (including such siblings), sequences, arbitrary auxiliary-AOV output/merge semantics, Cryptomatte, perceptual encodings, custom color conversion, multiview, deep DWA or GPU compute is claimed.

Processing streams scanlines directly; a tiled input decodes one horizontal tile strip once and hands off rows, and a tiled output accumulates one strip then releases it. Neither operation allocates all frame samples. Bounds: 1 MiB cumulative header across all parts, 64 parts, 256 attributes and 256 channels per part, 262,144 total chunk offsets, 16,384 per raster dimension, session max_pixels, 4,096 combined samples per pixel (also enforced on output), session max_samples capped at 256M per deep part and deep output, at most 524,288 samples per row and 4,194,304 samples per tile strip (less under lower memory budgets), tiles 1–1024 pixels per dimension with at most 1,048,576 nominal pixels, 4,194,304 nominal pixels per horizontal tile strip, and a 256M overlap-contribution work ceiling per operation. Counts, storage offsets, scanline and tile coordinates (level zero only), compressed/uncompressed sizes, decoded RLE/ZIPS stream lengths and samples are checked before use. All parts’ header structure, dimensions, channel declarations, chunk counts, physical bounds, part identities, row/tile positions and nonoverlapping ranges are validated even if another part is selected. Unselected payload bytes are not read or independently decoded; this is not a full-file integrity certification. Session and process memory headroom are checked before parsing, for actual row/chunk bytes, and for both input-strip decode and output-strip accumulation. Because extra channels can increase byte size without increasing sample count, the selected part is additionally bounded to 128 MiB raw decoded bytes per chunk (or one quarter of memory headroom above the fixed 8 MiB scratch allowance, whichever is lower) and 16 GiB total decoded bytes. The strip reserves the actual largest tile payload plus its sample/row storage. Output admission accounts for a count per real pixel even if every sample list is empty. In deep tiles, real cumulative counts reset every real row and pack at the clipped width; compressed count blocks use the clipped length (including raw fallback), while NONE files may store a nominal-size table with trailing padding. Padding is never interpreted as a sample; newly computed NONE count padding is deterministic zero, while exact native multipart assembly retains the already validated original stored count payload including its original padding. An over-budget file is refused, not truncated. This is frame preprocessing, not deep-native live timeline playback. The input must come from a deep-capable renderer; Kimo’s camera/scene interchange does not itself render a USD asset into a deep EXR. The renderer must match the camera, raster, stage scale and depth convention of both plates (camera-axis distance versus ray length). A nonlinear hardware/NDC depth buffer is not a physical depth in these units, and matching matrices do not establish matching depth conventions.

## Evidence

`cargo test --locked -p kimo-core --test deep_exr` uses tiny independently written Academy Software Foundation OpenEXR fixtures stored in `crates/kimo-core/tests/fixtures/deep/`. Their generator and optional SDK output reader are `tools/validation/deep_reference.py` (tested with OpenEXR 3.5.5 + NumPy). It exercises a point inside fog, coincident points, crossing volumes, compressed cumulative counts, empty pixels and scanlines, signed HDR, zero-alpha emission, tiny opacity, registered negative-origin plates, mismatched camera/color tags, malformed numbers/offsets/counts/payloads, refusal and destination preservation. Mixed single-file flat UINT-ID/deep HALF+FLOAT multipart fixtures prove explicit part selection, dissimilar data windows and untagged alpha-only matte input, cross-part corruption rejection including unselected parts, actual compressed RLE tables/payloads, and union bounds. Single/multipart tiled fixtures additionally verify all three codecs, different tile/scanline sizes and orders, clipped edge tiles, independently calculated point sample compositing through registered matte, real tiled output, malformed tile/level coordinates, cross-part redirects, explicit unsupported level modes and strip memory limits. Layered 36-channel and 29-channel deep scanline/tile multipart fixtures independently verify selected associated beauty/lighting/opacity, omission of unused UINT IDs and NaN utility data, exact inherited chromaticities/timeCode, rejection of conflicting shared tags and frame labels, malformed channel routes and actual raw-byte admission. Native unit tests also compare overlapping optical media against an independent 16,384-step numerical ray march.

* Regenerate: `python tools/validation/deep_reference.py --generate crates/kimo-core/tests/fixtures/deep`.
* Independent output check: write `merged.exr` by merging beauty and matte in that order, `flat.exr` by flattening merged, and `held.exr` by holding out beauty with matte; then `python tools/validation/deep_reference.py --verify <output_directory>`. The SDK independently decodes RGBA, ordered depths and camera/color metadata.
* For the mixed multipart fixture, select parts 1 and 2 for merge, flatten that result, and hold out part 1 with part 3. Produce the same three filenames and run `python tools/validation/deep_reference.py --verify-multipart <output_directory>`. This checks shifted registration, merged depth coordinates and the alpha-only occluder independently of Kimo.
* For `tiles_multipart.exr`, merge parts 1 and 2 with `tile_size:[3,4]`, flatten the resulting tiled `merged.exr` as `flat.exr`, and hold out part 1 with part 3 as `held.exr`. Run `python tools/validation/deep_reference.py --verify-tiled <output_directory>`. The independent OpenEXR SDK checks every ordered deep RGBA/Z/ZBack sample, exact data/display origins, clipped tiles and both flat composites against a separate point-sample oracle.
* For `layered_deep.exr` or `layered_deep_tiles.exr`, select parts 1 and 2 for merge, each with the `beauty.R/G/B/A` route, flatten `merged.exr` to `flat.exr`, and hold out part 1 (same beauty route) with part 3 and `holdout_channels:{"a":"coverage.A"}` to `held.exr`. Run `python tools/validation/deep_reference.py --verify-routed <output_directory>`. The independent SDK checks the selected output channels, RGBA/Z samples, absolute windows and inherited optional metadata.
* For `stack.exr`, use `merge_deep_stack` with selected original parts 0, 1, 2 and `tile_size:[2,1]` to produce `merged.exr`; flatten that to `from_merged.exr`; use `flatten_deep_stack` with the same original parts to produce `flat.exr` and with original matte parts 3 and 4 additionally to produce `held.exr`. Run `python tools/validation/deep_reference.py --verify-stack <output_directory>`. The SDK checks the retained deep samples and both flat paths against closed-form coincident opacity, signed emission, overlapping volume and two spatially separated matte expectations. A separate native five-medium ray march independently checks three overlapping beauty volumes (including zero-opacity emission) and two volume mattes.
* For `subset.exr`, select beauty part 0 with `data_window:[-3,3,0,5]` and `tile_size:[3,2]` to produce `crop.exr`; select part 0 with `depth_range:[1,3]` to produce `slab.exr`; select matte part 1 with `role:"holdout"`, `depth_range:[1,3]` and `tile_size:[3,2]` to produce `matte.exr`; select part 0 with wholly disjoint `data_window:[100,100,100,100]` to produce `empty.exr`. Run `python tools/validation/deep_reference.py --verify-subset <output_directory>`. The independent SDK checks every original/shortened sample, exact signed registered windows, inherited camera/color/time labels, empty output and actual A/Z/ZBack-only tiles. Native tests independently read original-order raw scanline samples, test depth boundary and tiny-alpha behavior, and deliberately corrupt selected samples outside the crop to verify fail-closed publication.
* For `color_deep.exr`, convert Rec.709→AP1 with `tile_size:[3,2]` to `acescg.exr`; Rec.709→AP1 with `matrix:[[1,0.125,0],[-0.25,1.5,0.25],[0,0.5,0.75]]` and `exposure_stops:1` to `creative.exr`; Rec.709→Rec.2020 to `rec2020.exr`; Rec.709→Rec.709 identity to `identity.exr`. Convert `color_ap0.exr` AP0→AP1 with `tile_size:[3,2]` to `ap0_ap1.exr`. Flatten `color_deep.exr` to `flat_src.exr` and `creative.exr` to `flat_dst.exr`. Run `python tools/validation/deep_reference.py --verify-color <output_directory>`. The independent official SDK and NumPy linear solve verify each original sample's signed RGB, bit-exact alpha/Z/ZBack, original order, canonical metadata and flat-composite commutation; the ACES specification matrix provides an additional independent AP0→AP1 reference. Native tests also verify round trips through every supported space, invalid/conflicting metadata, explicit route selection and overflow-safe transactional publication.
* For `raw_channels.exr`, which holds three actual mixed-codec utility parts with native UINT/FLOAT/HALF and deliberate original NaN payload bits, run `extract_deep_channels` on part 0, all channels, `metadata_keys:["studio.sample.dictionary.long.attribute","studio.sampleScale"]`, to `all.exr`; select part 1 channels `["object.ID","normal.Sample.Half","motion.velocity.X","utility.long.name.for.exact.deep.sample.extraction"]`, `data_window:[-3,4,1,6]` and the same metadata keys to `crop.exr`; select part 2 with those same options plus `tile_size:[3,2]`, `preserve_color_metadata:true` to `tiled.exr`; select part 0 only `object.ID`, disjoint `data_window:[100,100,100,100]` and `tile_size:[3,2]` to `empty.exr`. Run `python tools/validation/deep_reference.py --verify-raw <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep/raw_channels.exr`. The SDK compares every retained native bit pattern, dtype, sample count/order, pLinear and long metadata (including actual 0xffffffff IDs, signaling/quiet NaN bits, signed zeros and empty clipped tiles). Native tests independently decode uncompressed output words and test malformed discarded count tables, wrong-part offsets, missing names and transactional failures.
* For `join_plates.exr`, open original parts 0, 1 and 2 with `join_deep_channels`, `anchors:["sample.ID","Z","ZBack"]`, `allow_reorder:true`, `metadata_keys:["studio.sampleDictionary"]` to produce `joined.exr`; repeat with `tile_size:[3,2]` to `tiled.exr`. Run `python tools/validation/deep_reference.py --verify-join <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep/join_plates.exr`. The independent SDK proves the input AOV lists genuinely are reversed and cyclically permuted, and checks all output sample bits, native types, pLinear and original primary order. Native tests also cover split/rejoin round trips, coincident-depth ambiguity without an ID, mismatched ID/depth/count/type/pLinear, registration/custom metadata conflicts, duplicate channel names and aggregate admission.
* For `density.exr`, select beauty part 0, `opacity_channel:"A"`, `color_passes:[{"r":"R","g":"G","b":"B"},{"r":"lighting.R","g":"lighting.G","b":"lighting.B"}]`, `metadata_keys:["studio.sampleDictionary"]` with `density_scale:0.5` to `volume.exr`; the same with `density_scale:0`, `scope:"all_samples"`, `tile_size:[3,2]` to `zero.exr`; the same default scope with `density_scale:1` to `identity.exr`. Select matte part 1 and `role:"holdout"`, `opacity_channel:"A"`, `density_scale:2`, `scope:"all_samples"`, `metadata_keys:["studio.sampleDictionary"]`, `tile_size:[3,2]` to `matte.exr`. Run `python tools/validation/deep_reference.py --verify-density <output_directory> --raw-source crates/kimo-core/tests/fixtures/deep/density.exr`. The SDK verifies every selected sample against independent physical density formulas and bit-compares all unedited IDs/depth/utility values, including original NaN payloads, signed zeros and HALF types. Native tests verify actual downstream optical flatten of both edited RGB passes, byte-exact reassembly with original utility planes by depth/ID keys, strict opacity/RGB/depth validation and transactional failure.
* References: [Interpreting OpenEXR Deep Pixels](https://openexr.com/en/latest/InterpretingDeepPixels.html), [OpenEXR file layout](https://openexr.com/en/latest/OpenEXRFileLayout.html), [OpenEXR Python module](https://openexr.com/en/latest/python.html), [standard attributes](https://openexr.com/en/latest/StandardAttributes.html). Correctness for these fixtures is not a tool-parity or performance benchmark.

### Paired deep-ID reference plate

`crates/kimo-core/tests/fixtures/deep/id_64_pair.exr` is a small synthetic original deep EXR authored by the official OpenEXR Python SDK. It contains a hero and prop sharing an entire low word, a third ID differing from the hero by one unit above 2⁵³, unsorted sample depths, mixed HALF/FLOAT beauty and an empty pixel. Generate it with `python tools/validation/deep_paired_ids.py PATH --generate`. The native integration tests exercise the commands, verify every untouched native word and the distinct matte/flattened pixel values, and require bad routes and malformed widths to leave previous destinations intact. This is categorical sample selection, not automatic object recognition or a 64-bit extension to Cryptomatte.

### Resolve names from a standard ID manifest

`resolve_deep_ids` reads the selected deep EXR part's embedded standard `idManifest` (`idmanifest` type). The returned `id` hex strings can be used in `mask_deep_ids` or `render_deep_id_mattes`. It does **not** inspect pixels, infer that an object is visible, modify the image, recalculate hashes, or follow a sidecar.

```json
{"source_path":"shot_deep.exr","source_part_index":0,"id_channel":"objectid0","id_high_channel":"objectid1","match_components":{"asset":"hero","material":"red"},"limit":64}
```

Use one actual UINT channel for the standard single-channel `id` encoding. For `id2`, give both actual UINT channels, low then high, in standard lexicographic order. The selected manifest group must match the complete route with no competing group claiming either channel. An optional `ids` list intersects exact hex labels with the component-name filters. Page in ascending *numeric* ID order with the exclusive `after_id` cursor; `next_after_id:null` means that no further matching IDs remain. `matched_count` covers the whole filtered group even on later pages. Unknown component keys, incomplete pairs and unrecognized selected encodings are errors, not empty selections.

This bounded version-0 profile supports all three standard delta encodings, common-prefix strings, overlapping dictionary permutation intervals, Unicode component text and multiple named components. Limits include a 1-MiB combined EXR header, 4-MiB decoded manifest, 16,384 strings, 2 MiB of expanded dictionary text, 64 groups, 65,536 total entries and 131,072 field references. Requests admit a conservative 40-MiB working budget before opening the file; page size is 1–128 entries and expanded page text is limited. Oversized/ambiguous data fails explicitly.

Reference format: [ASWF OpenEXR Deep IDs](https://openexr.com/en/latest/DeepIDsSpecification.html). The independent SDK fixture includes 145 name records and all three native ID-delta storage forms. `tools/validation/deep_manifest_reference.py` generates it and can compare paginated native result rows against the official SDK's own reopened records.

### Preserve or prune a standard ID manifest during native extraction

`extract_deep_channels` defaults to `id_manifest_policy:"drop"`. Because
the standard manifest binds actual ID channels, `metadata_keys:["idManifest"]`
(or copying an opaque `idmanifest`-typed custom attribute) is refused by this
command. Use an explicit policy instead:

* **preserve** requires a valid embedded standard manifest and retains its exact
  original attribute bytes only if every declared native ID group is kept.
  Unrelated utility/color channels may be omitted and pixel crops are allowed.
* **prune** permits wholly omitted groups and never splits a pair. It validates
  the full source manifest and the native UINT channel declarations, even for
  omitted groups. It retains exact original dictionary/permutation and kept
  group records, recompressing that validated subset with bounded zlib. If
  every group stays, the complete original attribute bytes stay. If all groups
  are omitted, no standard manifest is published.

```json
{"source_path":"shot_deep.exr","path":"hero_ids.exr","channels":["A","Z","objectid0","objectid1"],"id_manifest_policy":"prune","tile_size":[64,64],"compression":"zips"}
```

Both policies require unambiguous complete native UINT `id` or `id2` groups
and a supported bounded version-0 manifest. An absent attribute, invalid
compressed payload, unsupported group or missing/disagreeing declaration is an
error before staged publication. The shared original dictionary can still
contain names referenced by omitted groups, and the retained name table can
include IDs which no longer occur after a crop. **This is not privacy
sanitization, sample-presence analysis, name invention, or name relabelling.**
An explicit manifest policy adds a bounded 40-MiB temporary working allowance;
output retains the original native sample/channel transport guarantees.

The independently SDK-authored `id_manifest.exr` fixture provides 145 object,
material and particle entries in three groups. Read back the results with the
official OpenEXR SDK via `tools/validation/deep_manifest_copy.py`, against a
fresh output directory and actual `kimo-mcp`, to test full preservation,
whole-group pruning, crop/pad, and previous-master transactional refusals.

### Component-alpha deep transmission

A colored translucent object can attenuate red, green and blue differently.
The ordinary one-opacity RGBA model cannot represent that difference. The
explicit `flatten_deep_chromatic` workflow accepts one original deep part
containing standard `R/G/B`, `AR/AG/AB`, and independent general `A`.
All must be native HALF or FLOAT, and base `Z` (with optional `ZBack`) must
be finite, nonnegative depths with back not in front of Z. Supply the
association explicitly; unselected channels are ignored and no missing
component opacity is guessed from scalar A.

```json
{"source_path":"colored_glass.exr","source_part_index":0,"path":"chromatic_flat.exr","association":"component_associated_scene_linear"}
```

To select one named nested layer, add `"layer":"studio.beauty"`. Each
of its seven channels must be found in that exact layer. Physical sample
depths remain the base `Z/ZBack`, not a layer-specific auxiliary depth.
Declared source color tags must be compatible with scene-linear RGB;
the caller's explicit association supplies the convention when tags are
absent. No color transforms, transmittance color-basis conversion, unknown
alpha fallback, cross-plate or general chromatic edit support is implied.

The engine uses the original homogeneous optical-depth sweep with f64
compensated accumulation independently for R/AR, G/AG and B/AB, and a
fourth independent sweep for general A. Signed HDR and zero-component-alpha
emission are legal. A coincident opaque sample uses the same equal-weight
limit as scalar deep optics for that component alone. A sample may have
zero extinction in one component and full extinction in another. Outputs
are real flat FLOAT `A/AR/AG/AB/R/G/B` channels with original registration
and scene-linear metadata. `kimoDeepChromatic=component_associated_scene_linear_v1`
and `kimoAlphaMode=component_associated` identify the non-scalar contract.
A is **not** the common RGB compositing matte: over uses each component's
own opacity in the original RGB basis. The ordinary flat picture reader
and ordinary scalar color extraction refuse this tagged profile. Explicit
raw data extraction remains available for inspection. Scalar deep optical
editing and flattening also refuse recognized component-alpha routes.

The native implementation limits combined optical work to 512 million
units, charges all four sweeps including event ordering and overlap work,
and retains existing deep sample/chunk/strip memory limits. It validates
all selected samples including those hidden behind opaque samples and
publishes only a complete staged file. Existing source bytes remain intact.
The independent SDK fixture `chromatic_component.exr` includes mixed
HALF/FLOAT, component-alpha-only emission, colored foreground attenuation,
a homogeneous volume cut by a halfway opaque point, coincident overlapping
volumes, signed HDR cancellation and an empty pixel. See
`tools/validation/deep_chromatic_reference.py`; the analytical checks use
the component association defined by the ASWF [Interpreting OpenEXR Deep
Pixels](https://openexr.com/en/latest/InterpretingDeepPixels.html) specification.

### Reviewed flat component-alpha OVER handoff

Use `composite_chromatic_exr` to combine 2–8 explicitly ordered tagged
native component-alpha flat plates (foreground first). It is an optical
handoff for `flatten_deep_chromatic` output and for matching external
facility plates in the same narrow lossless profile. It is not a depth
merge: independently flattened plates are assigned the declared whole-plate
order. Different depth-interleaving requires the original deep data.

```json
{"plates":[{"source_path":"foreground.exr","sha256":"<exact reviewed file SHA256>"},
           {"source_path":"background.exr","sha256":"<exact reviewed file SHA256>"}],
 "path":"new_comp.exr"}
```

The accepted profile is one flat OpenEXR v2 uncompressed increasing-Y
scanline part with exact unit-sampled FLOAT `A/AB/AG/AR/B/G/R`, canonical
pLinear flags, explicit `kimoDeepChromatic=component_associated_scene_linear_v1`
and `kimoAlphaMode=component_associated`. Every plate requires the same
explicit recognized scene-linear Color Interop ID (Rec.709, Rec.2020,
P3-D65, ACES AP1 or ACES AP0); all recognized color/camera/view/time metadata
and data/display windows must agree **exactly**, not just approximately.
Unsupported extra metadata, layouts, codecs and contradictory tags fail
closed. The original color and registration attribute bytes are retained;
there is no resampling, gamut conversion or transfer/color transform.

The command hashes the exact bytes it consumes (including headers/offset
tables/rows), verifies uncached current-source bytes again before publication,
and requires exact reviewed digests. For each RGB component it accumulates
foreground associated radiance plus transmittance-weighted background
radiance, using that component's own alpha. General A is composited
independently. Compensated f64 accumulation preserves signed HDR
cancellation and tiny FLOAT contributions, rounding once at output.
Every source word is validated even behind an opaque layer. Overflow
or nonfinite output is an error, never a clamp.

The result preserves the original seven-channel non-scalar marker and
can be used as another reviewed plate (receipt includes exact output SHA256).
It cannot silently be extracted as ordinary scalar RGBA color. Native
scanlines are streamed, bounded to 4 GiB aggregate original input and
64 million plate-pixel visits (also respecting session limits), with
no overwrite of an existing destination.

Independent SDK-authored fixtures and order/HDR/tiny-alpha, exact metadata,
same-stat replacement and transactional-negative proof:
`tools/validation/chromatic_over_reference.py --mcp KIMO_MCP --out NEW_DIR`.

### Reviewed native component-alpha deep merge

Preserve separate, editable native depth samples through a registered deep
handoff with `merge_deep_chromatic`. This is different from either
`merge_deep_stack` (scalar optical tidying) or `composite_chromatic_exr`
(ordered flat optical OVER). It does **not** convert component alpha to a
single opacity, infer spatial registration or flatten a scene.

```json
{"plates":[{"source_path":"glass.exr","sha256":"<reviewed file SHA256>"},
           {"source_path":"background.exr","sha256":"<reviewed file SHA256>"}],
 "path":"new_merged.exr",
 "association":"component_associated_scene_linear",
 "coincident_points":"preserve_simultaneous_samples",
 "compression":"zips"}
```

The bounded profile accepts 2–8 distinct single-part deep scanline or
one-level tiled files, exactly native HALF/FLOAT
`A/AB/AG/AR/B/G/R/Z[,ZBack]` with identical channel declarations. Every
source must explicitly declare the same supported scene-linear Color Interop
ID; all registered raster, camera, color, time and view metadata must match
byte for byte. No custom/utility/manifest/deep-state metadata is silently
dropped: unsupported fields, ambiguous layouts and conflicting alpha tags
are refused. Input part storage name, chunk layout and compression are
storage details, not preserved part IDs. Explicit association is required;
source tags, if present, must agree with it. The output is a new tagged
deep scanline EXR, lossless NONE or ZIPS compression.

Samples are sorted physically by front depth and then back depth; a point
at a starting volume boundary goes first, and one at the far boundary goes
after that volume. **Intersecting nonzero depth intervals and points strictly
inside a nonzero interval are refused**, including overlap within a source:
this workflow preserves original records and does not invent split or mixed
medium samples. Coincident points remain separate simultaneous samples with
stable request-input then original-index tie order, not foreground-over-
background layering. The component-alpha optical flatten interprets those
points as simultaneous optical samples and retains coincident opaque
multiplicity. Every original native optical/depth word survives, including
HALF bits, signed zero, independent general A and finite signed HDR
radiance/emission. All samples, including hidden contributions, must have
finite values, opacities in [0,1] and nonnegative ordered depths.

The transaction copies each reviewed entire source to its private stage
while hashing the actual bytes (deep input decoding needs random access).
It re-verifies both staged snapshot and uncached original source hashes
before no-clobber publication and deletes the private snapshots. The
receipt includes the output SHA256 for a subsequent reviewed handoff.
Aggregate original source/decoded payload is bounded to 4 GiB, combined
work to 512 million units, and aggregate sample/chunk/strip memory limits
also apply. A destination collision or any refusal leaves originals and
previous output intact. Component-alpha tags on output preclude ordinary
scalar optical flatten; use `flatten_deep_chromatic` for the seven-channel
optical result.

Independent SDK fixture generation, full native-bit/source-order
verification, coincident-point optical oracle, and transaction negatives:
`tools/validation/chromatic_deep_merge.py --mcp KIMO_MCP --out NEW_DIR`.

### Direct reviewed multi-plate component-alpha optical overlap

Use `flatten_deep_chromatic_stack` when independently rendered colored
volumes overlap in physical depth or an original point sample lies **inside**
another plate's volume. The strict native lossless merge above deliberately
refuses these intersections; whole-flat-plate OVER cannot recover the
original depth order inside them. This command directly produces the final
seven-channel FLOAT optical result from all original records without a tidy
deep rewrite or independent flat intermediate. It retains no editable deep
samples in the **flat output**; the original reviewed deep files stay intact.

```json
{"plates":[{"source_path":"colored_fog.exr","sha256":"<reviewed file SHA256>"},
           {"source_path":"glass_and_emission.exr","sha256":"<reviewed file SHA256>"}],
 "path":"overlapping_comp.exr",
 "association":"component_associated_scene_linear",
 "overlap_model":"homogeneous_optical_depth",
 "coincident_points":"simultaneous_optical_samples"}
```

Admission is the same strict 2–8 single-part registered native HALF/FLOAT
`A/AB/AG/AR/B/G/R/Z[,ZBack]` profile as the reviewed lossless merge. All
color/camera/view/time metadata and native channel declarations must match;
an explicit recognized scene-linear Color Interop ID is required. Unknown
metadata, mismatched registrations, missing alpha/depth channels, nonfinite
hidden samples, contradictory alpha/color tags and unverified file digests
are refused. The profile requires the caller to affirm the original
associated, homogeneous optical-depth and simultaneous-point conventions.
This is the standard per-component RGB optical model, not a general
spectral renderer, automatic scattering model, unknown medium reconstruction
or per-source color-space transform.

The engine gathers all original samples in a ray before it computes optical
depth. For each independent R/AR, G/AG and B/AB pair and general A, four
bounded compensated f64 endpoint sweeps combine the optical density of
every active volume over each physical segment. Points are inserted at
their exact depth. For both simultaneous point groups and active overlapping
volumes, a component with exactly opaque (alpha=1) original records follows
the engine's explicit equal-weight opaque limit among those opaque records,
regardless of their original interval lengths; finite-density records are
suppressed in that component. This convention is not a uniquely inferred
relative density for infinite-optical-depth media. Signed HDR
and zero-opacity associated emission remain legal. Compute all original
volume/point multiplicities before one final FLOAT conversion; an
out-of-range result fails, not clips. Canonical ordering by the reviewed
source SHA256 makes accumulation deterministic across permutations of those
same input files, not a user-assigned flat layer order.

The same bounded private-snapshot and uncached source verification used
for native deep merge protect every original consumed source. A single
atomic no-clobber transaction emits `A/AB/AG/AR/B/G/R` with canonical native
FLOAT flags, original registered metadata and the explicit non-scalar
profile markers (plus exact output SHA256 in the receipt). The result can
enter reviewed flat component-alpha OVER, but is refused as ordinary
scalar RGBA color. The combined ray limit is 4096 samples; source/decoded
bytes are bounded to 4 GiB, all four event sort/active-overlap computations
share a 512 million work-unit budget, and aggregate memory/sample/chunk
session bounds apply.

Independent SDK-authored mixed HALF/FLOAT fixtures cover intersecting
slabs, points inside volumes, coincident opaque multiplicity, separate
general/component opacity, tiny alpha, sparse pixels and signed HDR
cancellation. The independent Beer–Lambert interval reference evaluates
stored samples without relying on the production event sweep:
`tools/validation/chromatic_stack_reference.py --mcp KIMO_MCP --out NEW_DIR`.

### Finish a reviewed chromatic transport shot for ordinary editorial playback

The component-alpha handoff above intentionally **cannot** be treated as
ordinary scalar RGBA color. Even a seven-channel image which happens to be
opaque cannot enter the ordinary RGB(A) sequence reader without a reviewed
proof that a standard finished picture is actually representable. Use
`finish_chromatic_exr_sequence` to produce a new verified scene-linear
ordinary straight FLOAT32 EXR package:

```json
{"output_dir":"/absolute/new/finished-shot",
 "width":1920,"height":1080,"first_frame":1001,
 "rate":{"num":24000,"den":1001},"gamut":0,"reference_white_nits":100,
 "frames":[{"frame":1001,"source_path":"/absolute/chromatic-frame.exr",
            "sha256":"<reviewed full original SHA256>",
            "opaque_background":{"path":"/absolute/ordinary-plate.exr",
                                 "sha256":"<reviewed full plate SHA256>"}}]}
```

A source is the exact W21–24 tagged uncompressed native FLOAT
`A/AB/AG/AR/B/G/R` scanline profile. Every row has an explicit consecutive
frame number, the same full origin-zero square-pixel raster, centered
screen window, supported declared scene-linear Color Interop ID, explicit
matching chromaticities and reference white, and exact matching retained
registration/color attribute bytes. No camera/view/time ambiguity or
unknown projection/color fields are normalized. The supported known bases
are Rec.709, Rec.2020, P3-D65, ACES AP1 and ACES AP0. No transfer,
activation of a view transform, gamut conversion, resize or source-time
inference takes place.

If a frame has no backdrop, **every** original `A/AR/AG/AB` must be exactly
one at every pixel. Then its original RGB FLOAT words, including signed
zero, are copied directly as an ordinary opaque picture. Otherwise supply
an independently reviewed ordinary FLOAT RGB or RGBA opaque backdrop with
the exact matching color/raster metadata. The backdrop can use lossless
NONE/RLE/ZIP/ZIPS/PIZ scanline or one-level tiles and the native verified
sequence decoder; its alpha (if present) must be one everywhere. Every
color is resolved against its own original component transmittance,
`C_c=P_c+(1-alpha_c) B_c`, in f64 with one final FLOAT conversion. Preserve
original opaque channel words and exactly clear zero-contribution target
words rather than doing avoidable arithmetic. Even hidden source/target
nonfinite values, invalid alpha and any FLOAT overflow refuse. A general
A of one does not establish component opacity. No partially transmitted
result is ever renamed ordinary scalar RGBA.

The chromatic source hashes the exact sequential bytes consumed. An ordinary
backdrop is copied to bounded private scratch while hashing its actual
reviewed bytes, decoded via the normal verified native sequence decoder,
then snapshot and original hashes are rechecked. Reverify all actual source
paths/digests at the final prepublish boundary, including prior frames.
Reviewed original names must be regular files, not file-level symlinks or
Windows reparse-point files. The guarded source open also refuses a linked
replacement rather than following it; verified bytes remain bounded.
Bound aggregate source bytes to 4 GiB and decoded source/background pixel
visits to 64 million or lower session limit; stream optical rows, retain
at most one decoded backdrop and use the shared verified package writer's
raster/output/decoded bounds. Package publication is atomic no-replace
Windows/Linux: all normal FLOAT RGBA files must be complete, reopened and
verified against the producer's exact interleaved F32LE word hash before
the canonical manifest and provenance are committed. No partial deliverable
is published on an invalid later frame.

The result includes the canonical `kimo.verified-exr-sequence.1`
`manifest.json` SHA256, exact frame/file/byte/word digests and reviewed
input provenance. Feed the directory and manifest digest directly to
`ingest_verified_exr_sequence` on an empty unlocked track with an exact
matching rational project rate; the finished native still frames are
individually pinned and editable. This is a resolved opaque editorial/
finishing plate, **not** editable chromatic transmission encoded as scalar
alpha. Keep original component-opacity transport/deep plates for further
optical work.

Independent SDK proof: `tools/validation/chromatic_finish_reference.py
--mcp KIMO_MCP --out NEW_DIR`; real-stock and exact native editorial replay:
`tools/validation/chromatic_finish_stock.py` (actual native binary and
reviewed CC0 image source required).

### Review and reweight native deep light-group contributions

A renderer can record the actual additive light contributions in the same
original deep sample as its beauty and extinction. `reweight_deep_light_groups`
changes selected, explicitly reviewed contributions *before* optical flattening,
without changing the original opacity, depth intervals, identity or other native
AOVs. This is additive light-group finishing, **not** a new geometry/BRDF lighting
solution or a way to infer an arbitrary renderer's AOV conventions.

```json
{"source_path":"/absolute/studio-deep.exr","sha256":"<reviewed original SHA256>",
 "path":"/absolute/reweighted.exr","association":"scalar_associated_scene_linear",
 "additive_group_contract":"reviewed_disjoint_additive_contributions_in_beauty",
 "opacity_channel":"A","beauty":{"r":"R","g":"G","b":"B"},
 "groups":[{"channels":{"r":"key.R","g":"key.G","b":"key.B"},"gain":[1.5,1.2,0.75]},
           {"channels":{"r":"fill.R","g":"fill.G","b":"fill.B"},"gain":[0,0,0]}],
 "compression":"zips"}
```

The reviewer declares that each selected group is a **disjoint additive
contribution already included exactly once in the original beauty**, with
identical scalar association, depth, linear color and exposure units. This is
a mathematical contract, not something the engine can infer from pixel
values. The exact conventional RGB triples are distinct native FLOAT32 color
channels (no HALF promotion or integer interpretation); all inherit the same
base native HALF/FLOAT `A`. A nearer sibling/enclosing alpha, any component
opacity `AR/AG/AB`, nonassociated tag, duplicate channel, hidden component
profile or missing/mismatched declared known scene-linear Color Interop ID,
chromaticities, white luminance and registration is refused. Native HALF/FLOAT
`Z` and optional `ZBack` remain unchanged. Explicit selected part index is
required for a multipart input; the output is that one selected deep part,
not an entire multipart clone.

For every original sample and color component independently, the new group
value is `g_i P_i`, and the original beauty is corrected by
`P' = P + sum_i(g_i P_i - P_i)`. Use nonnegative independent gains `[0,64]`
for R/G/B. The implementation adds the old contribution's negative and the
new f64 product as separate terms (including its low product residual) with
a bounded compensated expansion so small remaining light survives even when
large signed values cancel or a tiny gain nearly removes a large contribution.
An exact power-of-two working scale protects even the product tail of a
minimum-subnormal binary64 gain. The final FLOAT candidate is verified against
both exact binary32 midpoints using the retained expansion, nearest/even
including signed subnormal and overflow boundaries, rather than double
rounding through a rounded f64. Each resulting FLOAT word is rounded
independently; stored rounded group AOVs are not used as the beauty accumulator.
Unity is a true no-op for the selected original words including signed zero; a zero gain writes canonical
+0 to that group's words. Alpha-zero additive emission is still a legal
source of light, never divided by A. Invalid/nonfinite selected words, opacity
outside [0,1], negative depth and nonfinite FLOAT output refuse. Unselected
utility channels, including raw NaN/signed-zero words, are preserved exactly,
not numerically interpreted. Any independently derived unselected AOV may now
be stale; do not treat this command as recomputing those data.

Every original sample, including unsorted/coincident/overlapping records,
and every original channel declaration/type is retained. Known registration
and declared color metadata are carried byte-exact; the output explicitly
marks associated opacity, records a new light-group provenance attribute, and
does not reassert ACES container compliance. If present, the bounded standard
`idManifest` decoder validates all identity groups; exact compressed bytes
survive when every original group is retained. Extra unknown header attributes
refuse unless named as reviewed opaque `studio.*` custom fields; structural
headers are regenerated. There is no inferred transparency, depth sorting,
resampling, clipping, display transform, shading, new shadows or recalculated
lighting geometry. The original is unchanged. Use the native `flatten_deep_exr`
with the selected explicit beauty RGB and `A` route for optical compositing
through other existing samples or holdouts.

Input is an absolute regular non-link/reparse original, copied and fully hashed
into private bounded scratch before decoding. Recheck the original and snapshot
exact SHA before atomic no-clobber publication, not a warm mtime-only cache.
Native input, decoded sample bytes and conservative encoded output are each
limited to 4 GiB; session sample/raster/memory limits and bounded native strips,
chunks and 512M charged math work also apply. Scanline or optional one-level
`tile_size` output, NONE or lossless ZIPS. Keep the source for another revision
of gains; repeated edits on stored FLOAT groups naturally carry previous
rounding, not hidden original precision.

Independent proof: `tools/validation/deep_light_groups_reference.py --mcp
KIMO_MCP --out NEW_DIR` uses official OpenEXR SDK-authored scanline and tiled
fixtures, compares every native sample word and exact standard paired-ID
manifest, then separately integrates the changed original deep radiance in
optical depth. The real-stock driver `tools/validation/deep_light_groups_stock.py`
compares a native CC0 camera-plate composite before/after reweighting with
independent Beer–Lambert integration and checks exact original/unedited words.
Depth volumes/lighting groups are explicitly authored, not captured or inferred.

## Reviewed deep object contribution shot turnover

`render_verified_deep_object_sequence` turns a shot's actual native deep
samples into one transparent, scene-linear FLOAT image sequence of chosen
objects' **visible associated RGBA contributions**. This is not a
Cryptomatte cutout of mixed beauty RGB: the original sample owns its own
RGB. It is also not `mask_deep_ids` followed by a flatten, which would
remove unselected extinction and reveal otherwise hidden selected objects.
Every original point and homogeneous volume remains in the optical sweep.
For an original sample with associated (C,A) and visibility coefficient
(w), the selected contribution is (w(C,A)). Accumulate these terms
for the exact chosen IDs in the same original ray. After the float64
optical solve, accumulate the derived binary64 weights times native optical
words in bounded error-free scaled expansions, preserving signed HDR
cancellation and deciding final FLOAT32 rounding at exact binary32
midpoints rather than double-rounding a float64 sum. Concurrent fully opaque
samples follow the existing equal-weight limiting model. Signed radiance and
HDR are retained; there is no view/gamut transform, alpha normalization,
sample merging, guessed object color or automatic segmentation.

This result represents the selected objects **as actually visible in the
original composite**. The mutually exclusive contributions of all objects
are additive (including their visibility-weighted alpha); compositing
separately visible contributions with independent OVER would attenuate
some colors twice. Editing the flattened transparent picture will not
recompute source deep occlusion or reveal hidden surfaces. Keep the original
deep plates for a new optical solve.

The initial strict review profile supports:

- One explicit selected deep part per frame (part index mandatory for a
  multipart original), exact base `R,G,B,A,Z[,ZBack]` native HALF/FLOAT
  optical channels plus one native UINT ID or paired native UINT low/high
  words. No additional optical/component-alpha or unrelated AOV channels
  accepted by this profile. The chosen part's full sample payload is decoded;
  whole original file bytes, including multipart siblings, are hash-bound,
  not an assertion that every sibling's sample payload was interpreted.
- One embedded standard `idManifest` group using `id` or `id2`, shot or
  stable lifetime, and complete exact component-name/value selection tuples.
  The ordered native ID mapping, components, encoding, hash scheme and
  lifetime must remain semantically identical across the shot. Different
  dictionary positions/delta representations do not alter this semantic
  digest. Duplicate selected tuples, name-to-multiple-ID ambiguity, partial
  component matching, undeclared sample IDs and frame-lifetime maps fail
  closed. A valid selected name can have no presence in a particular frame;
  that output is exactly transparent. Two 64-bit IDs sharing a low word
  remain distinct. No hashing names to guess absent IDs.
- Full origin-zero square raster, centered standard screen, explicit
  matching supported scene-linear color ID, chromaticities and reference
  white. The caller declares scalar-associated optical RGB and the existing
  homogeneous depth/point model. A present alpha tag must agree. Initial
  profile refuses camera/view/timecode/ACES-container and unknown semantic
  metadata rather than guessing. A supported optional standard
  `framesPerSecond` or `kimoPlateFrame`/`kimoPlateRateNum`/`kimoPlateRateDen`
  must exactly agree with the reviewed shot clock. Missing clock tags do
  not independently prove an external renderer's frame assignment.
- Contiguous explicit source frame rows, exact canonical rational rate,
  individual absolute original path, byte count, full lowercase SHA256.
  No symlink/reparse file targets, repeated canonical originals or guessed
  filenames. Read the actual original handle into a bounded private
  snapshot, validate every selected sample, rehash the consumed private
  snapshot and original, and recheck every original at the last atomic
  prepublish boundary.
- At most 128 frames, 4096 per axis, 64 million pixel visits, at most
  64 million actual native sample records (lower session limits respected),
  4 GiB aggregate encoded and decoded originals, and bounded native strip,
  chunk, per-pixel and optical work budgets. No truncated work or partial
  published sequence.

Example for a reviewed two-frame shot (supply the real original byte extents
and SHA256 values, not placeholders):

```json
{
  "output_dir": "/absolute/new/hero-visible",
  "width": 1920,
  "height": 1080,
  "first_frame": 1001,
  "rate": {"num": 24000, "den": 1001},
  "gamut": 3,
  "reference_white_nits": 100,
  "association": "scalar_associated_scene_linear",
  "overlap_model": "homogeneous_optical_depth",
  "coincident_points": "simultaneous_optical_samples",
  "id_channel": "objectid0",
  "id_high_channel": "objectid1",
  "selection": [{"asset": "hero", "material": "red"}],
  "frames": [
    {"frame": 1001, "source_path": "/absolute/render/hero.1001.exr", "bytes": 1234567, "sha256": "<reviewed exact SHA256>"},
    {"frame": 1002, "source_path": "/absolute/render/hero.1002.exr", "bytes": 1234568, "sha256": "<reviewed exact SHA256>"}
  ]
}
```

The new directory contains `frame_00001001.exr` etc., canonical
`manifest.json` (`alpha:"associated"`, `storage:"float32"`) and separately
hashed `provenance.json` (original source receipts, stable semantic ID
mapping digest and selected tuples, exact native associated and decoded
straight RGBA hashes, source/selected/occluded counts and model). The
ordinary picture importer unassociates to straight FLOAT internally; the
producer supplies the independent exact decoded-word hash and the
publisher reopens the actual output with the same verified ordinary
decoder. A selected contribution whose rounded alpha is zero but RGB
is nonzero, or whose FLOAT unassociation is nonfinite, is not representable
by this ordinary editable profile and is refused before publication. The
original deep emission is never silently discarded. Numeric zero at zero
coverage is canonical transparent zero. For finite
non-dyadic fractional alpha, native associated source words are preserved
in the package; timeline replay has the explicit ordinary FLOAT divide
then multiply rounding, not a claim that unassociation is bit-invertible.

The normal `ingest_verified_exr_sequence` command takes the finished
directory and returned `package.manifest_sha256`, an empty unlocked track,
and an explicit record start frame in a same-raster, same-gamut/white,
exact-rate managed timeline. Ordinary source pins bind the produced EXR
bytes, not a promise that editing still reads or changes the original deep
plates. The package publication is atomic, no-clobber; failures at the last
frame or original-source recheck cannot expose partial output.

The independent OpenEXR SDK proof is
`tools/validation/deep_object_sequence_reference.py`: mixed scanline/tile
fixtures, separate original UINT32 and paired UINT64 routes, same-low
different-high IDs, unsorted/overlapping/opaque samples, signed HDR and
tiny positive alpha, exact complete associated native words against the
independent Beer–Lambert endpoint oracle (one FLOAT step for non-dyadic
libm differences), native editable import/replay, and malformed/stale
source refusals. `tools/validation/deep_object_sequence_stock.py` authors
stable boat/wake ID and intervening optical-pane records using four
distinct CC0 stock frames and verifies the actual native full composite,
visible selected contribution and saved project replay. These are authored
deep records, not captured depth or inferred segmentation.

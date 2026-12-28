# Feature-film plates: flat OpenEXR AOV extraction

CG renders often contain diffuse, specular, emission, depth, normals or object-ID channels in one OpenEXR file. A channel group name such as `lighting.diffuse.R` is not an OpenEXR *part*: a file can have many channel names within one part and many parts with their own data windows. Kimo's ordinary timeline EXR decoder accepts one flat origin-zero full-window HALF/FLOAT RGB(A) part, with square pixels, unit sampling and single-resolution scanline/tiles in lossless NONE/RLE/ZIP/ZIPS/PIZ compression. Use this explicit native preprocessing command to separate registered plates outside that profile.

1. Call `inspect_float_media` on the original EXR. Each entry in `layers` is an OpenEXR part, in file order. It includes `part_name`, `display_origin`, `display_size`, `data_origin`, `size` and full case-sensitive channel names, sampling and sample type.
2. Extract by part index and channel names (do not infer a pass by suffix alone):

```json
{"source_path":"shot.exr","path":"diffuse.exr","part_index":0,"channels":{"r":"diffuse.R","g":"diffuse.G","b":"diffuse.B","a":"A"},"domain":"color","alpha_mode":"associated"}
```

The command is `extract_exr_channels`. Select the actual part and channel names from inspection. OpenEXR commonly uses associated (premultiplied) RGBA; some pipelines store straight values instead. Select explicitly when an alpha channel is supplied. Associated RGB is divided by the original alpha with no clipping. Zero-alpha nonzero associated emission cannot be represented by Kimo's straight-alpha plate and is rejected rather than lost. Without an alpha channel, the source data region is opaque. Padding outside it remains transparent.

A raw utility plate for a depth merge can select the same channel three times:

```json
{"source_path":"shot.exr","path":"depth.exr","part_index":1,"channels":{"r":"Z","g":"Z","b":"Z"},"domain":"data"}
```

The data mode forbids unpremultiplying numerical channels and never claims RGB primaries. A file containing normal components can instead route e.g. `N.X`, `N.Y`, `N.Z`; neither signed values nor HDR values are clipped. If you import these data plates in a managed Kimo project, explicitly set their input transfer to linear (0), their input gamut to the project's working gamut, and avoid any color effects or changes of resolution if exact numerical values are required. For color plates, use the shot's actual source color space, not automatically guessed metadata. The derived EXR holds straight float32 RGBA. Known source chromaticities are carried on color outputs, but no OCIO/IDT/ODT or gamut conversion takes place.

Both plates are cropped/padded to the original display window, then written at origin (0,0). A source display pixel at (display_x + x, display_y + y) is placed at output (x,y). Overscan outside the display window is not preserved. The operation never scales or interpolates. Different data windows remain aligned. The status includes the original data and display origins, mapped pixel count and decoded block count. Import the derived plates as regular media, then bind them as graph inputs (e.g. `depth_merge`, `alpha_composite`) and assign the appropriate interpretation. No project edit happens during extraction.

## Direct full-float timeline ingest

Ordinary EXR picture decoding is native and complete. A tolerated external decoder exit code is not used as evidence of a valid image: a missing, overlapping, corrupted or nonfinite pixel block aborts before a rendered output is published. The header-only import probe remains broad to permit explicit registered EXR workflows; it is not a pixel-validity check. Ordinary decoding rejects multipart/deep, named additional channels, subsampled or UINT samples, nonzero/cropped/overscan windows, mip/rip levels and unsupported encodings instead of choosing a part or silently placing a data window. The selected source is still resolved by the normal media engine and verified against any original media pin before decode. EXR clips bypass registered 8-bit preview proxies, while auto/analysis proxies already exclude stills. Large source-specific block work is admitted before allocation and EXR decode jobs are isolated from concurrent ordinary decode workers. The registered beauty/AOV workflow remains separate and takes precedence.

With the managed color pipeline enabled, straight float RGB (including signed values and HDR above one) and coverage are retained without quantizing. RGB without A is opaque. A file's explicit `kimoAlphaMode` text (`straight` or `associated`), or the exact native scene-linear beauty/shadowed-plate producer's alpha declaration, controls unassociation. RGB at nonzero associated A is divided by A before the explicit clip input color transform; associated nonzero RGB at A=0, conflicting tags and overflow fail, not clip. Unmarked external ordinary files retain the existing **caller-declared straight alpha** interpretation; if the file is actually associated, declare it through `extract_exr_channels` or the registered beauty workflow. No gamma, primaries, chromaticity, rendering intent or alpha inference from arbitrary pixels is performed. Linear working-space fit is alpha-correct; same-size fit retains original samples. Legacy unmanaged projects decode the same native samples, fit, then clamp and quantize RGBA8 explicitly.

`cargo test --locked -p kimo-core --test native_exr_still` includes an independent ASWF OpenEXR 3.5.5 fixture, 300×270 with four random-order PIZ tiles (two partial edge axes), mixed HALF/FLOAT, signed/HDR RGB and straight fractional or zero alpha. `python tools/validation/native_exr_still.py` regenerates and independently checks every stored sample. Tests exercise the actual native timeline cache and legacy conversion, real native PIZ RGB/associated beauty composition without preprocessing, transparent emission and unsupported-window refusal, a truncated later tile after a successful cache fill without replacing an old master, and actual original SHA pin creation and same-size tamper refusal. This is a bounded still profile, not general EXR codec coverage or a support claim for arbitrary deep/AOV assets.

## Limits and verification

- Flat single/multipart OpenEXR, selected part only, largest resolution level of supported tiled/scanline encodings, full sampling. No deep samples, no reconstruction of deep holdouts, no DWA support from the existing Rust EXR codec. Non-square pixels are rejected. This is not a multilayer native timeline source or a Cryptomatte parser.
- F16/F32 map to F32; unsigned integer samples must be exactly representable in float32 (e.g. an ID of 16777217 is rejected). Nonfinite mapped values and alpha outside 0–1 are errors. This is not a bit-preserving arbitrary ID/hash interchange.
- Memory, window dimensions, channels, header size and chunk tables are bounded for every part before chunk decoding. Files with deep or subsampled parts are rejected even if the selected part is flat; corrupt cross-part offsets cannot reach decompression. Only the selected part and largest level are decoded; output is staged before replacing the destination. Source overwrite is refused.
- The command handles one still/frame, not an automatic sequence relink or a deep compositor.

`cargo test --locked -p kimo-core --test exr_channel_extract` builds a real multipart EXR with mismatched nonzero data/display origins, a mixed HALF/FLOAT/UINT channel set, duplicate names in distinct parts, alpha and depth. It checks the exact derived pixel samples, preserved alignment, malformed unselected tile and cross-part chunk rejection, failure isolation, and managed native ingest. The tests are format/engine correctness evidence, not proof of competitive parity.

Reference: [OpenEXR Technical Introduction](https://openexr.com/en/latest/TechnicalIntroduction.html) (channels, display/data windows, associated alpha, deep vs. flat); existing dependency [exr 1.74.2](https://docs.rs/crate/exr/1.74.2) (flat multipart support and codec limitations).

For actual deep RGBA plates rather than flat named-channel extraction, see [deep merge, flatten and holdout](DEEP_EXR.md). The deep commands have a different file/channel contract.

## Reviewed Cryptomatte shot turnover (native editable timeline)

External CGI facilities often deliver an image sequence and separate per-frame
standard Cryptomatte ranks. `ingest_verified_cryptomatte_sequence` verifies a
whole reviewed shot in one transaction, instead of attaching dozens of stills
one at a time (a mixed or incomplete shot is refused). Kimo retains the original
beauty and ranks, and puts one editable, source-bound still plus the existing
native `cryptomatte_select` effect on the destination track per frame.

Use `manifest.json` in the canonical `kimo.verified-exr-sequence.1` profile,
with ordinary full-origin-zero FLOAT32 RGBA scene-linear frames
`frame_00001001.exr`, etc. The new `cryptomatte.json` file explicitly binds the
same reviewed beauty manifest and the exact per-frame original file hashes:

```json
{"schema":"kimo.verified-cryptomatte-sequence.1",
 "beauty_manifest_sha256":"<exact reviewed manifest.json SHA256>",
 "width":1920,"height":1080,"first_frame":1001,
 "rate":{"num":24000,"den":1001},"part_index":0,"layer":"cryptoObject",
 "frames":[{"frame":1001,"beauty_sha256":"<exact reviewed beauty SHA256>",
            "file":"crypto_00001001.exr","bytes":123456,
            "sha256":"<exact reviewed crypto SHA256>"}]}
```

```json
{"directory":"/absolute/reviewed/shot","manifest_sha256":"<exact SHA256>",
 "cryptomatte_manifest_sha256":"<exact SHA256>","track_id":"track_1",
 "record_start_frame":7,"selection":["character/hero","vehicle/wake"],
 "mode":"matte","dry_run":true}
```

Both strict manifests must give consecutive frames in identical order, exact
canonical names and explicit matching rational project frame rate/raster. Each
original rank file is a lossless flat selected part containing only the named
standard full FLOAT rank sets (contiguous 00..07), one full origin-zero display
window, and exact inline MurmurHash3_32/uint32_to_float32 manifest. The complete
inline **name-to-ID bit mapping remains the same across the shot**; an absent
object may have zero weight but its artist name must still be in the reviewed
manifest. The chosen names must exist on every frame and positive coverage
must sum within the real beauty's alpha using the existing strict native rank
reader. This deliberately does not infer IDs, normalize mixtures, resample maps,
look up external JSON manifests, or reconstruct mixed-pixel object's RGB.

For this initial shot profile, beauty is ordinary unlayered scene-linear FLOAT
RGBA, explicit straight or tagged associated alpha, matching chromaticities
and reference white, centered square pixels, and no camera/view/projection or
unknown semantic fields. Optional standard frame rate and recognized native
frame/clock markers must exactly match the reviewed frame and rational rate.
Sidecar rank-only full-display data
has no color, camera or timing semantics; optional `colorInteropID:"data"` is
accepted. A renderer with camera or other metadata must prepare this reviewed
ordinary raster profile explicitly. The paired manifest defines the shot's
raster and source-frame clock; it is **not** proof of external renderer camera
or segmentation accuracy. Additional Cryptomatte layers may be separate
reviewed shots, not silently combined; arbitrary pass stacks are not claimed.

The track must be empty, active and unlocked in a matching managed scene-linear
project. `dry_run:true` verifies everything without any project/history change.
Applying false creates the complete set of exact source identities and ordinary
editable effects in one transaction. Matte mode renders absolute selected
coverage as opaque grayscale; cutout mode replaces alpha with that coverage,
retaining the original straight beauty where nonzero (unmixing is not claimed).
Receipt includes original beauty and sidecar SHA, source and record frame, stable
inline manifest digest, native decoded beauty F32LE and absolute selected
coverage F32LE SHA for every frame. Persisted schema25 shot marker keeps reviewed
manifest/inline-map IDs, bytes and source clock distinct from editable record
placement; original beauty media pin is required and sidecar SHA retained. A
project FPS change that would reinterpret the reviewed source frame clock is
refused. The shot's record placement and existing selection effect remain
editable; the underlying original source and its hash are unchanged. The
reviewed shot profile is top-level only: nested/shared/frozen sequence ownership
and direct joins of arbitrary externally produced picture parts are refused.

Each decode uses actual bounded, guarded SHA-verified private beauty **and** rank
snapshots on the same checked pair (for the legacy still Cryptomatte path too).
No independent reopen of mutable beauty behind cached rank samples. Warm
Cryptomatte cache hits reverify full named original SHA, not a path/mtime-only
proof; render preparation and final native picture-sequence/video output
recheck the original sidecars as well. Unix nofollow/nonblocking and Windows
open-reparse-point regular-handle checks protect named file input; unsupported
links/reparse files fail closed. Before a new shot transaction commits, every
original and both manifest digests are rechecked. Late failures, stale
same-stat media, or changed pair membership cannot partially paste a shot.
Encoded original aggregate 4 GiB, at most 128 frames/4096 axis, 16 GiB decoded
aggregate, bounded rank pixel visits and the existing session/process memory
limits; native runtime retains at most the bounded one-frame cache, not the
whole shot's pixel data. No automatic high-end GPU or external facility
interoperability beyond this explicit verified profile is asserted.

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

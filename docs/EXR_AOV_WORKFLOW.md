# Feature-film plates: flat OpenEXR AOV extraction

CG renders often contain diffuse, specular, emission, depth, normals or object-ID channels in one OpenEXR file. A channel group name such as `lighting.diffuse.R` is not an OpenEXR *part*: a file can have many channel names within one part and many parts with their own data windows. Kimo's timeline ingest still accepts the existing flat, zero-origin, unit-sampled RGB(A) subset; use this explicit native preprocessing command to separate registered plates.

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

## Limits and verification

- Flat single/multipart OpenEXR, selected part only, largest resolution level of supported tiled/scanline encodings, full sampling. No deep samples, no reconstruction of deep holdouts, no DWA support from the existing Rust EXR codec. Non-square pixels are rejected. This is not a multilayer native timeline source or a Cryptomatte parser.
- F16/F32 map to F32; unsigned integer samples must be exactly representable in float32 (e.g. an ID of 16777217 is rejected). Nonfinite mapped values and alpha outside 0–1 are errors. This is not a bit-preserving arbitrary ID/hash interchange.
- Memory, window dimensions, channels, header size and chunk tables are bounded for every part before chunk decoding. Files with deep or subsampled parts are rejected even if the selected part is flat; corrupt cross-part offsets cannot reach decompression. Only the selected part and largest level are decoded; output is staged before replacing the destination. Source overwrite is refused.
- The command handles one still/frame, not an automatic sequence relink or a deep compositor.

`cargo test --locked -p kimo-core --test exr_channel_extract` builds a real multipart EXR with mismatched nonzero data/display origins, a mixed HALF/FLOAT/UINT channel set, duplicate names in distinct parts, alpha and depth. It checks the exact derived pixel samples, preserved alignment, malformed unselected tile and cross-part chunk rejection, failure isolation, and managed ingest (requires FFmpeg). The tests are format/engine correctness evidence, not proof of competitive parity.

Reference: [OpenEXR Technical Introduction](https://openexr.com/en/latest/TechnicalIntroduction.html) (channels, display/data windows, associated alpha, deep vs. flat); existing dependency [exr 1.74.2](https://docs.rs/crate/exr/1.74.2) (flat multipart support and codec limitations).

For actual deep RGBA plates rather than flat named-channel extraction, see [deep merge, flatten and holdout](DEEP_EXR.md). The deep commands have a different file/channel contract.

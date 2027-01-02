# Verified native cinema picture Track File (2K/24)

This is a **picture Track File** delivery and exact extraction/QC profile, not an entire DCP or an automatic scene-to-display mastering transform. The source operator must explicitly review the intended display-linear grade. No claim of DCI certification, projector calibration, HDR, theatrical color approval, encryption/KDM, CPL/PKL/AssetMap, audio, stereoscopic, arbitrary MXF/JPEG2000, or 4K support is made by this contract. W36's separate native cinema sound track can be reviewed alongside it; this tool does not assemble or synchronize a DCP package.

## Native delivery

`export_verified_cinema_picture_track`:

```json
{
  "dest_dir": "C:/reviewed/picture-track",
  "input_profile": "reviewed_d65_48nit_display_linear",
  "start_frame": 24,
  "frame_count": 48,
  "max_component_rmse_codes": 4,
  "max_error_codes": 64,
  "max_work_mib": 512
}
```

The current project must have exactly a 2048×1080 raster and 24/1 record clock, current-quality managed linear resampling and Rec.709 D65 or P3-D65 working gamut. The operator is declaring that the actual evaluated working-linear RGB pixels are intended **relative display-linear** RGB, with D65 neutral white at 48 nits. The profile deliberately does not interpret an arbitrary scene-linear file as finished footage without that explicit declaration; output transfer settings are not applied. The admitted RGB components must be finite within 0..1, and every record pixel opaque; no black fill of timeline gaps, no implicit tone mapping, chromatic adaptation, gamut clipping, arbitrary display LUT or external display transform. The source Rec.709 gamut lies within the P3-D65 display limit; the second profile uses P3-D65 directly. Wider/different-white sources need explicit, reviewed conform upstream. Unreviewed external graphics/materials/resources/3D/nested canonical/multicam paths are refused; render and review them as pinned native plates first. All original media assets in the project, including unused items, must be individually full-content pinned.

The input RGB is converted in f64 via its declared D65 RGB-to-XYZ matrix, then the absolute 48 nit relative/52.37 normalization and 2.6 power apply per tristimulus:

```
XYZrel = RGBtoXYZ_D65 * intended_display_linear_RGB
q = 4095 * (XYZrel * 48 / 52.37) ** (1 / 2.6)
```

The mathematically zero Z contribution of the P3 red primary is exactly zero, not a binary-decimal negative roundoff. Source out-of-domain or unrepresentable coordinates are refused, not clamped. Nearest-even quantization operates outside an explicit ±1e-10-code refusal band around ambiguous transcendental half-code boundaries. The canonical pre-compression XYZ12 inventory is interleaved U16LE with code values 0..4095; the private codec handoff uses FFmpeg's `xyz12le` high-12-bit packed layout (four low zero bits), `+xyz12le` disables implicit pixel-format conversion. The physical profile follows the [ASWF ColorInterop DCDM G2.6-XYZ-D65 display encoding recommendation](https://github.com/AcademySoftwareFoundation/ColorInterop/blob/main/Recommendations/02_DisplayColorSpaces/DisplayColorSpaces.md) and the bounded 2K codestream constraints in [DCI DCSS §4.3](https://dcss.dcimovies.com/latest/dcss.html). It does not bake an Academy ODT or certify the display.

The native codec is OpenJPEG's Cinema2K 24 mode, irreversible 9/7 JPEG2000; compression is **lossy**. The engine independently decodes every complete actual bitstream through FFmpeg's native JPEG2000 decoder and compares every reconstructed XYZ component against the quantized source. Default maximum RMSE is 4 codes **per component**, peak 64 codes across all components; optional thresholds may be tightened or chosen within the explicit hard profile (component RMSE 0.01..8, peak 1..128). A quality violation refuses publication. The manifest retains both complete canonical source and decoded raster SHA-256, per-component and aggregate RMSE/peak, physical codestream hash/byte count and ordered tile lengths for every edit unit. Different legitimate decoder implementations may differ by small code rounding; the proof measures that discrepancy separately, not a false lossless claim.

## Physical track verification

Every unwrapped raw J2C is required to have complete SOC/SIZ/COD/QCD/TLM, ordered three SOT/SOD tile parts and terminal EOC: single tile, zero origins, 2048×1080, three unsigned full-resolution 12-bit components, Rsiz=3, CPRL, one layer, 9/7, five levels, 32×32 codeblocks, exact configured precinct profile and bounded lengths. No unknown component overrides, ROI, extra tiles or truncated/trailing packets. Frame bytes at most 1,302,083 and each component tile part at most 1,041,666. The actual JPEG2000 decoder checks complete native output; marker checks alone are not a compression-quality test.

The SDK writer uses a fresh non-nil asset UUID, SMPTE plaintext OP-Atom MXF, and exact 24/1 sample/edit rates. Both actual RGBA and J2K picture subdescriptors explicitly carry 12-bit XYZ layout, rather than accepting the SDK's all-zero default PixelLayout. The SDK independently reopens the resulting actual indexed essence and checks each original codestream byte. Kimo also streams every physical KLV independently: primer tag mappings, source-package UMID, linked RGBA/J2K descriptor geometry/precision/layout/coding, partition links/operational pattern, all actual codestreams, exact variable-rate index entry offset/flags and terminal RIP. No extra essence or ignored trailing data. Full MXF hash, descriptor hashes and physical index offsets are in the result. The strict profile is deliberately narrower than arbitrary otherwise-valid JPEG2000 MXF tracks.

For bounded original identity, the engine takes private full-SHA verified copies of every pinned original under the stage, preserving asset IDs, source clocks and extensions in a render-only project clone. Proxy entries are removed on that clone, not the live project. It renders only the private original path, verifies the private originals and original project sources again, and removes temporary original copies, codec tools and intermediate raw/codestream files before publishing. No file/asset/project state changes in the user's working project. The conservative work budget covers both compressed copies, one complete raw frame, bounded executable copies, metadata, and exact original snapshot bytes. Frame count is 1..96 at once; `max_work_mib` 64..1024 (default 512; smaller bounds may refuse). This first reference profile intentionally caps the staged work rather than silently allowing huge source copies. Output is atomically no-replace, in a new absolute directory with existing parent on Windows/Linux. A competing destination, changed source, corrupt/wrong metadata, nonrepresentable grade or codec/quality failure leaves no partial final product and does not replace a previous master.

## Extraction / source review

`extract_verified_cinema_picture_track`:

```json
{
  "path": "C:/reviewed/picture-track/picture.mxf",
  "source_sha256": "<independently reviewed complete file SHA-256>",
  "edit_units": 48,
  "dest_dir": "C:/reviewed/extracted-picture",
  "max_work_mib": 512
}
```

Copies one exact reviewed external MXF to private immutable staging, reopens native indexed essence via the optional pinned SDK, checks the physical MXF and every J2C against the actual extracted bytes, and fully decodes every native XYZ12 raster. The original file is rehashed before publication. The new directory contains `codestreams/frame_*.j2c` and `manifest.json`. Source asset UUID and every full codestream/native decoded code SHA are retained; no guessed original uncompressed data, grade or original timeline placement is reported. Because the picture track does not contain the original uncompressed raster, extraction cannot report quality against that unavailable source. It is not automatic generic import to the timeline or conversion to RGB.

## Optional trusted tools

The source-built SDK adapter is separate from the sound bridge. See `tools/asdcp/README.md` for pinned CineCert SDK provenance and license. Build `kimo_asdcp_picture` against the unchanged CineCert `rel_2_13_2` commit `d53aac87d1e52d71bbc47631911e75e01e6ad328` using its optional CMake target. Configure the actual reviewed local executable and full SHA-256 in Kimo's environment:

- `KIMO_ASDCP_PICTURE_BRIDGE` and `KIMO_ASDCP_PICTURE_BRIDGE_SHA256`
- `KIMO_CINEMA_FFMPEG` and `KIMO_CINEMA_FFMPEG_SHA256` (trusted installation supporting libopenjpeg encoder and native `jpeg2000` decoder)

Both tools are hash-verified while copying to the private stage and rechecked around fixed invocations; no caller-supplied executable path in an MCP argument or shell invocation. Use a self-contained or compatible trusted installed FFmpeg runtime; its normal system shared-library prerequisites still apply. No new mandatory dependency is added to the engine. The supplied CMake target is Windows/Linux buildable; the Linux native proof is not a Windows SDK certification.

## Independent actual proof

`tools/validation/openjpeg_xyz12_decode.c` is a small independent direct OpenJPEG SDK reference decoder, not linked into Kimo. Compile using reviewed OpenJPEG v2.5.3 public headers/library (https://github.com/uclouvain/openjpeg/tree/v2.5.3). For Linux, reviewed installed libopenjp2.so.7 v2.5.3 plus the matching `openjpeg.h` and generated `opj_config.h` suffice:

```sh
cc -O2 -I/absolute/openjpeg-2.5.3/include tools/validation/openjpeg_xyz12_decode.c \
  -l:libopenjp2.so.7 -o /absolute/reference/openjpeg_xyz12_decode
PYTHONDONTWRITEBYTECODE=1 python tools/validation/native_cinema_picture_stock.py \
  --engine /absolute/verified/kimo-mcp --bridge /absolute/kimo_asdcp_picture \
  --decoder /absolute/reference/openjpeg_xyz12_decode \
  --asdcp-unwrap /absolute/asdcplib/build/src/asdcp-unwrap \
  --mount /absolute/reviewed/mthood.webm --speedboat /absolute/reviewed/speedboat.webm \
  --out /absolute/new/proof-directory
```

The proof uses actual CC0 Mount Hood (Pastelitodepapa) and speedboat (bellergy) frames independently scaled/graded to intended relative display-linear 2K, not claimed newly captured 2K/HDR imagery, plus an exact D65 numeric chart with saturated primaries. The Kimo first plate applies a native -1 stop grade. The official OpenEXR Python SDK checks the actual complete working float raster against the separately authored source and exact grade; independent matrix/power computes the complete precompression XYZ12 SHA. The official CineCert CLI independently unwraps the actual physical MXF; a direct official OpenJPEG SDK reader and a separate FFmpeg native JPEG2000 reader each decode every complete extracted code raster, and report both source distortion and inter-decoder difference. Actual same-stat original source mutation, corrupt reviewed MXF, forged physical XYZ layout, unpinned external, unsupported rate, out-of-display, transparent record gap, tight quality, work budget, prior occupied destination and a real competing destination are refused without corrupting the source or prior output. A single reviewed input fixture group can be reused by `--fixture-dir` to avoid duplicate full-resolution source raws; each exact authored file hash is revalidated. Evidence outputs retain actual track, native codestreams, full-code receipts and a display-only sRGB panel. They do not imply visual color approval or a full-compliance theater exhibition test.

**Foreign-file admission hardening:** a caller's complete reviewed SHA is not parser authorization. The private exact MXF is first fully scanned by Kimo for actual bounded header/body/footer partition extents, interpreted primer UL mappings, linked descriptors, all actual native codestreams, exact VBR index entries and terminal RIP *before* invoking the external SDK reader. The subsequent SDK extraction is cross-checked against the complete physical preflight. Claimed oversized header/index allocations are refused while the actual file remains small. Live source leaf paths are read only through regular-file, nofollow/nonblocking bounded handles; the source itself cannot be a FIFO, symlink or oversized substitution. Native source-specific probes run on private immutable snapshots only. The proof tests both newly reviewed malformed physical header/primer data and adversarial fixture leaf replacements.

# Verified packed RGB10 printing-density DPX plates

This is a narrow native film-scan/film-out interchange contract, not an automatic scanner IDT, arbitrary DPX decoder, or claim of SMPTE certification. It is separate from generic image import and preserves the exact source before rendering; it does not turn SDR stock into acquired film latitude.

## Reviewed admission

`ingest_verified_dpx_sequence` accepts an absolute directory, a separately reviewed `manifest_sha256`, an empty unlocked ordinary picture `track_id`, an exact integer `record_start_frame`, and optional `dry_run`. The directory contains `manifest.json` and locally named DPX files, with no escaping/symlink members. Example manifest (hashes are placeholders):

```json
{
  "schema": "kimo.verified-dpx-density-sequence.1",
  "width": 2048,
  "height": 1080,
  "rate": {"num": 24000, "den": 1001},
  "first_frame": 1001,
  "profile": {"source_gamut": 3, "black_code": 95, "white_code": 685, "density_gamma": 0.6},
  "frames": [{"frame": 1001, "file": "scan.001001.dpx", "bytes": 8849024,
              "sha256": "<reviewed complete file SHA-256>",
              "native_rgb10_u16le_sha256": "<optional reviewed decoded RGB10 SHA-256>"}]
}
```

The project must be current-quality, managed scene-linear with linear resample enabled, matching exact record rate and raster, with working Rec.709 or ACEScg. The explicit source gamut is one of Rec.709 (0), Rec.2020 (1), P3 D65 (2), ACEScg AP1 (3) or ACES AP0 (4). Reference black and white are integer codes `0 <= black < white <= 1023`; density gamma is finite in `[0.1,4]`. Every contiguous frame has its own original asset ID and single-frame placement at the destination. Source numbering, complete original file digest and canonical code digest are persistent and unaltered by timeline reordering. Project wire schema 33 is required only for persisted verified DPX contracts; old unbound projects retain their existing wire/render behavior.

The native header path admits V1.0/V2.0, SDPX big-endian or XPDS little-endian, orientation 0, one unsigned RGB descriptor 50, 10 bits, filled method-A packing 1 and no compression. The transfer and colorimetric tags both explicitly say printing density (1). The source primaries and density mapping are separately declared in the reviewed manifest; a header cannot determine either. The generic header is 1664 bytes; supported industry-header lengths are 0 and 384 bytes. Header/user lengths, exact data offset, declared file size, row and image padding and complete raster extent are checked. The unused two low bits of each packed RGB word and padding bytes must be zero. Contradictory reference code ranges are rejected. This is not support for arbitrary DPX packing, float/alpha, chroma-subsampled, RLE, nonzero orientation, multiple elements, or other transfer/colorimetric descriptors.

Canonical native raster digest: SHA-256 of every decoded pixel's original unsigned 10-bit R, G, B codes in raster order, each represented as a little-endian U16. It is independent of file byte order, with no RGBA8 intermediary. Both file bytes and native decoded raster are pinned; a same-size/same-timestamp original mutation is not an eligibility shortcut. Each reviewed source is verified before decode/cache replay and again before protected publication. Moving the original requires the ordinary exact content-verified media relink/package flow; there is no DPX-proxy or name-based replacement. Dry run does the complete preflight and returns receipts without changing the project or timeline. A failed file or occupancy/lock/profile check commits nothing.

## Explicit relative density

For code `c`, decode to positive scene-relative source light:

```
L = 10 ** ((c - white_code) * 0.002 / density_gamma)
```

White maps exactly to unity. Black identifies the declared reference position and is finite positive, **not** a subtracted or clipped scanner noise pedestal. Codes below reference black remain legal and positive; above white remains over-unity. The explicit source-to-working gamut matrix operates in scene-linear f64 before a single F32 storage boundary. Signed working-gamut excursions are preserved. The inserted plate is opaque. No display transform, white-luminance scaling, scanner characterization, invented camera metadata, or automatic tone mapping is applied. Normal creative scene-linear processing follows the Kimo source boundary. Generic input-colour overrides, per-clip registered EXR/reframe/audio-only routes, and unreviewed nested, canonical, multicam, layer-reference or matte source routes are refused for these bindings.

## Reciprocal physical DPX output

`export_verified_dpx_sequence` accepts a new absolute `output_dir`, exact `start_frame`, `frame_count`, explicit `profile` with the same fields, `byte_order` (`big` or `little`) and optional `max_output_mib`. It evaluates actual working-linear record frames with transparency rather than black-filling gaps, transforms to the declared output gamut in f64, and inverts the relative density equation. Only opaque, finite positive source-gamut values whose nearest code is in 0..1023 are representable. Nearest-code quantization uses ties-to-even outside a deliberately refused ±1e-10-code half-boundary uncertainty band; neither an unreliable transcendental tie nor out-of-range/negative/zero/transparent content is silently clipped. Exporting creative scene values is a quantization, not the promise of arbitrary source-bit reciprocity. The unchanged same-gamut verified-source round-trip is an independently verified case.

Written files are strict V2.0 method-A printing-density DPX in the requested byte order, without fabricated scanner/film metadata. Each staged file is reopened, independently hashed and redecoded for its complete native code inventory. The matching reviewed ingest-compatible manifest is written beside the images. The exact originals remain read-only; previous outputs are never overwritten. A partial, unrepresentable or changed-source attempt leaves no final sequence directory. This does not include audio, a calibrated film recorder LUT, or complex DPX ancillary metadata reproduction.

## Scope and independent evidence

`tools/validation/verified_dpx_density_stock.py` prepares both endian formats through FFmpeg's real DPX encoder with authored printing-density tags; independently decodes every native RGB10 code with FFmpeg and also checks the physical packed words. Fixture controls contain all 1,024 code values in each channel. Stock derivatives come from reviewed CC0 Mount Hood (Pastelitodepapa) and speedboat (bellergy) source videos; their positive relative density exposure encoding is newly authored and does not claim original film/HDR acquisition. The actual engine's complete FLOAT32 raster is read by the official OpenEXR Python SDK and compared with a separate mathematical density/gamut oracle. Exact source-code reimport/export, signed working excursions, over-unity values, reload/relink, same-stat corruption, and strict header and reciprocal refusals are checked by the real public MCP interface. Prior readers must reject the new project schema where the binding is present rather than silently falling back to generic DPX decoding.

Run in the repository with an installed OpenEXR SDK, NumPy, Pillow and FFmpeg:

```sh
PYTHONDONTWRITEBYTECODE=1 python tools/validation/verified_dpx_density_stock.py \
  --mount /absolute/reviewed/mthood.webm --speedboat /absolute/reviewed/speedboat.webm \
  --legacy-engine /absolute/w35/kimo-mcp --engine /absolute/candidate/kimo-mcp \
  --out /absolute/new/evidence-directory
```

The independent proof also tests the portable verified original-media package with the original source directory moved offline, including ordinary relative-path `.kimo` reload. Unbound generic import of the same DPX must still refuse. A revised explicit density interpretation is visible in `project_diff`; clip-only merge cannot silently discard the profile, and ordinary editorial locator handoffs (EDL, OTIO, AAF picture) refuse when they cannot carry the reviewed density contract. Native rendered plate output remains available.

The final W36 candidate (`bcc15d1a`, SHA-256 `d31f9b8914bd79dedf150b5b659f130726c4b8298e2ea311aa2e098a934f8fb5`) passed on FFmpeg-authored real CC0 stock derivatives and all-code fixtures, using the official OpenEXR SDK 3.5.5: every sample in 32 complete 128×80 FLOAT32 RGBA working rasters matched the independent oracle with zero differing words (5,242,880 bytes). Four frames in each output endian had identical physical native RGB10 codes (327,680 total packed-raster bytes). Wide-primary controls preserved 34,387 negative and 28,503 over-unity working RGB values. Earlier SDR8, SDR10 and explicit scene HLG original-native bindings retained their exact 9,215-byte serialized registry and twelve complete identical SDK rasters (1,179,648 bytes). Those prior comparisons were recorded against accepted W35 before retiring the executable; `--legacy-proof` permits reusing that captured baseline with checked source/raw/wire SHA identities. The separate actual public handoff test included semantic density diff visibility, clip-only merge refusal, and five locator-format refusals. This certifies the declared profile, not universal DPX, camera colour science, studio colour approval or general feature parity.

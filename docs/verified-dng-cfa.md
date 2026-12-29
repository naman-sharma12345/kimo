# Reviewed native DNG Bayer acquisition plates

`ingest_verified_dng_sequence` admits a bounded directory of **uncompressed
classic TIFF/DNG Bayer CFA originals**, without using an RGB8 still decoder.
This is a deliberately narrow, explicitly reviewed camera-source
interpretation, not a universal camera RAW/photo-development tool or a
camera characterization system. It does not infer a missing camera profile,
automatically white balance, assume an ACES IDT, repair clipped photosites,
perform denoising/lens/opcode correction, or apply a display output transform.

Example manifest:

```json
{
  "schema": "kimo.verified-dng-cfa-sequence.1",
  "width": 256,
  "height": 256,
  "rate": {"num": 24000, "den": 1001},
  "first_frame": 1001,
  "profile": {
    "camera_model": "Reviewed camera calibration",
    "cfa_pattern": [0, 1, 1, 2],
    "black_level": [{"num": 64, "den": 1}, {"num": 65, "den": 1},
                    {"num": 66, "den": 1}, {"num": 67, "den": 1}],
    "white_level": 3072,
    "xyz_d65_to_camera": [
      {"num": 1, "den": 1}, {"num": 0, "den": 1}, {"num": 0, "den": 1},
      {"num": 0, "den": 1}, {"num": 1, "den": 1}, {"num": 0, "den": 1},
      {"num": 0, "den": 1}, {"num": 0, "den": 1}, {"num": 1, "den": 1}
    ],
    "as_shot_neutral": [{"num": 3127, "den": 3290}, {"num": 1, "den": 1},
                        {"num": 3583, "den": 3290}],
    "demosaic": "malvar_he_cutler_5x5_mirror"
  },
  "frames": [{
    "frame": 1001, "file": "shot.001001.dng",
    "bytes": 123456,
    "sha256": "<externally reviewed full file SHA256>",
    "native_cfa_u16le_sha256": "<optional externally reviewed physical mosaic SHA256>"
  }]
}
```

The identity matrix above is only a demonstrative calibration, **not a
generic real camera matrix**. Each actual DNG's complete header calibration
must agree exactly with the reduced-rational reviewed profile. The
single-illuminant camera-to-XYZ relationship must be well-conditioned. The
declared measured AsShotNeutral ratios must agree with the camera's D65
matrix response; no independently guessed white balance is applied. The
profile is explicit even if all DNG tags happen to exist.

Use the exact manifest SHA-256, absolute directory, an empty active unlocked
ordinary picture track, and integer `record_start_frame`. The project must
use current managed scene-linear linear resample, identical exact record
rate and active canvas size, working Rec.709 or ACEScg. Dry run performs the
full admission without mutating history or the project. Every member gets
its own full-hash-bound original asset and single record-frame cut. Source
numbering remains separate from the record grid.

## Physical source contract

* Classic TIFF, one complete primary CFA IFD, DNG 1.1 through 1.4, both
  byte orders, explicit orientation 1, one unsigned uncompressed sample,
  12-, 14- or 16-bit original precision.
* Four rectangular Bayer phases (RGGB/BGGR/GRBG/GBRG), exact 2x2 repeating
  black, CFA plane mapping RGB, WhiteLevel, signed 3x3 ColorMatrix1, single
  D65 calibration illuminant and AsShotNeutral. No second matrix/illuminant,
  camera calibration other than explicit identity, alternate scale,
  nonzero baseline exposure, linearization or opcode list.
* Explicit exact ActiveArea and default crop equal to the complete ActiveArea.
  TIFF row-byte and strip extents, all data/IFD/tag spans, offsets, bounded
  zero padding, no overlaps or secondary images, and per-row packed fill
  bits are checked. TIFF packed 12/14-bit rows are MSB-first independently
  of file byte order; sixteen-bit words follow the declared byte order.
* Source limits: dimensions 4..4096, maximum 512 strips, 128 MiB/member,
  512-member sequence and 16 GiB total. The decode planner bounds combined
  physical source, mosaic, active development and output working memory.
* Canonical physical SHA-256 covers every original photosite in full sensor
  raster order, including masked margins, each represented as unsigned
  little-endian U16. The original file's complete digest must match before
  preparation, on warm reuse, and before protected publication; an equal
  size/timestamp is not a shortcut. Relink and package require exact file
  identity, native metadata and calibration, not replacement-by-name.
* Persisted RAW calibration requires project wire schema 34. Older projects
  with no new binding retain their old wire. Generic unreviewed DNG import
  and proxy/nested/alternate layer-source routes are refused, as are locator
  handoffs that cannot encode the reviewed CFA source interpretation.

## Native scene-linear development

The Adobe DNG specification (1.4, pp.20, 27, 77, 79–81) anchors CFA and
repeating-black metadata at the top-left of **ActiveArea**, not the stored
sensor raster origin. With one physical sample plane, each active sample
uses the common denominator:

```
normalized = (physical_code - repeated_black_at_active_xy) /
             (WhiteLevel - maximum_repeated_black)
```

Unlike a clipped photographic reference rendition, this explicitly extended
scene-domain profile retains finite sub-black and over-white values. It does
not claim to reconstruct clipped or unmeasured sensor data. Demosaic uses
Malvar–He–Cutler (2004) gradient-corrected linear 5x5 kernels, with original
measured channel unchanged, and whole-sample symmetric mirror **inside the
ActiveArea only**. No physical masked margin leaks into reconstruction.
Camera-native F64 channels are mapped via the exact reviewed inverse
XYZ-D65-to-camera matrix, then into Rec709 or Bradford-adapted ACEScg; only
the final working RGBA is stored as Float32. Alpha is opaque.

Reference specification: Adobe, *Digital Negative Specification*, September
2012, version 1.4.0.0, pp.20, 27, 77, 79–81.
<https://www.kronometric.org/phot/processing/DNG/dng_spec_1.4.0.0.pdf>.
Kernel: H. S. Malvar, L.-w. He, R. Cutler, *High-quality linear interpolation
for demosaicing of Bayer-patterned color images*, ICASSP 2004.
Independent BSD-3-Clause Colour Demosaicing reference:
<https://colour-demosaicing.readthedocs.io/en/latest/generated/colour_demosaicing.demosaicing_CFA_Bayer_Malvar2004.html>.

## Independent proof

`tools/validation/verified_dng_cfa_stock.py` authors physical controlled
Bayer sensor derivatives of verified CC0 Mount Hood (Pastelitodepapa) and
speedboat (bellergy) stock, plus an exhaustive native-code control; these
are **not captured native RAW footage** or evidence of newly acquired
sensor precision. The actual LibRaw SDK (rawpy) checks every physical native
word and reported Bayer phase, tifffile independently checks the exact
stored TIFF descriptors including odd ActiveArea origin, and Colour's
published demosaic evaluates every active pixel using a reflection halo
before comparison with actual native Float32 OpenEXR SDK outputs. LibRaw
may align an odd crop to even coordinates; its exact full physical sensor
codes and corresponding Bayer phase are independently tested, while the
exact DNG ActiveArea is retained from the TIFF descriptors, not the
LibRaw-rounded visible crop.

The proof uses all four Bayer phases, both endian variants for each precision,
all 65,536 16-bit values, all 16,384 14-bit values and all 4,096 12-bit values,
physically different masked margins with identical active data, and actual
negative/over-unity working values. It checks reload, exact relink,
verified source packaging, stale warm source refusal, generic unbound
refusal, malformed/contradictory metadata and packed fill, strict schema and
editorial handoff. Prior native DPX schema33 registry and complete SDK
picture hashes are independently compared to retained accepted W37 baseline.

Dependencies used by the proof: LibRaw via rawpy, tifffile, Colour and SciPy,
official OpenEXR Python SDK, NumPy, Pillow, FFmpeg. No new mandatory runtime
dependencies. Run with the prior-accepted exact proof directory:

```sh
PYTHONDONTWRITEBYTECODE=1 python tools/validation/verified_dng_cfa_stock.py \
  --mount /reviewed/mthood.webm --speedboat /reviewed/speedboat.webm \
  --engine /candidate/kimo-mcp --legacy-proof /accepted/w37/dpx-baseline \
  --out /new/evidence
```

The final integrated W38 production candidate `ecd1674e2f37` (SHA-256
`c93ff830a693d3d6395454b41bdc9bb0e06690bcea8aa1642767e074fe724bf4`)
passed the actual native proof with LibRaw **0.22.2** (rawpy 0.28.0),
tifffile 2026.12.12, Colour Demosaicing 0.2.7, SciPy 1.17.0 and
OpenEXR SDK 3.5.5. Nine independently decoded physical sources contained
613,080 exact original CFA samples; 39 complete 256x256 Float32 RGBA
native SDK rasters (10,223,616 words) matched the independently developed
working oracle with **zero differing words and zero maximum absolute
error**. Across the 12 initial Rec709 and ACEScg comparisons, 23,068 negative
and 1,173,321 over-unity RGB values were preserved. Two distinct physical
sensor margins produced exactly equal developed pixels. Thirty-four typed
refusals included same-size/same-timestamp warm-source mutation, invalid
calibration/packed fill, edited schema/locator handoff, FIFO/symlink/oversized
source, and separate verified-package FIFO/symlink/oversized-source and
oversized staged-blob checks. Originals and preexisting package contents
were restored and independently checked. Four complete prior accepted W37
DPX rasters and their 2,287-byte schema33 interpretation registry stayed
bit-identical, and the accepted old reader correctly refused schema34.
The actual proof JSON SHA-256 is
`268d1e558054a911bf523d8841385d2a2efcda68abda8ab71a59c16318cd8f03`.
The native stock visual panel SHA-256 is
`a1c0c9a3797eaf1a81da2fb931e2a5107983bd90170665d19178bada5a4aee85`.
This certifies the explicitly admitted DNG workflow, not general RAW or
comparative commercial-editor superiority.

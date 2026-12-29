# Reviewed foreign OP1a native editorial source admission (W40)

`ingest_verified_foreign_op1a_source` creates a new **detached, portable,
editable** project from one explicitly reviewed, independently authored
broadcast picture and sound source. It does not replace the current open
project. It is the inverse editorial admission workflow, not an assertion
of generic OP1a compatibility and not a lossless VC-3 encoder.

## Reviewed profile, scope and contract

* One 1920×1080 progressive square-pixel 25/1 frame-wrapped OP1a source,
  VC-3 CID 1235 (DNxHD 185x), fixed byte count per edit unit. Legal 10-bit
  planar 4:2:2 BT.709 component coding, physically co-sited chroma. One
  material package, one internally linked file source package, matching
  non-drop material and file-source clock; no external essence references,
  extra tracks, unknown graph or unsupported coding. One or more actual
  body partitions, bounded KLV/primer/descriptor/index/RIP validation.
* Exactly two physically identified discrete 48 kHz mono PCM24 essence
  tracks with actual linked standard FL/FR stereo MCA labels. Each edit
  unit contains exactly 1,920 samples from each channel, including silence.
  Native audio is assembled in a stereo PCM24 WAVE file without truncation,
  implicit channel replication, normalization, resampling, or an invented
  BWF recorder time reference.
* Explicit caller-selected `reviewed_rec709_100nit_ideal_black_bt1886`
  interpretation. These are reviewed intended display-relative values, not
  a camera scene-referred IDT or an automatically inferred display ODT.
  Legal Y 64–940, Cb/Cr 64–960 are retained as original decoded physical
  code words. Co-sited even chroma positions are exact, with linear odd
  interpolation and replicated right edge. The BT.709 inverse matrix and
  signed ideal-black BT.1886 power extension are evaluated in Float64,
  then Float32, retaining negative and over-one working RGB even when the
  legal YUV source lies outside the RGB unit cube. The optional ACEScg
  working conversion uses the existing managed-color transform. No
  RGBA8/RGBA16 intermediate, hidden clip or guessed source transform.
* A non-drop source timecode is a **source label**, retained down to the
  first frame and exact native ordinal. It is distinct from the caller's
  timeline record start. No fabricated capture clock or physical exposure
  claim. Source/record picture boundaries are exactly the admitted 25fps
  grid; editable linked sound uses the existing 48k sample lattice.
* First implementation admits at most 128 source frames, bounded source
  byte extent, and explicit max_work_mib (192–2048, default 512, including
  conservative working headroom). Larger, unsupported, mismatched,
  ambiguous, clipped physical native code or stale source refuses rather
  than falling back to a nominal format.

## Native command example

```json
{
  "source_path": "/reviewed/foreign-master.mxf",
  "source_sha256": "<complete externally reviewed lowercase SHA-256>",
  "input_profile": "reviewed_rec709_100nit_ideal_black_bt1886",
  "audio_role": "stereo_FL_FR",
  "record_start_frame": 7,
  "dest_dir": "/project/new-editable-foreign-source",
  "max_work_mib": 512
}
```

Requires the optional trusted BBC BMX (mxf2raw, exact 1.6.0
profile) and FFmpeg executables, selected by absolute paths and full
reviewed hashes via `KIMO_OP1A_BMX_READER`, `KIMO_OP1A_BMX_READER_SHA256`,
`KIMO_OP1A_FFMPEG`, `KIMO_OP1A_FFMPEG_SHA256`. This does not add a
mandatory dependency, alter the W39 authoring profile, or assume a Kimo
private source manifest. Kimo first captures and validates a bounded
immutable copy, including its complete physical metadata graph and
constant-byte count index, before external SDK extraction. Actual BBC
extracts are checked against physical coded essence and source clocks.
Each extracted VC-3 ordinal's native code raster is independently
cross-checked against direct indexed MXF decoding. The lossy original
VC-3 picture encoding is explicitly **not** mathematically lossless;
the admitted code plate exactly retains its physically decoded output.

Destination is fresh and atomically published after complete validation.
The package contains:

* `original.mxf`: immutable, byte-identical reviewed source, inert in
  the editor (not a generic unreviewed playback asset).
* `picture.kimoyuv10`: verified timed native planar code asset, custom
  explicit 80-byte header, exact original SHA/timecode/frame count and
  full per-ordinal native code words. Generic unbound admission is refused.
* `audio.wav`: exact native stereo PCM24 samples, complete source pin.
* `project.kimo`: conditional schema 36, managed linear picture clip
  plus editable linked stereo audio clip, both placed at the reviewed
  record start. Three stable original/derived media IDs and complete
  provenance pins. Same-size, same-mtime mutations cannot reuse a warm
  frame or silently validate a different source. Existing supported
  linked trims/moves/slips keep the frame/sample clock; unsupported
  picture retimes, nesting, gamut reinterpretation, proxies and generic
  timeline locator handoffs refuse. Use exact verified media package
  collection/relink; unmodified older projects need no schema bump.
* `manifest.json`: reviewed declaration, physical metadata and index
  evidence, actual native decoded and coded bytes, exact stereo roles
  and per-edit-unit VC-3/native YUV/left/right SHA-256, tool identities,
  output project/hash and linked timing.

The audio source remains the ordinary existing linked stereo decoder,
not the separate native_pcm_clock certificate (which deliberately does
not allow A/V-linked members). Registered WAV consumption first takes
a bounded full-pin exact immutable copy into a private, create-new
staging directory. The ordinary 48 kHz decoder and creative DSP use this
private copy, not mutable live pathname; full related source triple and
private integrity are rechecked. Partial audio/mux uses the existing
bounded reference mixer; ordinary unrelated legacy paths are unchanged.
Master gain/limiter and authored effects are not claimed bit-identical
to raw source PCM. Neutral source and pre-filter PCM and low-level
neutral mix can be measured independently.

## Independent proof

`tools/validation/verified_foreign_op1a_stock.py` uses two explicitly
reviewed CC0 stock derivatives, two controlled independent native technical
frames, controlled integer PCM24 (no music), actual independently authored
BBC raw2bmx MXF with single body partition, actual mxf2raw report, direct
FFmpeg planar code oracle and OpenEXR SDK Float32 pixel reads. It compares
all native raster words and all source-channel samples, authentic source
timecode and physical coded bytes, exact linked trims/undo/reload/relocation,
generic verified collection/open/relink and same-stat adversarial changes.
It includes pre-SDK hostile metadata/refusal with reader/FFmpeg config absent
and a controlled decoder-time live PCM swap proving actual consumed private
snapshot pixels/PCM remain exact even while a same-size decoy temporarily
occupies the original audio path. Actual encoded range PCM24 is independently
demuxed and compared, not inferred from an export success message.

This profile does not claim generic interlaced MXF, DNxHR, arbitrary
container essence graph, 59.94/23.976 clocks, alternative MCA/immersive
roles, non-709 color interpretations, camera-log acquisition, or general
studio interoperability.

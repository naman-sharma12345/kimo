# Verified detached 1080p25 DNxHD185x OP1a master

`export_verified_op1a_master` is a strict one-profile editorial/broadcast
mastering operation. It creates a **new** directory containing `master.mxf`
and a fully hashed `manifest.json`. It accepts detached reviewed picture
and stereo audio prints, rather than transferring a mutable timeline or
guessing synchronization. This is not generic MXF import, AS-11/DPP or
broadcast submission certification.

## Inputs and explicitly reviewed source interpretation

First render the exact picture window through the existing
`export_scene_linear_exr_sequence` with `alpha_mode:"straight"`.
Its actual native Kimo manifest must specify 1920×1080, exact 25 fps,
Rec709 (working gamut 0), caller-declared 100-nit reference white, native
FLOAT32 PIZ EXR and exact contiguous Kimo record ordinals. The expected
Kimo per-frame EXR header carries frame index, seconds, rate, chromaticities
and explicit alpha convention; we independently inspect them.

The caller must explicitly affirm the picture values are the intended
relative display-linear Rec709 D65 picture at 100 nits. The exporter
will not invent a scene-to-display transform, camera transfer, grade,
composite transparency onto black, or clamp signed/over-range RGB. Only
finite RGB in [0,1] and every alpha exactly one are admitted. A scene print
does not intrinsically become a display-approved master; the explicit
review is separate.

The audio input is a separately reviewed detached stereo 48,000 Hz integer
PCM24 WAVE print, classic PCM or explicit extensible FL/FR mask. It must
contain exactly 1,920 samples per channel per picture edit unit. Explicit
audio record start must equal the picture print's first original record
frame; no cropping, padding, resampling, gain, silence omission, -shortest
or source-clock inference. BWF/recording time-reference, iXML or other
acquisition metadata is deliberately refused rather than silently
discarded or reinterpreted. Produce an explicitly reviewed detached
WAVE print where appropriate. AAC/MP3, RF64 and arbitrary multichannel
input are outside this profile. The original WAV and its full SHA, plus
audio payload SHA, are preserved as evidence.

Provide a 25 fps non-drop `record_zero_timecode` (HH:MM:SS:FF).
The actual material and file-source starting timecode is this label plus
the original picture first record ordinal. The whole requested range must
stay inside one 24-hour day. The detached audio clock is explicitly
reviewed record-relative, not fabricated time-of-day or BWF acquisition.

Example command:

```json
{
  "picture_directory": "/absolute/kimo-picture-print",
  "picture_manifest_sha256": "<reviewed exact manifest SHA256>",
  "audio_path": "/absolute/reviewed-stereo-pcm24.wav",
  "audio_sha256": "<reviewed exact WAVE SHA256>",
  "audio_record_start_frame": 12,
  "input_profile": "reviewed_rec709_100nit_ideal_black_bt1886",
  "audio_role": "stereo_FL_FR",
  "record_zero_timecode": "01:00:00:00",
  "dest_dir": "/absolute/new-op1a-master",
  "max_work_mib": 512
}
```

This yields material/source timecode 01:00:00:12 if the picture starts at
record frame 12. Maximum 128 frames per independently reviewed window,
up to 1,024 MiB explicit staged-work cap (default 512 MiB); actual complete
picture, audio and private tool bytes are bounded. Individual EXR members
are capped at 64 MiB. Only one source EXR, native feeder and decoded
raster are needed at a time. The draft is private, publication is
atomic no-replace, original full source hashes and trusted tools are
verified through disposition, and mutated sources refuse rather than
silently delivering stale work.

## Picture and exact physical interleave

For the explicitly reviewed intended linear display values, the defined
ideal-black BT.1886 inverse signal is `E = L^(1/2.4)` (not a scene
BT.709 OETF). Use Rec709 Y'CbCr coding equations on this signal, encode
legal luma 64–940 and chroma 64–960 centered at 512 with ties-even
quantization. Co-sited 4:2:2 chroma is a symmetric 1/4,1/2,1/4 horizontal
antialias centered at even luma samples with edge replication. The BMX
VC-3 descriptor writes the legacy Rec601 co-siting enumeration 4
(the deprecated equivalent of 0), physically checked. The actual
SDR descriptor holds the conventional BT709 transfer, BT709 primaries
and coding equations, with CDCI BlackRefLevel 64, WhiteRefLevel 940
and ColorRange 897 distinct chroma codes under ST 377-1:2019.

FFmpeg encodes native 10-bit planar 4:2:2 directly as VC-3 CID1235,
DNxHD185x (1920×1080p25 917,504-byte fixed coding units). No RGB8 pipe.
VC-3 is lossy: the actual independently decoded whole 10-bit planes
must contain only nominal legal codes and satisfy per-component
RMSE ≤4 codes and maximum absolute error ≤64 codes (caller may only
tighten these limits). All actual source, feeder, compressed and decoded
complete native code hashes and measured errors are reported per frame.
Each final actual indexed MXF edit unit is decoded again and must match
the earlier measured elementary decode.

The optional BBC BMX SDK actually authors a plaintext frame-wrapped OP1a
master: one picture track and two mono 24-bit sound tracks, FL and FR
MCA labels in the same Standard Stereo (sgST) soundfield. The actual
reader checks complete structure and last indexed edit unit, precise
timecode and track/descriptor/MCA link identities, and extracts every
original compressed picture unit and complete mono PCM code word.
The independent Rust physical reader also verifies the complete partition
chain, primer property mappings, exact CDCI and Wave descriptors, material
and file-source timecode components, CBE index/delta offsets, per-frame
picture and FL/FR KLV packet contents and final RIP. The PCM payloads must
be bit-identical, including silence. No lossless claim is made for VC-3
picture; exact compressed identity and measured full decoded quality are
distinct.

## Optional trusted tools

Configure absolute self-contained trusted executable paths and their
full SHA-256 identities, not executable names submitted by a caller:

* `KIMO_OP1A_BMX_WRITER` and `KIMO_OP1A_BMX_WRITER_SHA256`: BBC
  raw2bmx 1.6.0.
* `KIMO_OP1A_BMX_READER` and `KIMO_OP1A_BMX_READER_SHA256`: BBC
  mxf2raw 1.6.0.
* `KIMO_OP1A_FFMPEG` and `KIMO_OP1A_FFMPEG_SHA256`: trusted FFmpeg
  with native VC-3/DNxHD 10-bit encoder and decoder.

The SDK source used for independent proof is
[BBC BMX v1.6](https://github.com/bbc/bmx/tree/v1.6),
commit `feb6e3dc95b9a1f31c8aa555cf54301643dbe670`, BSD-3-Clause.
Its included libMXF/libMXF++ source, uriparser 0.9.7, system expat and
libuuid are used. No third-party executable is bundled with Kimo or
downloaded by the production command. On Windows the configured executable
must be self-contained and load only its installed trusted dependencies.
The output file profile is deliberate and must be validated anew for other
SDK versions or packaging variants.

References: SMPTE ST 377-1:2019 (MXF, section G.2.32–34), SMPTE ST 2019
(VC-3), SMPTE ST 377-4 (MCA), ITU-R BT.709 and BT.1886. BBC's documented
MCA labels file format:
<https://github.com/bbc/bmx/blob/v1.6/docs/mca_labels_format.md>.

## Independent native proof

`tools/validation/verified_op1a_master_stock.py` uses real CC0 Mount Hood
(Pastelitodepapa) and speedboat (bellergy) native Kimo-rendered 1920×1080
Float32 source prints, an authored chart and black/white controls, not
camera-acquired precision. The official OpenEXR SDK reads every source
pixel; NumPy independently computes every exact native legal YUV10 feeder
code. Actual full native FFmpeg demux/decode of the final MXF verifies
every decoded code and quality statistic; independent physical KLV/CBE/RIP
inspection and official BBC SDK metadata/clock/MCA reads are separate
from the writer. Every FL/FR PCM word is compared, including silent units
and a complete silent stereo master. Negative cases test stale hash/clock,
short/alternate audio, unsupported BWF timing, signed/overrange or
unrepresentable quality, hostile paths, non-overwrite and exact source
immutability.

### Actual final native verification

The final W39 candidate `85446459b462` (SHA-256
`1ab2c6c88c0768a0e5a35050e6cc2d97dfc154f99217ac428681d73b8497b063`)
passed the complete native independent proof using actual BBC BMX 1.6.0,
FFmpeg and OpenEXR SDK 3.5.5. The native Kimo 1080p Float32 picture print
was verified over all five full RGBA frames before mastering. Two actual
published masters (normal stereo with silent regions, and entirely silent
stereo) each contained five complete 1920×1080p25 VC-3 edit units.
In total **41,472,000 independent complete native feeder/decoded YUV10
code words** and **38,400 exact PCM24 channel words** were checked.
Worst per-component decoded RMSE was 1.624931296 codes and maximum
absolute error 12 codes, with every actual nominal legal code in range;
uniform black and white full planes had zero code error. Both physical
mono PCM24 tracks and their linked standard stereo MCA FL/FR labels
were present including the entire silent master. Native material/file
source timecode was 01:00:00:12 at exact 25/1 and record-zero 01:00:00:00.
Twenty-one independent typed refusals covered hash/clock mismatch,
wrong PCM count/rate, acquisition BWF metadata, source out-of-range
display values, excessive requested lossy quality, same-stat picture
and audio changes, oversized picture, picture/audio FIFO, symlink source
or source directory, existing/symlink destination, invalid non-drop
timecode/work cap and malformed source manifest clock. The prior master
and reviewed originals remained unchanged.

* Actual main master SHA-256:
  `3fbffa5dce42bd1c647024511f25361990bdf1f1d35e37601a35436c5325a9cc`.
* Actual all-silent master SHA-256:
  `9d1650e388284c9f278511bdd0a1f1f2387bf768631c5dd6449b25bfb904a8a9`.
* Independent full proof JSON SHA-256:
  `e3e5fa139cad0dedfc6c5310e9b681f70cb71d37dde0dfa66a544a4b192d0725`.
* Actual stock visual contact SHA-256:
  `ac54be439ef8bef37e536a676655d9d2e091a14df97ce0d3bc1bc68731d7d7f9`.

The original stock sources are CC0; native picture derivatives and
technical PCM were authored for this controlled proof, not claims of
native camera capture, subjective mastering approval, universal broadcast
delivery or comparative superiority.

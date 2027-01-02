# Verified static binaural headphone monitor

A stereo compatibility downmix is not a binaural monitor: it uses
mix coefficients, not both distinct ear transfer paths from every
physical surround speaker. `render_verified_native_binaural_monitor`
creates a fixed-reference headphone preview from a complete reviewed
native discrete sound master, with explicit causal measured
speaker-to-left and speaker-to-right transfer responses. It can use
canonical mono impulse-response WAVE assets emitted by
[`measure_verified_native_room_response`](production-room-response.md)
when the two physical response mics are the ear channels of a reviewed
actual binaural measurement, or separately reviewed external HRIRs.
No room, head, or individual listener transfer function is inferred.

## Exact admitted profile

- Reviewed absolute local BWF RIFF/RF64 master at native 48 kHz,
  PCM24 or IEEE FLOAT32, complete lowercase SHA-256. The actual
  WAVEFORMATEXTENSIBLE mask and interleave must match the requested
  `surround51` (FL, FR, FC, LFE, SL, SR; mask `0x60f`), or
  `surround71` (FL, FR, FC, LFE, BL, BR, SL, SR; mask `0x63f`).
  Exact data extent, native fact/ds64, physical speaker count, actual
  BWF `TimeReference` and one-day clock, encoding, byte alignment,
  finite source words, actual source PCM-range identity are checked.
  Unsupported opaque chunks (e.g. object metadata, unknown speaker
  assignments) refuse. The bounded source is 1..5,760,000 samples
  (120 seconds) within source byte and aggregate sample budgets.
- `speaker_pairs` explicitly identifies each full-range speaker
  once, assigning `left` and `right` reviewed absolute mono IR
  paths and full SHA-256, plus explicit linear gain in [0,4]. A
  pair's left/right files share the same 1..32,768 coefficient
  sample extent, native 48 kHz IEEE FLOAT32 RIFF, actual fact and
  data, with finite nonempty/nonzero measured response.
  The canonical IR clock is relative lag zero, not BWF record
  timecode. The engine does not auto-select directions or mirror
  ears, move onset, equalize equipment, align interaural delays,
  normalize amplitudes, or infer a missing response. Any external
  preparation such as resampling/format conversion must be explicit
  and complete before user reviews the exact IR files. The manifest
  binds actual received coefficient bytes and roles.
- LFE policy is mandatory: `reviewed_pair` requires an explicit
  separately reviewed actual LFE speaker-to-both-ears pair;
  `explicit_exclude` forbids an LFE pair and records actual
  omitted nonzero LFE sample count and source peak. No implicit
  lowpass, bass management, LFE gain or fold-down. This headphone
  reference is not a substitute for judging a real subwoofer or
  a discrete theatrical/broadcast delivery.
- `crop_start_sample` and `crop_frames` are exact native source
  programme addresses, not seconds or inferred frame rates. The
  entire actual original master and causal finite response tail
  are processed on the same absolute block lattice, independent
  of crop, and only selected output words are emitted. The main
  monitor preserves the exact original crop extent and native
  BWF `TimeReference + crop_start_sample`. `include_tail:true`
  requires the crop to reach the actual end of source; produce
  `binaural-response-tail.wav` of exactly `max_ir_length-1` causal
  decay samples at `TimeReference + full_source_frames`. Both
  files must fit the source's native BWF day. `include_tail:false`
  explicitly omits that separately computed decay, with its size
  reported; never confuse the end of an interior crop with an
  actual source end. No synthesized pre-source material or
  automatic onset-delay compensation. A previously exported
  truncated source is that file's actual start; do not imply
  unavailable earlier history was recovered.

## Engine and safety

For ear e, independently compute the complete discrete
`y_e[n] = Σ_s g_s * Σ_k h_{s,e}[k] x_s[n-k]` with zero support
outside the actual programme, each authored causal filter at lag
zero, each route summed in canonical physical speaker order.
The f64 overlap-add FFT splits the full source into deterministic
zero-padded blocks, uses one input transform per included physical
speaker, two distinct complex ear filters and only two inverse
transforms. The complete linear support is retained; no circular
wrap or independent crop FFT reset. Filter lengths, FFT points,
number of transforms, memory, source time and file size bounded.
Only one final cast to FLOAT32 per ear sample; no hidden clipping,
limiting, or per-ear gains. Nonfinite input/output and overflow
refuse. Actual output is stereo IEEE FLOAT32 extensible BWF mask
`0x3`, preserving audible over-unity samples. Monitor at a user
chosen safe headphone level; this is not an output gain limiter.

Actual reopened output headers, complete PCM word-byte hashes,
per-ear sample peaks, over-unity counts and independently applied
BS.1770-5 Annex 2 example four-phase reconstruction peaks (with
all finite edge support) are measured. If the separate decay is
emitted, the actual programme+tail contiguous joined peak is also
measured without resetting at the join; individual-file peaks
are still reported. No loudness or regulatory certification.

Every source/IR is read only from a guarded private full-byte
SHA-verified snapshot. The exact same complete streamed WAVE
physical header/chunks, PCM and ancillary/pad bytes used by source
inspection must hash to the reviewed original file SHA. Every
consumed complete IR snapshot byte array is compared to its reviewed
file SHA before parsing the coefficients. The original bed's actual
consumed PCM range independently matches its inspected physical
payload during convolution. A shape-preserving staged clock,
padding-payload or coefficient change is refused even before
final publication rehash.
Actual outputs and manifest are reopened/rehashed; all private
snapshots and live originals are complete-byte rechecked immediately
before atomic create-only publication. A source or IR changed even
with preserved size/mtime, or a competing destination, is refused.
The source files and live Kimo project are unchanged.

## Independent proof

`tests/native_binaural_monitor_stdio.py` uses original nonmusical
impulses and broadband diagnostic noise, independently serialized
strict PCM24 RIFF 5.1 and FLOAT32 RF64 7.1 sources, plus an actual
Kimo native FLOAT32 authored surround master. Direct independent
finite convolution checks both ears, complete programme and full
separate decay. It measures exact crop/reordered-pair equivalence,
explicit LFE include and exclusion (including exact silent monitor
from a real LFE-only nonzero source), over-unity preservation and
whole independent FFmpeg decode, actual reopened 4x peak including
junction, and typed malformed/missing source/IR/refusal invariance.
It also invokes the actual W41 measurement command and consumes its
actual two mono recovered IR files as an explicit test response pair.
The optional Linux race proof mutates the actual source and actual
IR after the initial source/IR snapshot, plus genuine competing
destination creation. The engine does not use a music recording.

The optional measured-ear proof uses the publicly authorized
**full separate raw ear** archive from Bill Gardner and Keith
Martin, MIT Media Lab, *HRTF Measurements of a KEMAR Dummy-Head
Microphone* (1994). The [official source](https://sound.media.mit.edu/resources/KEMAR.html)
allows research and commercial use with author attribution.
[Measurement documentation](https://sound.media.mit.edu/resources/KEMAR/hrtfdoc.txt)
describes actual 44.1 kHz measured 512-sample left/right ear
responses, common 200-sample crop by the original researchers,
0° elevation and clockwise azimuth from the listener (90° right).
The real raw separate L/R measurements are used, not mirrored
compact HRTFs or interpolation. The original measurement includes
the actual transducer/measurement-system response and different
pinnae; no generalized headphone equalization or personalized
HRTF claim.

A small bounded archive is fetched separately for proof, not
by the production engine. Exact archive SHA-256:
`3fb533f7af95a6c07944f31a2a1d9dca0c77ab525a44865fc508009efb692ef6`.
Actual physical horizontal positions: FL 330°, FR 30°, FC 0°,
5.1 SL 250°/SR 110°; 7.1 BL 225°/BR 135° and SL 270°/SR 90°.
Each actual 44.1 kHz 512-sample separate raw PCM16 WAV is explicitly
lifted and independently resampled 160/147 with SciPy `resample_poly`
to 558 native FLOAT32 coefficients without per-ear gain/onset
correction. No fabricated subwoofer transfer: the real-library
cases explicitly exclude LFE; a separately declared technical
synthetic LFE pair verifies the alternate engine route. Actual
isolated speaker output peak-arrival/energy differences are compared
with each physically selected original ear filter, and overlapping
signals exercise the full linear stereo convolution via independent
SciPy convolution and every actual native FLOAT32 word. These are
objective waveform checks, not a subjective localization test.

```sh
curl -fL 'https://sound.media.mit.edu/resources/KEMAR/full.zip' -o /tmp/MIT-KEMAR-full.zip
OPENBLAS_NUM_THREADS=1 KIMO_VERIFY_BINAURAL_REFERENCE=1 \
  KIMO_KEMAR_ARCHIVE=/tmp/MIT-KEMAR-full.zip \
  KIMO_VERIFY_BINAURAL_RACE=1 \
  python3 tools/validation/native_binaural_monitor_panel.py \
  /absolute/kimo-mcp /new/absolute/evidence-dir
```

Proof retains original selected measured ears with attribution,
explicit converted IRs, whole actual source/monitors/tails/crops,
verified manifests, complete waveform/peak metrics and actual
native measured-ear waveform display. No full dynamic head tracking,
SOFA import, arbitrary immersive format, Atmos or competitor
certification is asserted.

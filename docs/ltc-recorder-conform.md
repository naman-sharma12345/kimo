# Correct a recorder's measured clock drift from recorded LTC

A constant placement shift can synchronize cameras and recorders briefly,
but a recorder with a different oscillator drifts throughout a take. This
profile measures the clock directly from the recorder's dedicated LTC signal
and prints a separate, immutable sound source; it is not a creative pitch or
speed effect, a genlock detector, or a change to any timeline.

## Supported production source

- Import the original **4–60 second RIFF BWF** take, then pin its complete
  identity with `pin_original_media`. The format is exactly native 48 kHz
  little-endian interleaved PCM16 or PCM24 (plain PCM or integer
  WAVEFORMATEXTENSIBLE), 2–8 channels, one dedicated recorded LTC channel, and
  one or two explicitly selected distinct program channels.
- A single, complete contiguous data chunk, a BWF TimeReference and
  unambiguous native PCM format are required. Ordinary bounded INFO/iXML/
  axml/padding metadata can be read, but this profile refuses extra
  data chunks, sampler/edit lists, truncated packets, RF64 and other formats.
- Specify the actual LTC rate and whether the recording is drop-frame.
  Supported rates are 24, 25, 30, 24000/1001 and 30000/1001; drop-frame only
  at 30000/1001. At least 80 continuous complete codewords are required, no
  midnight wrap, with the measured run reaching both file edges within two
  codewords. This is deliberately a bounded complete-take profile rather than
  a confident claim about unobserved long-recording drift.

## Review a measured correction

```json
{
  "asset_id": "asset11",
  "ltc_channel": 1,
  "program_channels": [0, 2],
  "fps_num": 25,
  "fps_den": 1,
  "drop_frame": false
}
```

Call `plan_ltc_recorder_conform` with the exact request. Channel indices are
zero-based, and program channels are emitted in the supplied order. The
preview reports the actual native codeword positions, exact rational
native/output sample ratio, measured ppm drift, all-word phase residual,
source/output frame counts and original BWF reference.

A drift correction is admitted only within ±2,000 ppm. A nonzero measured
endpoint discrepancy less than four native samples is refused rather than
magnified into an inferred correction. The model checks every decoded
word's start and exclusive end within two native samples of the affine
clock, and refuses varying/discontinuous drift. The first/last measured word
positions determine the exact ratio; the original recording's sample zero
anchors output sample zero. Edge extrapolation is bounded to at most two
LTC words and is stated in the report. A constant LTC transport delay is not
inferred, and physical camera/audio phase calibration remains separate.

Call `export_ltc_recorder_conform` with that same request, the reviewed
`expected_plan_sha256`, and a new `output_dir` under an existing folder.
The operation publishes two files together, without replacing anything:

- `conformed.wav` — canonical IEEE float32 mono/stereo BWF at 48 kHz.
  Original sample-zero TimeReference is preserved exactly. The shared
  rational native-to-output clock has a verified integer output duration;
  every selected program channel uses the same 96-tap low-pass windowed-sinc
  resampler with interpolated polyphase coefficients (or exact native sample
  identity for unity). No clipping, normalization, or hidden channel mix.
- `clock-report.json` — full source/output hashes, decoded evidence and
  timing ratios, channel mapping, source/output counts and resource limits
  implicit in the profile. The dedicated LTC channel is deliberately not
  present in the new program WAVE; recorder-specific metadata is not copied.

The source stays intact and no existing assets or clip geometry are changed.
Import and pin the newly conformed sound when ready to use it in editorial
sync. Corrected duration is rounded once to the nearest output sample; the
exact rational remainder is in the report. This operation provides an
affine drift correction under the measured evidence, not automatic
physical timecode alignment of arbitrary devices.

## Reproduce

`cargo test -p kimo-core --test ltc_recorder_conform` writes independently
authored BMC LTC and nonmusical program PCM. It matches every observed word
start, tests a measured physical 800 ppm drift, exact shared channel phase
and an independent continuous signal oracle, verifies native unity and
BWF origin, and tests no-write behavior on stale plans, modified originals,
gaps, variable drift and existing outputs.

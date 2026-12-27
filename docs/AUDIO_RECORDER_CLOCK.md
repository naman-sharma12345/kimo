# Measured dual-recorder clock drift (read-only)

On a long multicamera take, sample clocks in separate sound recorders can
advance at slightly different rates even when both files are labelled
48 kHz. A constant placement offset cannot remove accumulating drift.
Kimo's existing `sync_clips` intentionally matches a bounded initial
waveform interval, verifies local consistency, and refuses when a constant
offset is not supported. It does not calibrate a rate. The existing LTC
tools measure recorded codeword phase, not a general correction of
independently sampled programme audio.

`measure_audio_recorder_clock` is a separate, read-only primitive for
**measuring a relative affine clock** across independently selected windows
of the same captured waveform. It is not an automatic retime, ADR generator,
timecode reader, or genlock test.

## Input

1. Import both original recording files and explicitly pin them with
   `pin_original_media`. They must have different asset IDs and different
   pinned original byte identities.
2. Select the actual native reference and candidate channel ordinals
   (zero-based; 0..31, according to stored channel count). There is no
   implicit mono/stereo downmix. A multichannel BWF sound roll may be
   inspected directly without generating a derivative for measurement.
3. Supply 3–8 approximate corresponding native **sample-start ordinals**
   across the same shared recording. They must be ordered and nonoverlapping
   on each source, reference starts separated by at least two seconds
   and spanning at least ten seconds. At least one successfully measured
   anchor must fall in the central 20–80% of the first/last observed span.

```json
{
  "reference_asset_id": "asset1",
  "candidate_asset_id": "asset2",
  "reference_channel": 0,
  "candidate_channel": 2,
  "anchors": [
    {"reference_start_sample": 48000, "candidate_start_sample": 48000},
    {"reference_start_sample": 528000, "candidate_start_sample": 528000},
    {"reference_start_sample": 1008000, "candidate_start_sample": 1008000}
  ],
  "window_samples": 48000,
  "max_lag_samples": 2400,
  "min_correlation": 0.75,
  "max_drift_ppm": 250,
  "max_residual_samples": 2
}
```

This first profile admits actual pinned local 48 kHz RIFF or canonical RF64
PCM16/24/32 / finite IEEE float32 WAVE, including WAVEFORMATEXTENSIBLE with
matching valid/container word lengths. Native integer32 analysis converts
to float32 for correlation and does not guarantee low-bit retention.
Source start/end and anchor coordinates are exact integers on the native
source sample lattice (bounded to 12h from sample zero for measurement).
BWF time-reference/identity fields are not rewritten and are **not** assumed
to be calibration anchors. Only sample ordinals in the original PCM are used.

Each window contains 36,000–96,000 samples (0.75–2 seconds, default 48,000).
The local lag radius is at most one-quarter window and 12,000 samples;
the caller must provide closer approximate anchor starts when accumulated
drift/offset exceeds this radius. A peak on the search boundary refuses
rather than assuming the optimum is inside. Existing waveform correlation
requires strong normalized overlap, a sufficiently distinct best peak,
and agreeing separated local regions. A maximum rate/residual parameter
is an **admission bound**, not a promise all recordings with that drift
will match: within-window distortion, silence, inadequate shared waveform,
opposing polarity across windows, repeated patterns, or local lag
movement can still refuse. The nominal reference is simply the chosen
reference recording, not a separately certified hardware clock.

## Source and calculation contract

Both sources are interpreted directly using the native PCM RIFF/RF64
parser. The bounded windows are read on original channel ordinals, using
the same byte stream that computes the full pinned-original SHA-256
including skipped sample words and ancillary chunks. No generic demuxer
autodetection, resampling, time-stretch, editing proxy, gain normalization
or channel conversion is used. The source file is never modified.
Memory holds only 3–8 short mono float32 windows per source and one
bounded correlation workspace at a time. The exact identity scan is
sequential over each entire source file, which can cost time for long
recordings even though retained audio memory is bounded.

For each window the zero-padded waveform-correlation result reports
its best lag, peak and runner-up, polarity, overlap, and local verification
offsets. The corresponding sample pair is taken at the fixed reference
window center, with candidate center adjusted by the measured signed
lag. This yields integer-resolution corresponding native sample
ordinals, not an assertion of sub-sample event correspondence.

If the first and last observed pairs are `(r0,c0)` and `(rN,cN)`,
the reduced positive ratio is

```text
rate_num / rate_den = (cN - c0) / (rN - r0)
candidate_sample = c0 + (reference_sample - r0) * rate_num / rate_den
```

Every independent interior observation is checked against this affine
mapping with checked exact integer residual numerators. Nonmonotone
pairs, rate beyond the permitted ppm bound, and any residual exceeding the
configured sample limit refuse the whole measurement. The output includes
the exact rational rate, reference/candidate anchor pair, the residual
denominator and numerators, measured ppm, source/payload provenance,
observed anchor span and constant-placement error at the last observed anchor.
The latter expresses potential accumulating error if one simply aligns
the initial observation without correcting the clock.

A relative ratio of 1.00005 (50 ppm) corresponds to 2,400 additional
candidate-sample positions per 1,000 seconds on the nominal 48k reference.
Over 20 minutes, that is 2,880 samples (60 ms) of accumulating position
error. The integer lag resolution and finite selected windows limit the
certainty of the fit. The result does **not** prove constant hardware
rate outside or between measured windows, distinguish moving-microphone
propagation from recorder rate drift, or guarantee picture timing.

Successful measurement produces no media derivative or timeline edit,
and no new saved project feature/schema. Resampling/conforming the
candidate to an explicitly accepted rational clock is a separate
operation not performed by this tool.

## Verification fixture

Use a deterministic 24-second aperiodic bandlimited waveform sampled
at 48 kHz, dual recorder nominal metadata both 48 kHz, actual candidate
mapping `20001/20000` plus 137-sample offset, distinct negative gain/DC,
and four native candidate channels including an unrelated distractor.
Reference and candidate sampled waveform windows are measured at 1,
11 and 21 seconds. Independent synthetic oracle expects integer lags
near 141/165/189 and 48 samples accumulated from first to last position.
Native tests verify actual per-anchor correlation, clock ratio and ppm
within integer-lag resolution, middle residual, explicit polarity,
read-only state and full source identity; unrelated channel, changing
unselected source bytes and deliberately nonaffine third window refuse.
A separate sparse independent 20-minute-position diagnostic illustrates
the larger long-take impact without pretending it is full long-form
native rendering.

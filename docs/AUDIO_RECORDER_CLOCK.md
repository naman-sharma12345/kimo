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

## Explicit measured-clock derivative (ordinary WAVE)

A new opt-in file operation, `render_audio_recorder_clock_derivative`,
uses an already reviewed measurement to create a **new** ordinary native
48,000-Hz mono IEEE float32 WAVE and a JSON provenance manifest. It never
automatically modifies the timeline, replaces originals, changes capture
metadata, automatically inverts measured polarity, or performs an
independent pitch-preserving time stretch.

The measurement now also returns additive `receipt_sha256`. This is the
SHA-256 of Kimo's compact UTF-8 JSON representation of the full measured
result, recursively sorted object keys, array order and numbers preserved,
excluding only that top-level digest field. Use the digest returned by
Kimo; do not regenerate it in another floating-point JSON implementation.
It binds the complete recorded anchor/lag/peak/residual/source/ordinal
evidence and the applied maximum lag search bound, not just a supplied slope. For example, after independently
reviewing the measured result:

```json
{
  "measurement_args": {
    "reference_asset_id": "asset1",
    "candidate_asset_id": "asset2",
    "reference_channel": 0,
    "candidate_channel": 2,
    "anchors": [
      {"reference_start_sample": 48000, "candidate_start_sample": 48000},
      {"reference_start_sample": 528000, "candidate_start_sample": 528000},
      {"reference_start_sample": 1008000, "candidate_start_sample": 1008000}
    ]
  },
  "measurement_receipt_sha256": "<exact returned reviewed receipt_sha256>",
  "reference_start_sample": 240000,
  "reference_end_sample_exclusive": 720000,
  "output_dir": "/absolute/existing-parent/new-audio-clock-derivative",
  "max_output_mib": 64
}
```

Alternatively pass the exact whole measured result in
`measurement_receipt` **instead** of the digest. Prior full receipts without the newly additive digest and applied search bound
are accepted only if every original field exactly matches. The caller must review the measurement first. The derivative
reruns the same original measurement request against both current pinned
native recordings and compares the complete authoritative receipt or its
digest. Changing the slope, omitting evidence, supplying an unrelated
digest, changing source bytes or changing any measured relationship makes
the derivative refuse. A digest is convenient for a long recording whose
full receipt contains large source sample counts; it does not change
Kimo's global numeric-input guard for explicitly requested native sample
indices.

The output reference interval is a positive half-open integer sample
range, at most 57,600,000 samples (20 minutes) per command. Each output
sample must lie within the first and last observed reference anchor
(inclusive measured endpoints, so the exclusive bound can be last+1).
No unobserved extrapolation. The candidate rate must be a nonzero
measured affine drift with absolute magnitude <=1,000 ppm. This includes
the proof's +50 ppm rate and noninteger measured rates; a zero-rate-error
constant alignment is not turned into an unnecessary filtered derivative.
The explicit selected candidate channel is the same native ordinal used
in the measurement (one mono output channel in this profile).

For integer reference sample `r`, the candidate source position is

```
x = candidate_anchor + (r - reference_anchor) * rate_num/rate_den
```

Kimo computes the exact integer quotient and remainder using integer
arithmetic, not a repeating floating-point time increment. The PCM
interpolator uses a finite, normalized 97-tap low-pass sinc kernel,
radius 48 source samples, a continuous Kaiser-minus-one window (beta 10,
zero at support edges), 2,048 phase intervals and convex interpolation
between table rows. A nominal 22 kHz candidate input cutoff is reduced by
`min(1,rate_den/rate_num)` for rates above one. Each phase is DC-normalized;
float64 accumulation is in a fixed tap order with a final float32
conversion. The sample-coordinate arithmetic is exact; reconstruction
is a finite approximating filter rather than mathematically perfect
sinc or guaranteed universally transparent analog re-recording. The
phase table occupies 1,590,024 native bytes and a 97-sample filter ring;
the source and output stream in bounded blocks. No deep input coordinate
requires filling a large in-memory lead-in. Each selected source neighborhood
must really exist and contain finite PCM words; no edge padding or missing
sample treatment. Integer PCM32 is decoded directly to float64 for this
filter, not rounded to float32 first. Output count is exactly
`reference_end_sample_exclusive - reference_start_sample`. Reference-sample
positions and the same filter kernel are independent of the requested
interval, so overlapping derivatives from the same confirmed measurement
and executable agree byte-for-byte in their PCM overlap.

Measurement and derivative processing read original source bytes from
local regular-file handles, hashing each complete byte stream (including
unselected channels and ancillary data). After replay, candidate PCM
for the actual output is read again through this same native verified
scanner, with no FFmpeg autodetection, remote/indirect references,
proxy, resampling sidecar, or mixed-stream channel routing. File I/O scales
with whole original size even when output is short, and CPU work scales
with requested derivative samples. The source/table/output buffers remain
bounded; no claim of feature-film export throughput without measurement.

`conformed.wav` contains new ordinary mono float32 WAVE `fmt`, `fact`
and transformed `data` chunks only. No original BWF `bext`,
time_reference, OriginatorReference, UMID, loudness, iXML or auxiliary
metadata is copied or invented: this is a different sample clock, not an
unchanged recording identity. Retain the pinned original. `manifest.json`
contains the complete replayed measurement and original identity,
native chunk inventory/disposition, exact source filter span and
endpoint quotient/remainder, derivative reference sample interval,
filter parameters, exact output and PCM hashes, and no automatic-edit/
genlock/pitch-preservation claim. The output file starts at local sample
zero: use the explicit manifest reference interval for subsequent
editorial placement rather than infer source SMPTE or recording time.

Windows/Linux publication requires a new destination directory with an
existing parent; the explicit output budget covers the total waveform and
serialized JSON manifest bytes. Data and receipt are complete, synced and independently
byte-hash verified before the standard no-replace directory publisher
exposes them together. A failed measurement, source drift, invalid
range, resource/time limit, incomplete stream, nonfinite output, or
existing destination never publishes an incomplete derivative or
overwrites a prior result. Explicit source hashes describe the actual
observed/read original byte streams, not perpetual immutability of
the originals after the operation finishes.

Pure source tests include sparse 20-minute-position references at
+/-50, +/-250 and +/-1000 ppm, independent arithmetic and tone probes,
exact overlap/sample counts, impulse peak timing, filter passband/alias
probes and refusal of missing support/digest mismatch/invalid intervals.
Actual native end-to-end tests use the measured 24-second synthetic
RIFF/RF64 recordings, real ordinary WAVE derivatives, exact overlapping
PCM and identified original BWF metadata that stays in the original.
No assumption of nonlinear drift between observations, absolute recorder
calibration, embedded jam-sync, video genlock or automatic sound edit.

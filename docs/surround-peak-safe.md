# Crop-consistent true-peak-safe surround delivery

A sample-peak limiter can leave reconstructed inter-sample peaks above the
requested ceiling, even when every exported integer sample is in range.
Ordinary LUFS normalization solves a different problem and chooses a gain
for its particular export interval.

Use `delivery:{"mode":"peak_safe","max_true_peak_dbtp":-1}` on the native
5.1 master (PCM24 or FLOAT32). This explicitly requests **one attenuation,
never boost**, after the authored master inserts/fader and any authored
sample-peak limiter. No new dynamic limiter, latency, clip, distortion or
per-channel remapping is introduced. No LUFS target is accepted; use
`normalize_gain` for that separate delivery mode. Output must still satisfy
its measured ceiling. If it would need more than 96 dB attenuation, the
command refuses.

The engine renders the same **whole programme state regardless of export
crop**, then examines original samples and four-times reconstruction using
the same example 12-tap polyphase kernels as its BS.1770 Annex 2 meter.
For every phase/window it computes the maximum absolute sum of any
contiguous subset of weighted taps. This includes the partial windows
created at both boundaries of any possible contiguous sample crop. It is
a conservative bound: a particular crop may be safely quieter than that
bound suggests. The common gain includes one PCM24 LSB times the largest
phase L1 norm as a rounding allowance also covering the finite FLOAT32
cast below unity, plus numerical slack and a 0.01 dB implementation margin.
Both full and cropped deliveries receive the same common gain.

The engine reopens its actual newly written PCM24 or FLOAT32 file, verifies
header/sample count and payload SHA256, measures its actual reconstructed
peak, and publishes only when the requested ceiling is met. The report
includes full raw programme peak, all-crop bound, exact common gain, and
actual delivered measurements/hash. Quiet material is not boosted. A safe
native master does not certify a later fold-down, compressed codec,
resample, DAC or analog reconstruction: those workflows can produce
different peaks. This is a finite BS.1770 Annex 2 example estimator, not a
certified measurement or a claim about every independent implementation.
Compatibility fold-down may use this mode on the native source master but
requires its own explicit final gain or verify contract.

Test the production MCP using
`KIMO_BIN=/path/to/kimo-mcp python3 tests/surround_peak_safe_stdio.py`.
The adversarial original nonmusical 12 kHz pattern is already below the
sample ceiling but exceeds it between samples. The oracle independently
enumerates every actual integer 12-tap contiguous subwindow, compares the
all-crop bound, decodes actual PCM24 and FLOAT32, verifies FFmpeg's peak,
and checks byte-identical separate crops.

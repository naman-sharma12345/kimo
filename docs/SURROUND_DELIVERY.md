# Measured 5.1 PCM delivery

`export_surround_master` accepts an optional `delivery` object. It measures
the actual emitted 24-bit PCM values, including all quantization and the
authored graph's master processing. It works for a one-shot discrete route
print or a saved surround graph; without this object, existing print behavior
and response remain unchanged.

```json
{
  "path": "broadcast.wav",
  "delivery": {
    "mode": "normalize_gain",
    "target_lufs": -23,
    "tolerance_lu": 0.5,
    "max_true_peak_dbtp": -1
  }
}
```

Modes:

- **analyze** (default): report the actual PCM measurements and optionally
  compare them with supplied limits. It never changes the signal or refuses
  merely for missing a requested measurement target. Existing clipping and
  unsupported-media protections still apply.
- **verify**: require at least one explicit target/ceiling; a mismatch or
  unmeasurable requested loudness rejects the whole staged print. The old
  master stays intact.
- **normalize_gain**: require a target LUFS, with max true peak default −1 dBTP
  if not supplied. Apply one common scalar (−96…+24 dB) *after* the authored
  master processors/limiter. Solve candidate gain intervals using the
  original 400 ms energies, including blocks below the absolute gate which
  may become measurable with gain. Re-measure the actual PCM24 and refine or
  try alternative candidates in at most four bounded print passes.
  If both limits cannot be achieved with one gain, refuse: no hidden
  compressor, independent channel scaling, per-stem limiter, or falsely
  compliant file. Edit the authored master dynamics and retry if necessary.

The returned `delivery` record contains the contract, post-master gain,
whether all requested targets were met, measurements, and a before-gain
measurement in normalization mode. It reports integrated programme loudness,
exact absolute/relative gated block counts, relative gate level, maximum 400
ms momentary and 3 s short-term levels, descriptive loudness range, and
overall/per-speaker sample peak dBFS and estimated true peak dBTP. No finite
loudness exists for a silent or insufficiently long gated programme: the
corresponding field is JSON null, never zero.

## Measurement basis

- [ITU-R BS.1770-5 Annex 1 and Annex 2](https://www.itu.int/rec/R-REC-BS.1770-5-202311-I/en).
  Uses the 48 kHz K-weighting coefficients, 100 ms subblocks and complete
  overlapping 400 ms gating windows (absolute −70 LUFS / relative −10 LU).
  FL/FR/FC energy weights are 1, SL/SR are 1.41, LFE contributes **no loudness
  energy**. Exact f64 block-energy sums avoid binning the relative threshold.
- The Annex 2 example 4-phase, 48-tap interpolation filter measures a 192 kHz
  reconstruction. Flush its tail with zero input to detect end-of-print
  intersample peaks, without padding loudness windows. All six speakers,
  including LFE, contribute to sample and true-peak measurements. The
  estimate cannot be a mathematically exact continuous-time maximum.
- Descriptive range uses complete 3-second short-term windows at 1-second
  hops, absolute −70 / relative −20 LU gates and interpolated 10th/95th
  percentiles. The result includes a flag indicating whether a full minute
  supports useful range interpretation. It is not a certification of
  [EBU Tech 3342](https://tech.ebu.ch/loudness).
- The target example is useful for
  [EBU R128](https://tech.ebu.ch/publications/r128) production, but a matching
  result reports the numerical contract only; Kimo is not an independently
  certified EBU-mode meter. A separate qualified meter remains appropriate
  where a broadcaster demands certified conformance.

The graph's sample-peak limiter remains pre-delivery; the optional printed
true-peak gate measures the final quantized output, not that limiter's sample
ceiling. Delivery targets are scoped to the actual exported **frame range**, so
normalizing separate crops can legitimately yield different gains from a
normalized whole programme. The graph itself is read-only during delivery.

`export_audio_as` with channels=6 on an authored surround graph uses the same
normalization contract for `normalize_lufs`, and the same peak verification
for `true_peak` without normalization. This does not change the older stereo
export normalization or its meter.

Long-program memory is bounded by one f64 energy per 100 ms gating window and
one per second for range statistics, plus fixed FIR/filter state and the
existing bounded disk-backed bus blocks. Each replay starts at the necessary
programme limiter history and measures only the exported interval.

Validation: the deterministic `surround_delivery_stdio.py` proof compares
actual emitted PCM24 counts and per-channel peaks with an independent FFmpeg
decode, programme loudness and true peak with FFmpeg's `ebur128=peak=true`,
normalization against exact PCM ratios, and a final two-sample LFE transient
which a sample-peak-only gate would wrongly accept. It also proves failed
target verification and infeasible normalization preserve a prior master.

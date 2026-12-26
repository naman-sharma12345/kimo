# Native sample-addressed waveform repair

A new ordered insert in the authored discrete surround graph repairs
explicit, short damaged waveform intervals (isolated clicks, sample
dropouts, or locally clipped peaks). It uses surrounding clean samples
rather than muting the edit, low-pass filtering the whole recording,
or changing the timecode. It can operate on a track route, named submix
or master, with all six speakers or deliberately selected ones.

```json
{
  "kind": "waveform_repair",
  "regions": [
    {"start_sample": 96000, "end_sample": 96021},
    {"start_sample": 192003, "end_sample": 192067}
  ],
  "context_samples": 1024,
  "predictor_order": 24,
  "speakers": ["FL", "FR"]
}
```

Add the insert to `stage.inserts` using `set_surround_mix`. Times are exact
absolute **48 kHz samples**, half-open [start_sample,end_sample).
Decimal strings also preserve large sample addresses through general
tool numeric limits. Repair regions are manual, not automatically
classified: mark the specific contaminated samples and select the
speaker(s) that contain them. Default is all six.

## Processing and quality

For each region, collect a clean context before and after. A two-sided
Burg lattice estimates a stable autoregressive predictor on those
**separate** contexts; it never fits through the damaged signal or joins
the contexts at a fabricated splice. Reflection coefficients are
bounded and fitting stops at a numerical residual floor or an
ill-conditioned coefficient polynomial. An f64 banded Cholesky solve
then minimizes prediction residuals across both forward and backward
recurrences with a small scaled regularization towards smoothly blended forward and backward
predictor trajectories. The input context remains fixed. Each selected speaker
is repaired independently; a scaled common waveform retains its
relative phase/amplitude, and no signal is copied between speakers.
Silent or constant neighbors produce their corresponding constant
bridge. Finite float peaks **above unity** may be reconstructed and
are retained. An unstable extrapolation is refused, not secretly
limited.

Every float sample **outside the selected region or speakers remains
bit-identical** at this insert. No timing shift, latency, overlap
fade or resampling. Whole-programme processing followed by export
crop means a cut cannot change the predictor's clean context. Existing
later gain, insert, limiter and PCM24 delivery semantics are unchanged.

This is a deterministic local waveform estimate, not a claim that lost
original samples are known. It can recover stationary tonal/locally
predictable signals accurately; broadband noise, an intentional
transient, or a nonstationary event cannot reliably be reconstructed.
Declare both adjacent contexts clean. For repeated close clicks,
combine them into one bounded gap where appropriate, or use separate
ordered inserts with care; never treat other damaged material as
clean evidence. It does not automatically detect clicks, globally
de-clip a recording, or synthesize missing speech/music.

## Limits and transaction

- 1..512 samples per interval (up to 10.67 ms), at most 64 intervals
  and 8,192 total repaired samples per insert. At most sixteen such
  inserts in the discrete graph. Context size 128..4096 samples per
  side; predictor order 2..64, not more than context/4.
- Intervals and their full context windows must be sorted and
  nonoverlapping within each insert. Both clean contexts must be
  inside the actual programme. Missing context, duplicated/unknown
  selected speakers, invalid sample geometry, nonfinite results or
  unstable prediction fail closed. No clipping or shortening of
  repair spans.
- The pipeline streams unchanged PCM through the existing disk-backed
  bus; it holds only one bounded region and two contexts at a time,
  and a banded matrix dependent on gap/order rather than programme
  duration. Memory is reserved before signal work; cancellation
  checks occur in the numerical loops and streaming copy.
- A failed repair/export retains the prior published file via the
  existing staged-output path. A saved project using the insert
  requires schema 12.

## Proof

Synthetic nonmusical, known-clean multitone and clipped-peak fixtures
are damaged at explicit intervals. The production predictor is compared
against the **undamaged reference**, not merely checked for finite
output. Tests measure in-gap squared-error reduction, peak error and
reconstructed overs; selected coherent channels retain their relation,
and unrelated PCM is bit-exact. An actual disk-bus test checks the
constant bridge. The integrated stdio test independently checks native
float taps, exact range export and save/reload, and rejection of missing
clean context without replacing a previous archive.

# Reviewed production microphone fractional phase alignment

`align_verified_native_mic_phase` calibrates the fixed relative
propagation delay and, if explicitly approved, polarity of multiple
same-recorder physical microphones (e.g. boom/lav) against a chosen
reference. Unlike existing source/clip synchronization or LTC drift
correction, this operation does not move the record or picture clock,
insert timecode guesses, resample between rates or change programme
duration. It is a deliberately bounded coherent-common-signal
calibration, not automatic speech separation, arbitrary acoustic
equalization, reverberation removal or recovery of the original
uncorrupted signal.

## Reviewed native input

An actual 1–8-column native 48 or 96 kHz PCM24 BWF RIFF/RF64 recorder
file must have complete supported iXML physical/recorder channel
identity. Provide the complete lowercase source SHA-256, local
absolute source path and new absolute package destination, exact
native source-file crop `start_sample`/`sample_frames`, and explicit
physical interleave and actual recorder channel IDs for the
reference, each of one to four targets and optional pass-through
microphones. A target must explicitly permit or prohibit measured
polarity inversion; no microphone role is inferred from its order,
label, amplitude or audible content. All selected identities must be
distinct and agreed with actual source metadata.

Example (illustrative sample coordinates only):

```json
{
  "source_path": "/reviewed/recorder-042.wav",
  "expected_sha256": "<actual lowercase full SHA256>",
  "dest_dir": "/reviewed/aligned-042",
  "start_sample": 401,
  "sample_frames": 12288,
  "reference": {"interleave_index": 3, "recorder_channel_index": 9},
  "targets": [
    {"interleave_index": 1, "recorder_channel_index": 2, "allow_polarity_flip": false},
    {"interleave_index": 4, "recorder_channel_index": 6, "allow_polarity_flip": true}
  ],
  "pass_through": [{"interleave_index": 2, "recorder_channel_index": 4}],
  "calibration_windows": [
    {"start_sample": 1001, "sample_frames": 1024},
    {"start_sample": 4401, "sample_frames": 1024}
  ],
  "heldout_windows": [
    {"start_sample": 8901, "sample_frames": 1024},
    {"start_sample": 10901, "sample_frames": 1024}
  ],
  "max_lag_samples": 64,
  "min_correlation": 0.995,
  "min_peak_margin": 0.06,
  "max_window_disagreement_q256": 4
}
```

Calibration and heldout are caller-reviewed native source sample
intervals containing the same coherent signal, not just arbitrary
audio. Require two to four calibration and one to three disjoint
heldout windows, 256–2048 samples each; their **expanded complete
signed lag/FIR supports** cannot overlap. The full output crop
must also have physical source handles of at least
`max_lag_samples + 65` samples on both edges; no extrapolation,
endpoint freezing, padding or invented tail. A 96 kHz odd native
crop start remains valid native BWF time, not a 48 kHz picture
lattice. Bounded limits include maximum signed native lag 8–512,
positive minimum correlation 0.80–1, minimum competing peak margin
0.03–0.5, maximum cross-window disagreement 0–16 q256 units
(0–1/16 native sample), 16 Mi selected native words, bounded
calibration/finite interpolation work, source snapshot and explicit
output MiB. Requests outside the stated coherent model refuse
rather than silently selecting a weak or ambiguous delay.

## Calibration and finite fractional-delay operator

The classical time-delay correlation framework is discussed in
Knapp and Carter, IEEE TASSP 1976,
[doi:10.1109/TASSP.1976.1162830](https://ieeexplore.ieee.org/document/1162830).
See also Smith,
[Windowed Sinc Interpolation (Physical Audio Signal Processing)](https://www.dsprelated.com/freebooks/pasp/Windowed_Sinc_Interpolation.html).
No external code, model or protected signal is copied; Kimo defines
the following explicit admitted correlation profile.

For each reviewed window, measure centered normalized signed
correlation over all bounded integer lags. The unique admitted
integer peak must be away from search limits, sufficiently coherent,
and distinctly stronger in absolute correlation than the best
competing integer peak beyond +/-2 samples. Reject insufficient
non-DC signal. Exhaustively evaluate the 1/256 sample lattice
within +/-1 native sample of the admitted integer peak (and
global lag bound). Use a 130-tap finite Kaiser-windowed sinc
(beta 8.6, offsets -64..65 around the floor integer position,
DC-normalized), fast lag-centered Gram/covariance dot products,
and explicit direct sample-domain correlation replay of the
measured finite fractional solution. An integer delay reads the
actual exact source sample without filtering.

The single per-target delay is the deterministic lower median
of **calibration estimates only**. Independently estimated heldout
lags and polarity must agree within the declared q256 tolerance;
the actual applied common fractional shift must meet correlation
in all calibration and heldout windows. Time-varying delay, strong
ambiguous periodic correlation, polarity disagreement, forbidden
polarity correction, low coherence, insufficient handles or
bad/source-changed inputs refuse. No attempt is made to infer an
arbitrary moving-source or room transfer function. Correlation and
a diagnostic relative gain ratio are signal measurements, not
hidden gain normalization.

Let a positive measured delay mean the target arrives **later**
than its reference. The actual derived output samples are
`y[n] = polarity * target[n + delay_q256/256]` on the same
native clock, using the admitted finite interpolator; any approved
inversion is an explicit sign change. Negative delays use exact
Euclidean integer/phase decomposition. Source reference and
pass-through microphones are exact signed PCM24 / 2^23 FLOAT32
lifts with no delay, filter or gain. Finite target values above
unity are preserved without clamping, with actual sample peak
reported (not a broadcast true-peak claim).
This is a fixed propagation offset, not recorder drift, source
timecode change, picture alignment or per-window gain automation.

## Output, clock, provenance and safety

All output microphones are independently usable canonical mono
IEEE FLOAT32 RIFF/BWF, with the reviewed crop's exact native
rate/sample count and unchanged record time reference
`source_bwf_reference + start_sample`; neither signed content
delay nor polarity modifies that timestamp. Original iXML mic
name/function/physical and recorder channel identity remain in
the authenticated source report, and the derived manifest
records each actual target offset/polarity and independent
window evidence. Derived BWF retains source origination metadata,
clears stale originator-reference/UMID/loudness identity and
records actual IEEE FLOAT32 aligned derivation. It does not copy
the original PCM24 iXML as false derived recording metadata.
No live project mutation or new saved-project schema is needed.

Kimo uses a private full SHA-verified exact source snapshot and
actual validated interleaved support payload, computes calibration
and derived files only on that snapshot, reopens all actual
output headers and every native FLOAT32 word, rehashes derived
outputs, manifest, private snapshot and live original before
create-only publication. A same-stat source replacement or
competing destination cannot silently publish an incorrect
aligned source or clobber prior work. Output contains only the
selected derived microphones and manifest; the reviewed original
is retained unchanged at its input path.

## Actual independent proof

`tests/native_mic_phase_alignment_stdio.py` independently authors
real four-column PCM24 BWF RIFF at 48 kHz and RF64 at 96 kHz with
noninterleave-order iXML mic identities, original nonmusical
inharmonic broadband diagnostic noise and exactly known signed
fractional delays and gain/polarity. It compares the actual
native calibration/heldout estimates, reference/pass-through
sample words, and complete independent FFmpeg FLOAT32 decode.
It measures the match/coherent sum from actual output words,
not a subjective listening or source-recovery claim.

Optional independent NumPy direct all-candidate correlation and
sinc oracle, plus actual Linux source/destination races:

```sh
OPENBLAS_NUM_THREADS=1 KIMO_VERIFY_MIC_ALIGNMENT_REFERENCE=1 \
  KIMO_VERIFY_MIC_ALIGNMENT_RACE=1 \
  python3 tools/validation/native_mic_phase_alignment_panel.py \
  /absolute/kimo-mcp /new/absolute/evidence-directory
```

The independent reference uses direct dense windowed sample
matrices for every q256 candidate and whole-output finite sinc
evaluation, not native covariance/Gram prefix code. Complete
output-word numeric comparison and bit matches, measured lag,
correlations, coherent sum and heldout input/output error
reduction are reported. The actual native waveform panel may
scale the reference curve **for display only** to compare
known fixture gains; the actual native output applies no gain
normalization.

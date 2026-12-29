# Reviewed native production microphone hard-clip recovery

`restore_verified_native_hard_clipping` is a bounded, non-destructive
recorder-sound restoration tool. It is distinct from the existing
stationary noise print, manual missing-waveform interpolation and master
limiter. A sound editor reviews actual hard-clipped plateaux and their
physical microphone tracks before asking Kimo to reconstruct the peaks.
It does not infer clipping thresholds, guess the source performance,
classify soft saturation or infer a clean original signal.

## Admitted source and exact controls

Use a supported original 1–8-column PCM24 BWF RIFF/RF64 at 48 or 96 kHz
with actual complete, supported iXML recorder/physical track mapping.
Require a complete lowercase source SHA-256, an absolute local source
path, a **new** absolute package directory, an exact source-file crop
(`start_sample`, `sample_frames`), an explicit finite
`max_reconstructed_abs` (0.01–8 linear, strictly above each reviewed
rail), and actual selected physical microphone identities. Source
can be inspected with `inspect_bwf_recording`. The request does not
relate source coordinates to picture or infer camera synchronization.

Example (illustrative values only; actual reviewed file data determines
rail codes and sample coordinates):

```json
{
  "source_path": "/reviewed/recorder-042.wav",
  "expected_sha256": "<actual 64 lowercase hex characters>",
  "dest_dir": "/reviewed/derived-restoration-042",
  "start_sample": 48000,
  "sample_frames": 48000,
  "max_reconstructed_abs": 1.5,
  "channels": [
    {
      "interleave_index": 3,
      "recorder_channel_index": 9,
      "positive_rail_code": 8388607,
      "negative_rail_code": -8388608,
      "runs": [
        {"start_sample": 49010, "sample_frames": 12, "polarity": "positive"},
        {"start_sample": 49172, "sample_frames": 19, "polarity": "negative"}
      ]
    },
    {"interleave_index": 1, "recorder_channel_index": 2, "runs": []}
  ]
}
```

All run coordinates are exact **source-file** samples (not crop-local
and not seconds). Each is a sorted complete consecutive 2–256-sample
plateau at one of the two **explicit signed PCM24 integer codes**.
The two declared codes must be genuinely positive/negative within
signed PCM24. Two reliable samples on both group boundaries must be
inside the crop and strictly between rails. Runs separated by fewer
than two reliable samples form one coupled group; an overlapping D²
stencil must not be optimized as independent windows. Incomplete,
contradictory, overly long, session-boundary, isolated single-sample,
unknown-channel, unsupported metadata and over-budget requests are
rejected. A selected pass-through microphone with empty runs omits
both rails. Non-admitted samples, including unreviewed possible rail
observations elsewhere, remain untouched.

Bounds include a 120-second native crop, up to 16 Mi selected sample
words, 65,536 explicitly admitted clipped words, 8,192 runs and at most
256 coupled unknowns per group. Actual allocation/resource budget,
explicit output MiB cap and native same-day BWF reference are checked.
Input snapshot is limited to 256 MiB. The cap is converted to an
inward-rounded finite representable FLOAT32 ceiling (no clipping of
unmodified source samples). This ceiling constrains reconstructed
words, not a full-programme loudness/true-peak delivery claim.

## Model, solver and accuracy limits

The reference is the consistent minimum-second-derivative formulation
of Constrained Blind Amplitude Reconstruction (CBAR), Harvilla and
Stern, INTERSPEECH 2014:
<https://www.isca-archive.org/interspeech_2014/harvilla14_interspeech.html>.
See also the authors' 2015 discussion of computational cost,
<https://www.cs.cmu.edu/~robust/Papers/HarvillaStern15a.pdf>.
No implementation or trained models are copied. The present Kimo
profile defines an explicitly bounded, deterministic local convex
quadratic, rather than claiming the published speech algorithm exactly.

With normalized PCM24 sample vector `x`, fixed measured samples and
variables only at the reviewed plateau coordinates, minimize
`sum_i (x[i]-2*x[i+1]+x[i+2])²` under the applicable rail inequality
and explicit peak upper/lower bound. Two reliable neighbors at each
end provide full stencil support. The Hessian is positive definite
on the admitted bounded groups and has bandwidth at most two. A
deterministic bounded active-set iteration solves its free-variable
system by banded Cholesky, stops at binding constraints, releases
violated multipliers, and rejects nonconvergent or ill-conditioned
solutions. It checks feasible bounds, non-increasing objective and
projected KKT gradient residual (<= 1e-8). The actual rounded FLOAT32
values are re-audited under a conservative 16 × half-ULP Hessian
row-sum perturbation bound. Independent per-microphone repair does
not claim linked spatial image recovery or a mathematically unique
original. The minimizer of the chosen model is not the lost original.

## Output and transactional safety

Each selected physical recorder mic is a separate canonical mono
IEEE FLOAT32 RIFF/BWF with exact native sample count, physical source
clock, and original declared microphone identity recorded in the
manifest. `fact` and header/data hashes are measured from actual
reopened files. Every non-admitted signed PCM24 word is represented
exactly as FLOAT32 (division by 2^23); reconstructed over-unity values
are kept within the explicit bound. No normalization, resampling,
integer re-clipping, source/project mutation or implicit mixing occurs.
The derived BWF retains the originator/date/time and advanced native
reference; unique originator reference, UMID and stale loudness are
cleared. Source iXML metadata, original identity, file and actual
selected interleaved PCM hashes are retained in the manifest, not
copied as false FLOAT32 recorder metadata. The output coding history
explicitly identifies the derived mono IEEE FLOAT32 operation.

Kimo copies the reviewed full source into a private stage with exact
hash and regular-handle checks, scans the snapshot, verifies the
actual selected crop payload and reopens every derived file to audit
all words. It rehashes all outputs, manifest, snapshot and live source
before atomic create-only publication and removes the redundant
snapshot. Existing or competing destinations are not clobbered.
The reviewed original remains untouched at the input path.

## Independent native proof

Run the ordinary native proof `tests/native_hard_clipping_stdio.py`.
It uses independently authored real RIFF/RF64 PCM24 recorder BWF
fixtures, actual out-of-order iXML identities, positive and negative
asymmetric rails, coupled plateaux, a genuinely binding reconstruction
cap and original technical waveform peaks over unity. Original
nonmusical engineering parabolas and inharmonic chirp segments have
a withheld clean reference not supplied to Kimo. The proof checks
every actual reopened FLOAT32 word, all unchanged source words
bit-for-bit, the complete independent FFmpeg decode, real headroom
and direct rounded KKT/curvature. It measures actual heldout
signal-to-distortion improvement, not just optimizer status.

For the optional independent SciPy BVLS full reconstruction and live
Linux races, run the actual native binary (NumPy/SciPy/FFmpeg/Pillow
installed):

```sh
KIMO_VERIFY_DECLIPPING_REFERENCE=1 KIMO_VERIFY_DECLIPPING_RACE=1 \
  python3 tools/validation/native_hard_clipping_panel.py \
  /absolute/kimo-mcp /new/absolute/evidence-directory
```

The independent reference assembles dense explicit second-difference
rows and solves bounded-variable least squares using mature SciPy
`optimize.lsq_linear(method="bvls")`, not a second copy of Kimo's banded
active set. Every repaired output is compared within declared numeric
tolerance, exact bit-agreements are counted, all non-admitted words
must be bit-exact, and the actual rounded FLOAT32 projected gradient
/ curvature is recomputed independently. It verifies exact physical
channel, BWF clock and entire FFmpeg payload, and refuses source
mutations (including post-copy same-stat mutation), malformed clip
geometry/metadata and concurrent destination creation. The optional
panel records real audio sample curves and measured metrics; it is
not a listening test, restoration of an actual speech performance,
or a certification of all possible saturation conditions.

# Reviewed native room-response acquisition for sound post

A convolution reverb IR supplied by a third party is useful, but a
production sound team often needs to recreate the acoustic signature
of a specific on-set loudspeaker/mic/room path for ADR or Foley. Kimo's
`measure_verified_native_room_response` turns reviewed synchronized
excitation/response captures into new usable native IR assets. Import
the returned mono WAVE as a media asset, call `inspect_surround_ir`,
and use the returned pinned convolution insert at `anchor_sample:0`,
`wet:1`, `wet_gain_db:0` (or explicitly set mix/anchor as desired).
This workflow does **not** infer a room from arbitrary dialogue or
claim that a loudspeaker excitation alone determines room geometry.

## Admitted physical capture profile

- Reviewed direct local native interleaved PCM24 RIFF/RF64 BWF at
  48 kHz. Caller supplies the complete lowercase SHA-256 of the
  original recording, the actual physical and recorder iXML identities
  of one electrical/digital excitation-reference channel and 1..4
  separate response mics. Nothing is inferred from names or channel
  order. Native source metadata must agree with actual WAVE format.
- Two explicit training start samples and one independently reviewed
  heldout start. All are native integer sample addresses of the same
  recorder clock. Provide `excitation_frames` (2048..65536, at least
  twice IR length) and `ir_frames` (128..32768), a finite strictly causal
  response starting at excitation lag zero. Each capture comprises 256
  real leading quiet samples, exactly `excitation_frames` active
  samples, `ir_frames-1` real decay samples and 256 actual trailing
  quiet samples. Its prior `ir_frames-1` causal input handle must also
  physically exist. All these complete supports must be pairwise
  disjoint; the reference handle, leading guard, decay and trailing
  guard are exactly zero native PCM. Response quiet guards must be
  within the requested prediction error floor. No missing tails,
  hidden padding or circular generator is accepted.
- Use distinct captured nonmusical broadband diagnostic excitation
  waveforms (e.g. well-conditioned independently authored pseudo-noise
  bursts). Exact duplicates and near proportional same-position
  references refuse. Each of the three captures must cover all 32
  equal half-spectrum frequency bands (band power at least 0.001 of
  overall mean FFT-bin power). Both training spectra jointly resolve
  every FFT bin, with min/mean ratio at least 1e-6 and explicit upper
  normal-condition bound at most 1e7. A narrow/silent/near singular
  excitation or reference/response hitting actual PCM24 clip rails
  refuses. Active excitation RMS must be at least 1e-4 full-scale;
  response RMS at least 1e-6.
- Caller chooses `ridge_relative` (1e-8..0.01), minimum actual full
  capture prediction SNR (20..90 dB) and `max_iterations` (16..128).
  Source-span, samples, FFT work/memory and exact file size are bounded.
  Response outside this profile, including changing room, unsupported
  clock, noisy/insufficient excitation or overlong decay that misses
  quiet guard, refuses rather than emitting an unchecked result.

This is an explicitly measured linear time-invariant transfer model
in the spirit of acoustic excitation methods (see
[ISO 18233:2006 overview](https://www.iso.org/standard/40408.html));
no ISO compliance, hardware calibration, absolute SPL, source identity,
source separation, arbitrary nonlinear correction or general room
reconstruction is claimed.

## Finite causal solve and actual output check

For each response channel, with exact observed native captured
normalized PCM x and y, solve the two-training-record finite problem

`min_h Σ_j ||linear_convolve(x_j,h) - y_j||² + λ ||h||²`,

where h has exactly L causal coefficients and `λ = ridge_relative *
Σ_j ||x_j||²`. The physically silent reference tails assure the full
linear response is within the actual captured span. All longer
mathematical convolution rows are therefore zero; they are not an
excuse to wrap or truncate response. The f64 FFT pad is at least the
full linear convolution extent; the projected normal operator uses
only causal lag positions 0..L-1. Deterministic positive-definite
preconditioned conjugate gradient uses the positive reciprocal
circular spectrum **only as a preconditioner** and the finite normal
operator for every actual iterate. Recompute the true relative normal
residual after convergence (≤1e-9) and refuse nonfinite/nonpositive
curvature, unobservable or ill-conditioned excitation and budgeted
nonconvergence.

Outputs are canonical mono IEEE FLOAT32 48 kHz RIFF `fmt`/`fact`/
`data` IRs, with coefficient zero at excitation lag zero; no gain
normalization, onset trim, hidden inversion or arbitrary phase EQ.
These are impulse response coefficients, **not recording clock** BWFs,
so original BWF/iXML clock metadata is retained in the manifest rather
than incorrectly attached to derived assets. Every reopened actual
FLOAT32 coefficient word is checked, and its recomputed relative
normal residual must be ≤5e-6. All actual training and independently
heldout sample predictions (including quiet guards/decay) are computed
from the actual reopened coefficients and must meet the caller's
minimum prediction SNR. Heldout data cannot enter fit or amplitude
normalization. The measured transfer may include both loudspeaker
and microphone response as well as the room; no deconvolution of
unmeasured equipment takes place.

## Provenance and publication

Work runs on a private complete reviewed full-SHA source snapshot.
Strict BWF parse and actual consumed interleaved PCM-range hash must
agree; exact actual support hashes retain each capture and its
reference PCM identity. The source manifest preserves real physical
and recorder roles and absolute source clock. New IR files and
manifest are reopened, rehashed, and then live original and private
snapshot are full-byte rehashed. Atomic create-only publication
refuses same-stat late source change or competing destination; no
source or live Kimo project mutation occurs.

## Independent reproduction

`tests/native_room_response_stdio.py` exercises actual native command
on a small independently authored nonmusical technical fixture,
explicit dense time-domain finite ridge matrix and independent
Cholesky solver, full coefficient and FFmpeg decode, full prediction
comparison, actual registered IR Kimo convolution graph on a novel
nonmusical impulse sequence, exact crop and invalid-input refusals.

The optional extended proof also uses a **real measured room IR**
from [TU Budapest PRAIRE C024 studio](https://last.hit.bme.hu/en/documents/case-024-studio-w),
MIT dataset copyright 2023 TU Budapest ([data license](praire-data-license.txt),
[dataset license page](https://last.hit.bme.hu/en/praire)). It is a
published measured IR, not the original raw excitation/response
recording. Download the small official archive as a separately
reviewed nonmusic engineering fixture; no network access occurs in
the engine or normal test. Archive SHA-256
`68b371e2ae702bec35ada7c3c80fff8ebfe4d1ac46cc2e5d532f1818f29ed366`;
member `C024-01-W.flac` SHA-256
`9e973796f97206e6fca76e710471823dc1b3920a31dc1bdf8614a36754d8d3fb`.
The decoded mono native 44.1 kHz 44,100-sample measurement is explicitly
resampled with SciPy `resample_poly(160,147)` then cropped to its first
32,768 causal 48 kHz coefficients without gain normalization. The
technical nonmusical excitation+response PCM24 captures are then
**simulated** through that known measured room filter. This is an
external real measured response oracle, not a claim of live acoustic
capture or original raw field recording. The independent larger
finite convolution `scipy.signal.fftconvolve`/correlation
`LinearOperator` and SciPy conjugate gradient compare all coefficients
and full heldout actual predictions; the resulting native IR is used
in the actual Kimo convolution master and compared across every sample.

```sh
# Public authorized MIT acoustic impulse-response data; optional proof only.
curl -fL 'https://last.hit.bme.hu/sites/default/files/documents/C024%20-%20studio.zip' -o /tmp/PRAIRE-C024-studio.zip
OPENBLAS_NUM_THREADS=1 KIMO_VERIFY_ROOM_RESPONSE_REFERENCE=1 \
  KIMO_ROOM_REFERENCE_ARCHIVE=/tmp/PRAIRE-C024-studio.zip \
  KIMO_VERIFY_ROOM_RESPONSE_RACE=1 \
  python3 tools/validation/native_room_response_panel.py \
  /absolute/kimo-mcp /new/absolute/evidence-dir
```

The full actual native proof retains derived IRs, source BWFs,
independently predicted and observed heldout samples, actual Kimo
convolution prints/crops, full measured metrics, original licensed
FLAC member and its data license. The optional Linux inotify tests
exercise late same-stat source mutation and competing publication.
No original protected music or reconstruction is used.

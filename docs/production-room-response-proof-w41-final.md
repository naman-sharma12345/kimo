# W41 measured room-response acquisition: final native proof

Fresh complete actual native verification passed on exact production
candidate `f37522c54aa0`, executable SHA-256
`3b84326787e7f4a15b91685dd8d5e9cacb6c39cc559862457d21289a577cca78`.
The final actual run verifies the physically bounded correlation
report (only roundoff is clamped to [-1,1]; no sample/SNR/gate
change), exact unchanged IR/PCM files, source and destination races.

Two independent test profiles use original nonmusical diagnostic
excitation and actual native four-column PCM24 iXML BWF input:
small RIFF 48 kHz dense ground-truth filters on two microphones and
large RF64 48 kHz simulated capture through a real measured studio
IR from TU Budapest PRAIRE C024. The latter is original licensed
mono FLAC `C024-01-W.flac`, 44,100 samples at 44.1 kHz, archive
SHA-256 `68b371e2ae702bec35ada7c3c80fff8ebfe4d1ac46cc2e5d532f1818f29ed366`,
member SHA-256 `9e973796f97206e6fca76e710471823dc1b3920a31dc1bdf8614a36754d8d3fb`.
The response is independently resampled 160/147 then explicitly
cropped to 32,768 causal 48 kHz coefficients, no gain normalization.
This is a **real measured acoustic response used in simulated
excitation/captures**, not the original raw field capture, and
nothing from a music recording. Data source and MIT attribution:
[TU Budapest PRAIRE](https://last.hit.bme.hu/en/praire),
[C024 studio](https://last.hit.bme.hu/en/documents/case-024-studio-w),
[data license](praire-data-license.txt).

| Verified property | Actual final result |
|---|---|
| Complete native IRs | 3 mono FLOAT32 RIFFs, 128 + 128 + 32,768 causal taps |
| Complete actual IR payload | 33,024 words / 132,096 bytes exact whole FFmpeg decode |
| Independent finite-ridge reference | 32,304 words bit-identical; maximum coefficient error 2.1809304917574934e-8 |
| Relative known-fixture IR error | At most 1.7579952007756575e-7, large measured-room simulation |
| Finite causal solve iterations | 17, 17, 55, all within admitted 64-iteration bound |
| Recomputed true normal residual | ≤7.965799812749372e-12 |
| Actual reopened FLOAT32 normal residual | ≤2.351761479645902e-8 |
| Independent full heldout prediction | 104,189 observed and predicted sample words |
| Independent full heldout SNR (two dense, one measured-room simulation) | 120.099771285657, 119.87446061245805, 127.5262863248738 dB |
| Actual independently reproduced prediction metrics | Maximum absolute reported metric discrepancy 1.4168222151056398e-10 |
| Native actual new IR asset reuse | Kimo's pinned convolution insert processed six independent speakers on an original novel impulse sequence |
| Actual complete Kimo FLOAT32 convolution masters | 576,000 words / 2,304,000 bytes exact whole FFmpeg decode; 476,270 words bit-identical to independent direct convolution, maximum linear discrepancy 1.3877787807814457e-17 |
| Actual native crop | Both full graph outputs and actual FFmpeg decode compared exactly against the complete master's sample crop |
| Transactional refusals | All 20 passed incl actual late same-stat source change and competing destination sentinel |

The dense solver directly constructs the time-domain finite normal
matrix then uses independent Cholesky; the large independent SciPy
1.17.0 FFT-convolution/correlation `LinearOperator` solves the same
finite constrained linear ridge problem without native projected
spectral preconditioning. Complete actual coefficients, all actual
heldout samples and all actual native graph output samples are
compared; the independent FFmpeg 7.1.6 decoder is real whole-file
verification rather than sample spot-check. Native `max_prediction`
correlation is physically bounded in all actual cases; the long
fixture's measured unity value reflects roundoff-limited diagnostic
precision, not exact signal equality. Measured SNR and actual whole
sample error remain authoritative.

Refusals cover a wrong or changed complete SHA, duplicate/incorrect
physical recorder identity, missing causal handle, overlapping
reviewed supports, changed heldout room, duplicated training stimulus,
weak/narrowband excitation, silent response, excessive real decay
guard, PCM24 rail clipping, nonzero preceding and end reference
handles, physically short capture, non-native 48 kHz clock, existing
destination and actual late source/destination races. No previous
output or source bytes were clobbered and no project was changed
by the measurement tool. Separate actual accepted IR import and
convolution processing preserved the native clock and source.

## Retained evidence

`w41-room-response-f37522c54aa0/` contains both actual native
source/capture fixtures, all actual IRs and manifests, independently
predicted and observed heldout sample files, actual registered IR
Kimo convolution masters and crops, refused fixtures, licensed
measured FLAC member and license, metrics and the visually reviewed
actual impulse envelope / heldout waveform panel.

- Actual dense IR file SHA-256s:
  `a56281edbf3910eeff250df5bd779c72341476a091e212d7fa40d53de87f7371`,
  `19675c4913779bfc1608d8b8fadb41190362331bfa2091a8755af25ca706c45f`.
- Actual long measured-room simulation IR SHA-256
  `613d3f0ec6fd14fd94b0e654cafbfe4975cfaf6e97283a11302156a83b846d32`.
- Actual native convolution PCM payload SHA-256 dense
  `15b06f1e0efadee2f6a73588117618f735c39d582e7f8fae35d5e2e29c022441`,
  measured-room simulation
  `a349de548a720cb22e443599e1c6ec83e2218461e57a3b6ae29ec384873a14da`.
- Dense and measured-room actual manifests SHA-256
  `c310a2f11adefaaa7a181fbaa77ba277faabab273ccdf350f159988cf83bab1c`,
  `eee59e827c9cd762b93007b7d6b138030c9234bcd4c2819916c303c0bd90b2cf`.
- `metrics.json` SHA-256
  `d66822822a13fbf049eb1f1e2dea22c4fbd92ad9398f054ed51b6982fef0998c`.
- `native-room-response-proof.png` (1600×1090) SHA-256
  `d327c0bce3fb867a983f1075cb23c6adadb80eaa13af3ab900dc4583d3066418`.

These are objective finite-linear-response verification metrics
on a controlled synthetic/real-measured-filter replay workflow.
They are not measurements of real-world dialogue quality, actual
room capture SNR, blind restoration, equipment/room separation,
subjective reverb accuracy, ISO certification or general competitor
superiority. See [profile and reproduction](production-room-response.md).

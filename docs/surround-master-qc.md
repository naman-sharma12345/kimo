# Independently inspect and verify a finished 5.1 master

`inspect_surround_master_qc` measures a real standalone local deliverable,
rather than trusting an export report, archive manifest, filename, duration
estimate, decoded downmix, or arbitrary channel count. It writes nothing
and does not change the project.

The deliberately strict profile is RIFF/WAVE or RF64, WAVEFORMATEXTENSIBLE,
native 48 kHz **5.1(side)** in declared FL, FR, FC, LFE, SL, SR order (mask
0x60f), PCM24 or IEEE FLOAT32. It validates actual chunk sizes, packed frame
alignment and RF64 ds64/floating-point fact sample counts, refuses ambiguous
layouts and nonfinite samples, and admits optional BWF v0–2 with an exact
time reference. Standard bounded ancillary INFO, JUNK, PAD, iXML, axml and
MD5 chunks may occur; unknown/duplicate structural chunks, playlists and
RF64 extended size tables do not. At most one programme day, 1,024 chunks
and 16 MiB of header/ancillary metadata. The BWF value means the first native
sample time reference, not a validated calendar recording date, recorder
clock sync or preserved originator identity.

The result includes SHA256 of **every file byte** and SHA256 of the actual
interleaved PCM payload. Hashing occurs from the same input pass that measures
native samples; then the file is independently reopened and fully rehashed
before returning. This makes a stale same-size/same-timestamp file fail a
reviewed identity check. Compare entire-file pins and actual native sample
counts/BWF time references across a group of deliverables; a matching BWF
reference alone does not establish synchronization or shared take identity.

Per-channel reports include digital zero count and silence, mean/DC offset,
linear RMS and sample peak, integer PCM24 rail-code hits (not proof of
clipping), and over-unity FLOAT32 values (not automatically an error).
All 15 speaker pairs report centered Pearson correlation, or null for
constant/silent channels; antiphase or silent LFE can be intentional. The
native 48 kHz gated BS.1770 programme meter returns integrated/momentary/
short-term loudness and example 4× reconstruction true peak. This is a
finite standard example estimator, not certification of a compression
codec, a DAC or a receiver's playback routing.

Optional constraints (any unmet requested check refuses):

- `expected_sha256`: reviewed lowercase full-file digest; `expected_sample_frames`
  and `expected_time_reference_samples`: exact native sample integers
  (decimal strings are accepted); `require_bwf:true`.
- `required_signal_channels`: explicit speaker names that must have at least
  one nonzero native sample (not a subjective audibility judgment).
- `max_abs_dc`: common normalized linear limit on absolute channel mean;
  `no_over_unity:true`: require all samples to stay at or below unity
  magnitude.
- `pair_checks`: distinct speaker pairs with explicit centered Pearson
  correlation `min` and/or `max` thresholds, e.g.
  `{"first":"FL","second":"FR","min":-0.1}`. Undefined correlations fail
  an explicit pair check.
- `delivery`: read-only `analyze` or `verify` loudness/true-peak contract;
  no gain normalization, clipping, resampling, or re-encoding.

No requested requirements means `qc_status:"measured"`. All requested
verifications met means `"verified_requested_checks"`, not universal
broadcast-spec compliance. A measured delivery analyze target doesn't
become a strict requirement unless the caller explicitly chooses verify.

Run `KIMO_BIN=/path/to/kimo-mcp python3 tests/surround_master_qc_stdio.py`
for independent signed integer/float sample oracles, actual FFmpeg decoding
and meter comparison, RF64/BWF and transactional read-only refusal cases.
The fixture uses original technical signals.

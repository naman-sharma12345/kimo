# Anchor-constrained elastic dialogue and Foley timing

Replacement dialogue and edited Foley often need to fit a specific
picture/record sequence without making voices change pitch or
smearing important consonants and impacts. Kimo's constant linked
film-speed WSOLA handles the narrow 24↔25 film conform; this separate
`conform_verified_native_elastic_performance` command supports a
reviewed variable source-to-target sample timing plan. The actual
operator must choose the timing intervals and explicitly protect
critical transient/word regions. No automatic speech or lip reading,
voice cloning, hidden phrase deletion, or inferred sync to picture.

## Admitted native profile

- Actual direct local PCM24/48 kHz RIFF or RF64 BWF with reviewed
  full file SHA-256, complete native recording/source clock and iXML
  physical/recorder channel identities. Select one to four distinct
  actual physical microphones with their recorder IDs; a single
  timing/grain path applies to every selected microphone. No stereo
  summing, independent per-mic warp, SRC or input format inference.
- Supply native `source_start_sample`, explicit reviewed target
  `target_bwf_time_reference` (large integer may be decimal string),
  and contiguous ordered `spans`. Each span's `source_frames`
  and `target_frames` are exact native integer counts. `copy`
  requires identical lengths and protects the entire original
  interval without processing; `elastic` requires unequal lengths
  and target/source ratio 0.8..1.25, at least four 15 ms target
  hops and no more than four seconds of source or output per span.
  Total source and output up to 20 seconds, 2..16 spans inclusive,
  including at least one copy and one elastic span. Bound actual
  aggregate samples/memory and deterministic correlation work;
  unsupported very long/complex performance fits must be split
  into separately reviewed portions rather than silently truncated.
- Both clock origins and physical source half-open extent must
  agree with actual source bytes, target clock and source/target
  final extent must fit the native BWF day. These are record sample
  anchors, not inferred capture timing or phrase boundaries.
- Caller selects minimum full-rate correlation per energetic
  microphone (0.70..0.99). Actual overlaps cannot substitute a
  mismatched quiet/loud region or >2×/<0.5× amplitude change.
  Independent high-energy isolated transients in any elastic span
  are expressly refused; move them into exact `copy` spans. If
  speech/room response changes too abruptly for a coherent path,
  refine the reviewed spans or use a protected copy, rather than
  silently claiming every retime is safe.

## Native endpoint-constrained algorithm

Use the existing audited FilmCraft `Wsola` 15 ms (720 samples) hop,
8 ms (384-sample) local search and raised cosine `sin²`
complementary weights (vendored FilmCraft MIT or Apache-2.0
`crates/kimo-fc-audio/src/stretch.rs`, original commit
25979b15a419d4457fb67ea5e10c1a15d2e56b62). This extension adds
explicit endpoint-constrained shared-channel grain search, not
another constant tape-rate resampler. Each arbitrary native target
span is divided into its exact near-equal integer hop lengths
(≤720, no arbitrary endpoint rounding). When a hop is 720, use
FilmCraft's actual stored window; for shorter near-equal hops use
the same documented raised-cosine samples on that exact support.

The first output hop is an exact native source copy; the penultimate
grain is constrained to the exact original penultimate/tail source
extent; the final output hop is an exact native tail copy. Each
interior grain searches near the rational interpolation to the
fixed endpoint anchor within ±384 source samples, and may advance
only from one quarter to twice its previous hop. Candidate geometry
must allow all remaining bounded forward grains and real source
continuation. Score the previous grain's natural continuation
against each candidate's actual sample overlap separately for all
physical microphones (no polarity-cancelling mono sum). Both quiet
channels are exempt; active pair levels and both raw and mean-centered
AC normalized waveform correlation must meet the declared threshold.
Both raw and AC RMS ratios must be 0.5–2.0; AC-quiet pairs are exempt from
AC correlation only if both are quiet and the raw/DC checks pass.
Mean (DC) step cannot exceed the greater of −80 dBFS and 0.25 times the
larger AC RMS. This prevents a DC-biased microphone masking cancellation
of its actual alternating waveform. Deterministic stride-4
coarse correlation and bounded full-rate refinement select a common
forward beam of four paths; rank by minimum full-rate per-mic
coherence, cumulative coherence, nominal distance and deterministic
position order. Every emitted actual selected overlap is rechecked
at full sample rate. This is a bounded best-path heuristic, not a
global-optimal or general polyphonic/stretch quality claim.

Within an elastic span, use complementary raised-cosine overlap of
actual native source samples with one final FLOAT32 rounding; no
sample-rate conversion, pitch-shift transposition, filler or
hallucinated content. Refuse if the forced real endpoint overlap
cannot meet the same quality gate. As first and last hops are exact
copies, all adjacent span joins preserve the original adjacent
boundary source words even at a nonquiet but coherent join, and
all caller-protected copy islands are bit-exact PCM24/2^23
FLOAT32 lifts. Time map anchors at span endpoints are exact native
record samples. Internal waveform landmarks in the elastic span
are not promised to map linearly or exactly; put important
consonants/impacts in exact copy islands.

## Output and provenance

Creates one new native mono IEEE FLOAT32 BWF per reviewed microphone,
exact target sample count and explicit target record time reference.
The actual original acquisition clock, source filename, actual iXML
identities and complete PCM source extent are retained in the
manifest. Derived BWF carries an honest newly derived record clock,
not copied/counterfeit acquisition UMID/loudness/iXML metadata.
Manifest records each exact source and target span, protected and
elastic endpoint frame counts, every actual emitted grain and full
microphone overlap metric. Native words are not gain-normalized or
invented and all actual output words are reopened and checked.

The source is a guarded private complete SHA-verified immutable
snapshot; strict native BWF parse authenticates full file identity,
and actual consumed selected interleaved PCM range hash independently
matches parsed support before processing. Actual output files and
manifest reopened, rehashed; both private snapshot and live source
rechecked in full immediately before atomic create-only publication.
Refuse stale source including same-stat mutation and competing
output. No live project or original source mutation.

## Independent proof

`tests/native_elastic_performance_stdio.py` authors independent
nonmusical engineering harmonic-rich periodic diagnostic waveform
with hard transient copy islands and two phase-related physical
microphones. It checks every actual output word against a direct
independent complete source-sample assembler, exact protected and
endpoint words, full direct overlap math and restored exact periodic
pitch on both stretch and compression, linked microphone phase,
actual FFmpeg PCM and target BWF header, complete refusal and race
checks. Optional direct NumPy window-matrix path oracle independently
replays complete coarse/refined trajectory policy (not native code),
verifies every actual chosen overlap and reports exact path agreement;
periodic equal-quality candidates can differ only within numerical
correlation tolerance. The negative DC-biased discordant mic must be
refused rather than passing due to its large DC level. The optional live
race proof also verifies a changed output child (same-size/restored mtime)
and an unexpected extra member after completed manifest write, no
publication. Source-first final stage verification rehashes exact members
and checks actual regular handle identity and native change clock.

Real licensed speech optional proof: **Vealhurl/Lingua Libre**
[“reported speech”](https://commons.wikimedia.org/wiki/File:LL-Q1860_(eng)-Vealhurl-reported_speech.wav),
CC0 public-domain dedication, actual original mono 48 kHz PCM16 WAV.
Exact source SHA-256
`2e179b09912bbdaef3c5cafc3ec14cbce0236b1b4342916912963167dcda6136`.
No music is fetched. The original data chunk declares and physically
contains all 75,648 PCM16 frames, but its outer RIFF size incorrectly
ends four bytes early; a strict outer-RIFF read omits two physical words.
Direct actual complete data-chunk bytes and independent FFmpeg decode
agree exactly; all 75,648 physical words are lifted without inference
or padding into an independently authored PCM24 BWF with exact native
clock and selected real original spoken signal. Explicit voiced
intervals at source sample 23,040 (3,840→4,200) and 47,040
(4,800→4,320) are elastically processed; the rest of actual utterance
is preserved exactly. Independent actual waveform/correlation and
measured pitch diagnostics are used, not semantic intelligibility,
voice synthesis, or automatic lip-sync assessment. This is a
reviewed voice timing fit, not a claim of a measured replacement
performance aligned to actual film lips.

```sh
curl -fL 'https://upload.wikimedia.org/wikipedia/commons/5/5b/LL-Q1860_%28eng%29-Vealhurl-reported_speech.wav' -o /tmp/reported-speech.wav
OPENBLAS_NUM_THREADS=1 KIMO_VERIFY_ELASTIC_REFERENCE=1 \
  KIMO_ELASTIC_SPEECH_WAV=/tmp/reported-speech.wav \
  KIMO_VERIFY_ELASTIC_RACE=1 \
  python3 tools/validation/native_elastic_performance_panel.py \
  /absolute/kimo-mcp /new/absolute/evidence-dir
```

Retain actual original source, exact reviewed performance BWFs,
derived native outputs, exact timing/grain reports, rejected inputs,
metrics and actual source/derived waveform panel. No protected music,
no voice cloning or competitor superiority certification.

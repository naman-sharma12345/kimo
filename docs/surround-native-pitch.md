# Pitch-preserving 5.1 film conform (bounded profile)

For a saved surround graph route with `source:"native_5_1"`, opt in with
`pitch_conform:true`. This is mutually exclusive with `tape_conform`;
the tape route deliberately changes pitch with speed. Existing routes and
serialized projects retain their old behavior. A project containing this flag
needs reader schema 20 or newer.

* Exact forward constant speed must be 24/25 (0.96), 25/24, or unity. The
  timeline start/duration and source in-point must be on the integer 48 kHz
  sample lattice; the ratio must also put the source in-point exactly on the
  retimed sample lattice. No reverse, freeze, nonlinear speed or split edit.
* A route uses explicitly audio-only clips from reviewed and fully SHA256-pinned
  5.1(side) WAVEFORMATEXTENSIBLE native PCM24 or FLOAT32, 48 or 96 kHz. The
  current profile admits size-consistent RIFF or RF64 and at most 120 seconds
  per recording; no video/multistream files, ambiguous layouts, incomplete
  samples, source playlists, implicit gap repair or unreviewed proxy.
* The native PCM payload is decoded to a private origin spool from bytes verified
  by that full-file digest. 96 kHz undergoes explicit continuous 128-tap rational
  Kaiser conversion to 48 kHz (double internal precision, float32 output).
  Unity bypasses waveform time stretching entirely. The original is never
  edited and identity is checked again before publication.
* A single common six-channel waveform-similarity overlap-add (WSOLA) time warp
  uses the FilmCraft DSP hop/window geometry (15 ms hop, ±8 ms search,
  raised cosine), with a 6D correlation search rather than summing channels
  to mono. That avoids cancelling antiphase material in the alignment guide.
  Every channel receives the same overlap and grain position; origins are
  absolute so exported crops do not restart this history.
* The nonunity profile scans for isolated hard transients before processing;
  a >1% full-scale adjacent jump with >=25% of the local 64-difference energy
  is refused, as are active overlaps with very weak normalized correlation
  (<0.55). This is conservative. It is not a universal transient detector,
  dialogue/musical-quality guarantee, or timecode synchronization system.
  For unsupported material, render a reviewed conform upstream. The command
  does not clip, normalize or invent missing source samples.

Use the same authored surround export commands; `native_rate_conform.pitch_conform`
reports the exact admitted rates/spans. Headroom is available through
`export_surround_float_master`; normal PCM24 delivery still refuses overload.
The common downsampling profile is explicit in the per-clip report.

`tests/surround_native_pitch_stdio.py` compares 48/96 kHz original technical
antiphase signals with independent Fourier projections, tape conform,
sample-by-sample unity/crop/reload, schema gate and transactional refusals.
These are narrow objective tests, not arbitrary pitch quality claims.

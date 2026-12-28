# Actual source-handle recorder crossfade on live managed reels

A hard picture cut is not always the right dialogue seam. Ordinary legacy
audio fades cannot safely extend independently certified native 48/96 kHz
multicam recorders: their exact source clocks, live generated identities and
committed group geometry matter. This reviewed transition produces a true
overlap of both original recorder waveforms, **without moving the picture
cut or changing either committed native sound strip**.

```json
{
  "left_multicam_id": "multicam-left",
  "right_multicam_id": "multicam-right",
  "before_samples": 480,
  "after_samples": 720,
  "law": "linear",
  "role_pairs": [
    {"left_role":"boom","right_role":"boom"},
    {"left_role":"radio","right_role":"radio"}
  ]
}
```

Use `plan_managed_recorder_crossfade` to review the exact 48 kHz record seam,
half-open overlap, actual extended native source intervals, source clock
identities and verified original bytes. Apply the identical request with
`expected_plan_sha256` from preview via `apply_managed_recorder_crossfade`.
Clear with `clear_managed_recorder_crossfade` and the transition's
`crossfade_id`; clear removes the envelope metadata, not the reels.

The overlap is `[cut-before_samples, cut+after_samples)`. For integer
record sample `j = sample-(cut-before_samples)` and length
`N = before_samples+after_samples`, use `u=j/N`:

- **linear:** outgoing gain `1-u`, incoming gain `u`.
- **equal_power:** outgoing gain `cos(pi*u/2)`, incoming gain
  `sin(pi*u/2)`.

The envelope is computed using the absolute integer sample position,
not a rounded seconds or frame clock. The first incoming sample has
zero gain, the exclusive end returns to the incoming original strip
at gain one. The outgoing source plays its actual post-cut handle;
the incoming source plays its actual pre-cut handle. At 96 kHz,
extending a window uses two native source samples per 48 kHz record
sample while preserving its original odd/even phase. The decoder requires
real source samples and all 128 native FIR taps on both sides of the
expanded interval. No inferred sync, synthetic extrapolation, silence pad,
file conversion or extra rendered media is inserted.

This first profile admits adjacent butt-cut managed native reels on adjacent
unlocked, unmuted track slots, with a complete explicit one-to-one pairing of
all recorder roles and matching native channel layout for each pair.
The gains of unrelated ordinary tracks and the base managed clip objects
remain unchanged. The original clip gain and pan still apply; the standard
final stereo limiter retains its normal behavior if levels exceed its
ceiling. The measured exterior is bit-exact in the unclipped technical
fixture below. The transition does not disable or bypass output mastering.

Saved projects containing the typed transition use schema 33, so older
readers cannot silently omit the audible overlap. The renderer constructs
straight ephemeral native decoder windows and applies the integer envelope;
it never edits live clip geometry, source-in, IDs, native certificates or
digest. Offline/changed originals refuse on strict render. Missing handles,
overlapping other managed reels, duplicate pairings, preexisting clip
processing, locked/solo/muted tracks, relevant live dependencies or unsafe
master/surround state refuse. Each managed reel belongs to at most one
transition in this initial profile. A structural edit that makes the
transition stale must first clear or explicitly re-review it.

Whole stereo picture/audio playback and export use the actual transition.
Nominal source/post-filter clip reads remain original source inspection,
not the final mixed envelope. For post-mix samples read `target:"mix"`;
isolated track or clip post-mix reads cannot silently drop the pair.
Interchange profiles that cannot represent this independent native
transition refuse; use the actual rendered stereo mix or clear/review the
transition before AAF/EDL/XML/OTIO handoff.

## Actual stock and independent PCM proof

```sh
python tools/validation/native_managed_recorder_crossfade_stock.py \
  /path/to/kimo-mcp /path/to/cc0-originals /new/output-dir --preview
```

The driver uses the documented [CC0 silent stock originals](../reference/STOCK_FOOTAGE_SOURCES.md)
and independently generated PCM24 BWF recorder sources (48 kHz mono and
96 kHz stereo) with distinct odd native origins. It compares the **entire**
original and crossfaded stock scene pictures in native FLOAT32 format and
every F32 stereo/PCM16 output against independent original source words,
257-tap f64 Kaiser-sinc and integer sample envelopes. A pair of unrelated
locked PCM tracks remains above/below the live reels throughout the proof.
It checks both laws, source identity and physical-handle refusals, stale
structural operation and unsupported export, exact exterior samples,
range inspection, undo/redo, saved schema and reload/clear restoration.
The PNG shows actual PCM readbacks and picture; the optional MP4 is a silent
slowed visual inspection, not a substituted synthetic waveform or music.

**W36 actual native verification:** [metrics receipt](managed-recorder-crossfade-w36-proof.json) and [stock picture / actual waveform contact](../assets/native-managed-recorder-crossfade-w36.png). The final production binary matched 126 complete FLOAT32 picture frames and 403,614 PCM16 codes with zero FLOAT32 audio bit mismatches in this fixture.

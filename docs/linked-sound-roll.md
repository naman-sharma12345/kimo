# Make a sample-exact J-cut or L-cut across linked shots

Dual-system dialogue editing can move the sound boundary without moving the
picture boundary. `plan_linked_sound_roll` and `apply_linked_sound_roll`
operate on two persistent, adjacent linked A/V groups. Both groups must use
the same picture track and matching sets of separate microphone tracks, with
one contiguous current sound boundary shared by the microphones.

## Preview then apply

For a ten-millisecond early sound transition (a J-cut), select the left
and right picture groups and preview:

```json
{
  "left_group_id": "avlink16",
  "right_group_id": "avlink21",
  "delta_samples": -480
}
```

The response describes the fixed picture cut, signed sample displacement,
old/new sound boundary, source-in samples and authoritative ticks of each
microphone. The microphone mapping is by actual destination track, not input
array order. For an L-cut, use a positive displacement relative to a straight
cut. For an already split edit the displacement is relative to its current
sound boundary, and the response labels the resulting J/L orientation relative
to the fixed picture.

Apply the identical request using `apply_linked_sound_roll` with the
`expected_plan_sha256` from the preview. The source-in of each incoming
microphone changes with its own offset; no new clips or IDs are allocated.
All microphones change as one undoable operation. A locked picture is fine:
its geometry and media never change. The sound tracks must be unlocked.

## Verification and supported scope

- Native integer picture clocks and 48 kHz samples, including fractional NTSC
  clocks. Residual sub-sample ticks from previous picture edits remain
  authoritative; the new cut is translated by the requested whole samples,
  not snapped again to a picture frame.
- Original sound files on both sides must carry full original-media pins and
  one continuous, zero-origin native mono/stereo uncompressed 48 kHz PCM
  stream with sufficient verified handles. Each prefix proof is bounded to
  one hour. No file is rewritten.
- Every microphone must retain a positive duration and overlap its own
  associated picture. Existing microphone cuts must meet at a common
  projected sample. This profile refuses ordinary overlaps, incomplete
  matching track scopes, temporal clip processors, nonstatic clip controls,
  unsafe live bindings and stale review state.
- The signed change is limited to 60 seconds per operation, and the original
  source handles are independently checked. Exactness concerns source PCM
  selection and record placement, not a guarantee about downstream effects
  with memory (track/master fades, filters, compressors and other processing).

The test `cargo test -p kimo-core --test linked_sound_roll` creates native
30000/1001 picture plus two separate stereo microphone tracks, starts with
a picture roll carrying fractional NTSC residuals, and checks subframe J/L
operations against independently authored PCM sample codes. It also checks
every picture, undo/redo/reload, stale media, review digest refusal, overlap
and lock behavior.

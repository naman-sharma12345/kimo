# Atomic mixed-track cut-through extraction

The existing `plan_linked_range_extract` / `apply_linked_range_extract`
commands retain their default whole-material behavior. Explicit
`boundary_mode: "split"` extends this transaction to an In/Out range crossing
the interior of existing linked picture and dual-system sound clips, and
ordinary native-media or static graphic layers on the selected sync tracks.

Example preview:

```json
{
  "start_frame": 3,
  "end_frame": 8,
  "track_ids": ["picture-track", "lav-track", "boom-track", "broll-track"],
  "marker_mode": "preserve",
  "boundary_mode": "split"
}
```

Apply the identical request with the exact returned `plan_sha256` as
`expected_plan_sha256`. Preview is read-only; application checks the sources
and project again, then publishes one undoable candidate. The half-open region
is removed, and the material after the Out point shifts back by the removed
duration on the selected tracks only. No separate razor/delete commands,
temporary clip IDs or intermediate gaps enter project history.

The preview names actual retained pieces, exact old and new tick coordinates
and native audio sample/source boundaries. Existing group and clip IDs stay
with their left remainder or sole surviving right remainder. Only if both
sides survive is a new right group and its member IDs (or a new ordinary right
clip ID) allocated; new clips have no copied `@name` selector. They occupy the
original layer stacking slot. All created IDs are preflighted across current,
nested, multicam and historical sequence identities.

## Supported cut-through profile

- Exact integer or supported rational NTSC project clock. The removed duration
  must be integral in native 48 kHz samples, even for picture-only selected
  tracks. At 30000/1001 fps this means a multiple of five frames. Removing a
  nonintegral duration cannot guarantee the same source sample count and
  relative picture synchronization for every future independently phased
  microphone; the tool refuses instead of rounding a whole edit silently.
- Linked groups with all members in the explicit selected sync scope. Every
  interior boundary in a group must cross its picture and each independently
  timed microphone. The group can already have a J/L cut or a fractional NTSC
  edge residual elsewhere; surviving external start/end/source ticks are
  preserved. If a picture boundary and interleaved microphone handles would
  leave an orphan sound-only exterior piece, refuse instead of guessing.
- Cut-through media: source-local static unity-rate controls, muted native
  CFR picture at the project rate and/or separate ordinary 48 kHz native
  mono/stereo PCM WAV/BWF sound. The existing pinned source verifier
  independently checks its decoded native frame/sample extent. Each affected
  media original (including whole shifted/removed clips) needs a reviewed
  full original pin, verified again before publication.
- Ordinary static solid/gradient/vector-shape layers are also supported.
  Ordinary picture and sound clips are addressed independently on the same
  frame/PCM clock and retain their existing stacking order. Partial audio
  uses actual projected native sample edges, not fractional picture ticks.
- Temporal processing, animated clip controls, mismatched J/L scope,
  unresolved or live external clip dependencies, managed multicam, transcript
  bindings, unsupported caption/ungroup anchors and transitions at the cut
  are refused. Existing whole-material range extraction remains available
  for broader supported whole-clip workflows.
- Markers retain the existing explicit preserve/ripple policy, including
  refusal of a straddling duration marker in ripple mode. Track/master
  automation remains timeline-anchored, rather than silently retimed;
  the guarantee is exact retained original picture/source PCM geometry,
  not equality of newly evaluated global temporal processing.

An unselected track is unchanged, including an unselected locked track.
A locked selected track, missing or changed original, stale plan,
nonintegral sound displacement or occupied generated ID cannot partially
apply the operation.

For a sequence-wide extract retaining live managed reel recipes, use the
[explicit live multicam profile](editorial/multicam-extract.md).

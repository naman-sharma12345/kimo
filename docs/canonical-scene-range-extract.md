# Canonical scene ripple and precise instance conform

Reuse the existing reviewed `plan_linked_range_extract` /
`apply_linked_range_extract` transaction on an authored reusable scene, rather
than opening and flattening every live copy. A **source-local** In/Out
deletion now has an explicit instance policy:

```json
{
  "sequence_id": "sequence31",
  "instance_policy": "conform_source_windows",
  "start_frame": 5,
  "end_frame": 10,
  "track_ids": ["sourcePicture", "sourceBoom", "sourceLav"],
  "boundary_mode": "split",
  "marker_mode": "preserve"
}
```

Use the actual canonical track IDs from `inspect_sequence_sources`. Canonical source authoring also admits the existing pure `add_audio_clip` operation in `edit_sequence_source`, so independent recorder tracks can be authored directly from already imported media. Review
the preview and apply the same request plus its `expected_plan_sha256`.
Routing without a sequence ID retains normal top-level extraction unchanged.

The tool stages the existing exact split extractor on **all** authored tracks
of one leaf scene. It preserves its surviving picture/PCM source windows and
native identities, allocates guarded fresh IDs only for second remainders,
and publishes one new authored scene revision.

For an In/Out deletion [L,R), define:

- F(t)=t, when t<=L;
- F(t)=L, when L<t<R;
- F(t)=t-(R-L), when t>=R.

An existing direct instance [a,b) uses [F(a),F(b)) in the new scene. Its
record start, clip ID, track and admitted local appearance remain unchanged.
A trim entirely after the deletion therefore still shows its same native
source window, with an adjusted source-in. A crossing trim shrinks by its
deleted intersection, joining surviving source pieces. A trim before the cut
does not change. An entirely consumed instance is refused; explicitly remove
or retarget it first.

Direct usages in the master timeline **and** authored canonical parent
definitions are mapped once. A modified canonical parent's authored revision
increments once, regardless of how many copies of it are placed elsewhere.
All dependent expanded compatibility views are rebuilt with the existing
canonical reconciliation; projected child IDs are still derived from their
owner and authored IDs. Indirect parent usages keep their parent's existing
record window. If a parent becomes shorter than an existing indirect trim,
the plan refuses instead of implicitly rippling its surrounding edits.
Existing saved historical revisions remain immutable. The preview enumerates
source/instance old/new tick windows, native samples, shortened record extents
and affected revisions. Master record starts, unrelated clips, global markers
and track scope are preserved. Any newly opened master gap is deliberate; the
tool does not perform a second master ripple.

## First exact profile

- A same-raster, same rational picture-rate canonical leaf scene, with
  separate native muted CFR picture and ordinary independent 48 kHz mono/stereo
  PCM WAV/BWF sound tracks or simple static graphics. Canonical scene storage
  does **not** own persistent local A/V link metadata; this workflow uses
  the explicit complete source track scope, not guessed links.
- Existing full original media pins and independently verified decoded source
  picture/sample windows. All source clips must use the source-local static
  unity-rate profile (no procedural/temporal effects, nonlocal controls,
  unsupported clock or linked source within the leaf).
- Exact picture and 48 kHz sample-aligned source extent, In and Out and all
  affected direct/indirect instance record and source window edges, with
  forward unity playback. For 30000/1001 fps this admits frame multiples of
  five for those shared absolute clock boundaries. Individual source
  microphone clips can still start/end on their own exact sample lattice.
- Same-rate/raster affected canonical parents without template definitions
  or instance overrides. Direct references within an ordinary embedded group
  are refused; publish that containing authored scene first. The tool does
  not guess a transform or inherited time map through an ordinary group.
- Unsupported affected live bindings, animated instance controls, transitions,
  saved ungroup/caption/transcript/other project-local identity anchors,
  locked affected usages, ID collisions, stale pins or stale whole-project
  plan hashes are refused atomically. No implicit conversion of local shared
  grade or tracker state is attempted.
- Record/master automation and global markers keep existing timeline clocks.
  The source sample/window guarantee is not a claim of equivalence for
  time-varying global processing. The first profile is a native scene-editor
  transaction, not unrestricted source graph editing or a new composition
  renderer.

The usual outer project history captures both the scene source and every
conformed live usage as one undo/redo operation. The pre-existing saved
source revision history remains unchanged.

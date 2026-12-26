# Exact persistent linked A/V edits

Dual-system sound and picture can now be linked by stable group ID. The
supported profile is one media picture clip (its original audio muted) and
one to sixteen separate audio-only clips on distinct tracks. Their durable
record owns frame-rate rational, source/timeline ticks and clip and asset
IDs; edits do not recreate the clips.

1. Align existing picture start, end and in-point to project frames; align
   sound starts, ends and in-points to 48 kHz samples. Use an exact integer
   frame rate or an exact NTSC ratio such as 30000/1001, not decimal 29.97.
2. Call link_av_clips {picture_clip_id, audio_clip_ids:[...]}.
3. inspect_av_links returns canonical ticks, projected sound sample
   coordinates and an optimistic revision. Picture and independently recorded
   sound may have different source offsets and sample-aligned lead/tail.
4. edit_linked_av {group_id,kind,delta_frames,dry_run:true} validates
   the entire candidate; use its returned revision as expect_revision
   on the real call. Negative deltas are allowed.

- move: shift starts and ends together, leave source in-points unchanged.
- trim_head: shift starts and source in-points, retain outer ends.
- trim_tail: move ends, retaining starts and source in-points.
- slip: shift source-in clocks only.
- roll: provide right_group_id; move a butt-cut with corresponding edges
  on every member track (right source-in moves with its start).
- ripple_tail: trim the group's tail and move all subsequent linked groups
  with the identical member-track scope. Reject partial scopes, interleaved
  sound edits, unlinked downstream material and affected markers. No implicit
  edits to unrelated tracks or captions.

Exact arithmetic uses an integer common clock, the LCM of the rational
picture rate numerator and 48,000. A 30000/1001 project uses 240,000 ticks/s:
a frame is 8,008 ticks, a sample 5. A frame-length sound move therefore
accumulates **ticks**, never repeatedly rounded samples. Only projection
into a clip's existing seconds fields rounds record and slip boundaries to nearest
sample (half-up). Sound head trims (including the right side of a roll)
advance source ticks by the actual projected record-sample delta: this
preserves retained PCM even after a fractional-frame move. Head trimming
moves clip-local keys and active fade phase; tail adjusting keeps active
fade-out phase. On sound, the actual audio mixer uses sample-snapped
placement and the exact origin-decoded source path (also in ranged mixes).

Every edit has a single undo snapshot, including the link state.
Unilateral legacy geometry/track/source/retime mutations are rejected by
ordinary project admission instead of quietly breaking the link.
unlink_av_clips returns clips to ordinary editing without moving them.
Locks, source handles, overlapping placements, stale revisions and malformed
project links fail closed. Same-track overlaps are not supported by the
coordinated edit planner. Reusable sequence bin behavior is separately
implemented, not implicitly linked inside this top-level profile.

**Limits.** Standard unity-speed, forward, picture-rate-matched media,
stored source handles and offline edits; no transition, time-remap, reverse,
clip split-audio handles or clip time-changing audio processing. Link creation
does not detect sync or measure source drift. Actual VFR frame association
continues to depend on the media conform engine. This is not yet a complete
sync-lock/track targeting or all-forms linked clip edit algebra, particularly
multicamera-managed tracks, arbitrary ripple,
live layer references and cross-project interchange. Original source
decode costs remain bounded by session resources. Sources with very late
in-points may require more decode work than seek-based editing.

Source-bearing link projects require schema 5 because older editors cannot
honor these persisted edit constraints. Ordinary projects remain byte/reader
compatible; schema-4 sequences and surround mixes stay schema 4.

Clip-only project_merge and import_clips cannot transfer linked group clocks
across revisions or projects. They refuse selected linked members (and
link metadata changes even when no clip JSON changed) rather than silently
producing an unlinked copy. Unrelated ordinary clip edits remain mergeable.
A strict sound-post AAF carries exact projected PCM edit units, not link
group ownership; reimport creates independent sound clips explicitly.

## Coordinated structural edits

split_linked_av {group_id,cut_frame} razors picture and every sound member
at one absolute picture frame. Each member must cover both sides after
sample/frame projection (including staggered sound), or nothing is cut.
Original IDs identify the left group and clips; the right group and its
clips get new stable IDs. Right source-in advances by the actual projected
record sample count, preserving cut-through PCM rather than rounding source
and timeline independently. The shared clip slicer rebases local keys
and active fade phases; supported frame-only appearance stays on both
sides. Reject temporal/externally shared appearance, time-varying sound
processors and unsupported cross-layer bindings when cut-through semantics
cannot be guaranteed.

duplicate_linked_av {group_id,delta_frames} copies the complete group to
a free range on the same member tracks, keeping source-in clocks, rate,
local keys and grade membership. New clips have independent IDs and no
ambiguous inherited user-assigned name; the original names stay intact.
delete_linked_av {group_id} atomically lifts the complete group (no ripple),
removes its group record and grade membership, and leaves unrelated clips
unchanged. Every structural operation shares dry_run and expect_revision
semantics, prechecks locks and source handles, and records one undo step.
The rendered fixture compares actual lossless picture ordinals and complete
PCM on either side of a fractional-rate razor, duplicate and delete, and
a separate gain/pan/fade fixture checks every output sample.

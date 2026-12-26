# Reusable editorial sequence sources

`publish_sequence_source` promotes a top-level embedded group to a source
in the project bin. Its original outer clip becomes the first instance.
`inspect_sequence_sources` lists sources, or returns one source’s revision,
local track/clip IDs, canvas and frame rate. Use those **canonical IDs** with
`edit_sequence_source`; the IDs visible under a particular instance belong
only to that instance.

`place_sequence_instance` accepts destination track, start, source_in,
duration and forward speed. Source time and the parent’s displayed interval
are independent: editing the source does not move an instance or silently
extend its trim. An instance can instead be placed on a track of another
source by specifying parent_sequence_id. Reference cycles, missing sources,
invalid durations and excessive depth/expanded node counts are errors.
The source must have enough material at first placement. A later edit can
shorten it; the part of an existing instance beyond the new source is then
transparent/silent, not a held or invented frame.

Source edits accept 1–128 allowlisted in-memory timeline commands in one
transaction, optionally guarded by expected_revision. Failed edits, stale
revisions, cyclic placements and changes that would alter a locked output
track are rejected without publishing a partially updated source or adding an
undo step. References are propagated through dependent sequences. Duplicate
and split instances retain their source reference but receive new per-instance
layer identities; `detach_sequence_instance` makes an independent snapshot
of the entire subtree. Parent transforms, source-in, length, rate and clip
sound envelopes are not overwritten by source edits.

The canonical bin stores actual clip data, not just names or IDs. Each
instance persists a materialized view for the existing compositor, cache and
stereo mixer, with IDs derived from its own stable ID and the canonical
child's ID (not its order). Layer parents, track mattes and supported effect
bindings are remapped together. Saving, loading (including history), preparing
pictures and checking nested audio verify the view against the source;
orphaned, cyclic or stale projections fail closed. A weak-reference
verification cache allows unchanged immutable views to skip rebuilding
expected content. Source-bearing saves require reader schema 4. Ordinary
embedded scenes without reusable sources don’t get new serialized source
fields or a higher minimum reader version.

**Current scope.** Same project canvas and frame rate; changing those is
refused while the bin contains sources. The supported source families are
media, solid, gradient, text, shape, adjustment, embedded groups and linked
sequence instances. The source shares the project's media pool. Per-clip
audio is supported; authored inner track inserts, cross-scope grade links,
trackers and caption bindings are not imported as source-owned state. Use
parent track/bus routing or print separately. Retiming limitations of the
embedded picture/audio engines still apply. Collection/interchange of a
live sequence bin into other applications is not claimed. Materialized views
cost storage proportional to their expanded contents; depth is capped at 12
and the per-project expanded node budget is 32,768.

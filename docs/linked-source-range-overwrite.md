# Reviewed overwrite across linked editorial cuts

The one-shot source patch commands keep a linked clip's outside sections.
`plan_linked_source_range_overwrite` and
`apply_linked_source_range_overwrite` extend this to several contiguous
complete dual-system picture/microphone shots without moving the timeline,
ripple editing, or changing any downstream cut.

Explicitly review the ordered existing groups and a source template:

```json
{
  "group_ids": ["avlink20", "avlink30", "avlink40"],
  "template_group_id": "avlink30",
  "record_in_frame": 103,
  "record_out_frame": 126,
  "picture": {"asset_id": "asset5", "source_in_frame": 54},
  "sound_by_track": {
    "track3": {"asset_id": "asset8", "source_in_sample": 101113},
    "track4": {"asset_id": "asset9", "source_in_sample": 101099}
  }
}
```

Select 2–64 existing linked groups in their actual picture order; the record
interval is half-open and crosses the first and last addressed shots. All
groups must have exactly corresponding picture and microphone tracks, no
picture gaps, and butt-joined actual microphone sample extents. Every new
microphone is keyed by its actual destination track ID, not by clip order.
The selected incumbent template contributes only reviewed static clip
appearance and audio controls to the replacement, including independent
microphone gain/pan. The replacement never borrows a unique existing clip
name or identity.

Preview returns the exact new group and each retained exterior group,
source ticks, removed group IDs and a plan SHA. Apply the same request with
`expected_plan_sha256`. The first shot's surviving left piece and last
shot's surviving right piece retain their own original group IDs, clip IDs,
source offsets and stacking positions; the newly inserted complete shot
receives separately checked unique IDs. Consumed groups are removed
together. Unselected tracks, markers and downstream cuts remain fixed,
and undo/redo operate on the entire reviewed transaction.

## Native source admission

Pin all originals of the addressed and replacement media with
`pin_original_media`. The bounded profile validates real matching-rate
progressive native CFR pictures and continuous native 48 kHz mono/stereo
uncompressed PCM, with sufficient source windows on both sides and a
consistent per-track channel count. No file is rewritten. At most 64 distinct
original/role inputs participate in a single request. Source bytes are checked
again immediately before applying the candidate.

Existing sample boundaries may carry at most one projected native sample
of difference from the closest picture frame after a fractional NTSC frame
edit. Their actual butt cuts must still agree track by track. We preserve
these residues on retained exterior boundaries and advance retained right
source-in by its *actual projected record sample delta*, rather than
snapping the prior source to a picture coordinate. The overwrite boundary
through the interior of a shot uses the requested exact picture frame.
This does not infer a J-cut/L-cut spanning several frames; review or adjust
such splits separately first.

Locked tracks in the affected scope, stale snapshots or media, unlinked
overlaps, changed recorder layouts, incomplete track mapping, ID collisions,
animated/shared/temporal clip controls or live external bindings are refused
rather than guessed. Downstream track/master processing remains unchanged;
the guarantee is exact source picture selection and PCM sample placement.

`cargo test -p kimo-core --test linked_source_range_overwrite` exercises
three contiguous 30000/1001 native camera shots, two separate microphones
and old cuts carrying opposite one-sample NTSC residues. The test checks
every edited/retained picture against independent native references and
every independent source PCM sample, retained exterior names/IDs, exact
right sample clocks, stale/lock/scope refusal, and undo/redo/reload.

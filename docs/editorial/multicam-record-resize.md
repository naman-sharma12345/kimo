# Resizing a reviewed multicamera edit

Use `plan_multicam_record_resize` then `apply_multicam_record_resize` (with the
returned `expected_plan_sha256`) on a group made by `apply_native_multicam_assembly`.
The change is one undo step. A plan or an unchanged interval does not add history.
This edits the engine timeline; it is not a ripple edit, slip or automatic sync.

```json
{
  "multicam_id": "multicam12",
  "record_in_frame": 8,
  "record_out_frame": 12,
  "head_segments": [],
  "tail_segments": []
}
```

Frame bounds are absolute, exclusive at the end, and must overlap the old
range. Trims need no new picture decisions. For an extension, fill each added
edge completely with ordered segments. For example, after the trim above,
extending to `[1,13)` might use head segments `[1,5): angle 0` and
`[5,8): angle 1` and tail `[12,13): angle 2`. Each segment is an object
with `angle`, `record_in_frame` and `record_out_frame`. Gaps, overlaps,
unavailable angles, cuts inside the common interval, or inferred assignments
are rejected. The active switches are not an edit-history archive: the caller
must supply the cuts on a later extension, even to previously used material.

The original camera inventory stays intact, including wholly off-reel takes.
An existing overlapping picture piece retains its ID; if its geometry is
unchanged, its clip object is reused. Adjacent same-angle extensions join the
existing boundary shot rather than introducing a fake cut. Only newly added
standalone pieces receive new IDs. Each mic keeps its ID, role, certificate and
fixed native phase. If `R(f)` is the nearest 48 kHz sample at the absolute
record frame `f`, its new source in is `old_native_in +
(R(new_in) - R(old_in)) * native_rate/48000`; duration uses separately rounded
absolute edges. Certified 96 kHz sources require the full native source window
plus 128 real samples on each side. No automatic gain, phase correction, padding
or nearest-camera substitution is performed.

Both plan and apply check immutable snapshots and recheck all pinned originals,
including inactive cameras. The operation refuses locked or externally bound
targets, unmanaged/legacy groups, changed recipes, insufficient handles, and
unsupported managed track/master processing. The first actual resize marks the
group as requiring schema 27, including after extending back. A verified
editorial merge will not silently choose between different record extents or
fixed sound recipes.

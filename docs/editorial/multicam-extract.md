# Sync-lock extract while multicamera reels remain editable

A real sequence can contain several managed multicamera reels, linked
picture and dialogue strips, ordinary picture/graphic/PCM clips, and protected
out-of-scope foreground tracks. Flattening the multicamera track before
removing a scene would lose editable angle inventories and their native
recorder source certificates. The reviewed root-timeline split extract can
now preserve those inventories in the **same** operation as the other sync
tracks.

Example at 30000/1001 fps:

```json
{
  "start_frame": 8,
  "end_frame": 13,
  "boundary_mode": "split",
  "marker_mode": "preserve",
  "track_ids": ["reel-a-track", "reel-b-track", "dialogue-picture", "boom", "radio", "graphic"],
  "managed_multicam_overlap_track_ids": ["dialogue-picture", "boom", "radio", "graphic", "locked-foreground"]
}
```

Preview with `plan_linked_range_extract`. A result with `admissible: false`
does not change the project. Review the exact ordinary and linked clips,
`managed_multicam_reels` (their surviving group/track IDs, record and native
source intervals, complete camera availability) and
`managed_multicam_final_overlaps`. Apply the identical arguments with the
returned `plan_sha256` as `expected_plan_sha256`. A changed extract publishes
one candidate and one undo step, not intermediate razors or moves.

The optional array explicitly enables this root-timeline live-reel profile;
omitting it retains all earlier behavior and legacy plan digest semantics.
The array is the **exact union of ordinary track IDs overlapping ANY retained
affected reel** after the entire selected extract has been laid out. It lists
intentional existing picture/sound layering, including an unselected locked
track if present; it is not authority to change those other tracks. Use an
empty array if there are no such overlaps. A final overlap with a different
managed reel always refuses, even if it was originally or is still selected.

- The half-open [In,Out) range disappears from every selected sync track;
  surviving material beyond Out moves earlier by precisely Out-In. Ordinary
  linked and static media/graphic edits follow the existing
  [cut-through extract profile](../linked-range-extract-split.md). A linked
  group crossing the cut requires all its member tracks and compatible
  interior picture/audio cuts, including valid staggered J/L edges.
- A managed reel completely inside the removed range loses its recipe and
  live strips, leaving its original track empty. One retained part keeps the
  original group/track IDs; two parts retain those IDs on the left and create
  a separate right group immediately adjacent in the original layer stack.
  Same-source complete picture objects retain IDs across the split; only
  duplicated crossing picture/recorder portions need new IDs. Each surviving
  group remains independently re-angle-able.
- Each retained camera's complete original authored availability translates
  with its own retained reel, even when entirely outside the surviving selected
  cuts. Its source anchor/duration and the actual selected frame origins do
  not change. The exact native 48/96 kHz recorder origins of a retained right
  piece advance only by the original removed source interval. An odd 96 kHz
  phase, the full source pin and filter support are preserved. No inferred
  resync, time-stretch, file replacement or flatten occurs.
- Extraction must remove an exact common picture/48 kHz sample multiple.
  At 30000/1001 fps, five frames remove 8,008 samples everywhere; two coincident
  rounded endpoints are insufficient. If a complete camera availability
  would translate before project zero, the operation refuses instead of
  discarding original handles. Locked selected tracks, unsupported live
  dependencies, managed mixer/master/surround processing, source identities,
  stale plans, final managed collisions, unreviewed ordinary overlaps, or
  invalid generated IDs also refuse without partial mutation.
- Only the reviewed native WAVE multicam profile is admitted. Source media,
  unaffected project content and unselected track clip objects remain
  unchanged. Global marker behavior is explicit preserve/ripple and ordinary
  track/master automation remains timeline-anchored as in the existing
  extract contract. This profile does not silently conform shared nested
  sources, temporal processing, legacy multicam or arbitrary mixed-rate media.

## Native evidence

With FFmpeg/ffprobe, numpy, Pillow and the OpenEXR Python SDK:

```sh
python tools/validation/native_multicam_extract_stock.py \
  /path/to/kimo-mcp /path/to/cc0-originals /new/output-dir --preview
```

The driver verifies the complete picture from separately authored flat edits
using the [exact CC0 originals](../reference/STOCK_FOOTAGE_SOURCES.md), and all
mixed F32/PCM16 using independently written 48/96 kHz BWF and linked stereo
technical PCM. It cuts across one live reel, shifts a downstream reel into
space vacated by the first, and simultaneously cuts both independently
timed microphones, a second picture layer and a graphic. The protected
foreground and slate remain untouched. It reopens the result and re-angles
a retained camera using the translated full original availability. No artist
music, actual multicamera synchronized shoot or competitor benchmark is
claimed. The silent display preview and PNG are review evidence; verified
pixels are before display transfer and encoding.

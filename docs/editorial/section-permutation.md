# Reviewed exact section permutation, without flattening multicamera

Re-cut a sequence by swapping complete scenes while their independently
recorded dialogue, native picture angles, graphic layers and scene notes
remain independently editable. The legacy `reorder_timeline_sections` still
supports its existing unlinked workflow. This separate exact reviewed profile
works on an explicitly selected root sync scope, including supported native
managed multicamera reels and linked picture/microphone groups.

```json
{
  "ranges": [[0,10],[20,25],[10,20],[25,30]],
  "track_ids": ["reel-a-track","reel-b-track","linked-picture","J","L","graphic"],
  "marker_mode": "permute",
  "managed_multicam_overlap_track_ids": ["linked-picture","J","L","graphic","protected-foreground"]
}
```

Use `plan_sync_section_permutation`. Review its complete half-open original
frame ranges and their output positions, exact record-sample translations,
original media clip pieces and their source frames/samples, new linked group
IDs, actual retained managed recipe spans, full camera availability and
native recorder source windows, markers and final overlap inventory.
`admissible: false` means nothing has changed. Apply the identical arguments
with the returned `plan_sha256` as `expected_plan_sha256` through
`apply_sync_section_permutation`. The changed candidate creates one undo
entry; no intermediate razors, moves, flatten, conform guesses or temporary
overlapping layouts enter project history.

The requested ranges are a complete partition of the **original** program in
desired output order; no gaps, duplication, overlap, omitted material or
duration change. Source-adjacent ranges with equal translation are coalesced
before splitting. At 30000/1001 fps the example keeps the leader and tail
fixed, moves [20,25) by −10 frames / −16,016 record samples, and [10,20) by
+5 frames / +8,008 samples. Every displacement must land on the common exact
frame/48 kHz sample lattice, not merely end at the same duration.

- The selected managed native 48/96 kHz reel's first surviving source-order
  piece retains existing group/track and original source IDs. Other pieces
  receive separately editable adjacent managed tracks. Every original camera's
  **entire** authored availability translates with each piece, even when
  unselected there; its original source anchor and duration remain intact.
  Native recorder source-in advances only to the exact original retained
  source sample, then output translation does not change source phase. Images
  keep original selected source ordinals.
- Linked picture and separate native 48 kHz sound groups have corresponding
  pieces in every moved section. Genuine staggered J/L outer edges survive
  if each section receives complete linked membership; an orphan sound-only
  or picture-only section refuses. Ordinary original-only matching-rate CFR
  picture, separate 48 kHz PCM and static graphic clips use the same exact
  intersection mapping. Unselected track order, contents and live clip
  identities remain unchanged.
- Explicit `marker_mode: "preserve"` leaves existing markers fixed;
  `"permute"` maps frame-aligned point and contained duration markers within
  each coalesced section. A duration marker crossing a discontinuity is
  refused rather than arbitrarily split. Review markers beyond program end
  independently; they stay fixed.
- `managed_multicam_overlap_track_ids` is the exact union of ordinary track
  IDs overlapping **any** affected managed reel in the final layout. The
  ordinary tracks may include intentionally layered locked foreground
  material, but their listing does not authorize moving them. A managed
  owner intersecting permuted material must be explicitly selected; final
  collisions between managed groups refuse.

This first exact profile refuses unsupported media/processing and unreviewed
bindings, non-native/legacy managed recipes, nonintegral displacements, negative
translated retained camera availability, missing pins, stale plans, locked
affected tracks, orphan linked members, invalid program duration and unsafe
marker scope. Shared nested sources and arbitrary temporal/retime processing
are not inferred. The combined source proof captures actual private
byte-identical snapshots plus decoded original frame/PCM extents and rechecks
their live identities before publication.

## Reproduce licensed native proof

With NumPy, Pillow, OpenEXR Python SDK and FFmpeg/ffprobe installed:

```sh
python tools/validation/native_section_permutation_stock.py \
  /path/to/kimo-mcp /path/to/cc0-originals /new/output-dir --preview
```

The proof uses the documented [CC0 source originals](../reference/STOCK_FOOTAGE_SOURCES.md)
with controlled ordinal excerpts, original nonmusical technical PCM and
a separately authored flat source edit for each state. The full original
and permuted 30-frame native F32 pictures and every record PCM sample are
compared to independent mappings, including an actual 96 kHz FIR reference,
linked staggered dialogue, two live managed reels and protected slate/overlay.
Undo, redo, disk reload and a later re-angle on a moved piece are also checked.
The optional silent video and contact sheet explain the actual native edit;
they are not competitor benchmarks, nor a claim of physical multi-camera sync.

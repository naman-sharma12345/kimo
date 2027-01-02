# Insert a copy of an approved live scene, without flattening

The start/end of an already approved scene may contain more than a single
picture clip: native multicamera reels, fixed 48/96 kHz source recorders,
linked J/L sound, superimposed picture, editorial notes and layered graphics.
A single-track insertion or flatten/paste loses the coordinated source clocks
and editable angle inventory. A reviewed immutable-donor insertion copies
these together and ripples the selected original program in one transaction.

```json
{
  "source_in_frame": 20,
  "source_out_frame": 25,
  "destination_record_frame": 15,
  "sync_track_ids": ["endpoint", "reel-a", "reel-b", "picture", "boom", "radio", "graphic"],
  "marker_mode": "ripple_copy",
  "managed_multicam_overlap_track_ids": ["picture", "boom", "radio", "graphic", "locked-foreground", "locked-sound"]
}
```

Preview with `plan_live_scene_insert`. Review the **original** half-open donor,
destination, exact record-sample translations, original retained clip/group
pieces, distinct copied owners, original/copy camera and native recorder
source ranges, final ordinary overlaps and marker map. The original donor
always means the pre-edit sequence, even when the insertion lies inside its
source range or the original donor is later shifted by the ripple. Apply the
same arguments with the preview's `plan_sha256` as `expected_plan_sha256`
through `apply_live_scene_insert`. One candidate and one undo; no intermediate
edits or temporary collisions.

For 30000/1001 fps, the example creates five new record frames at [15,20),
shifts existing selected material at and after frame 15 forward by exactly
8,008 record samples and copies original [20,25) earlier by exactly 8,008
record samples. Existing original prefix/suffix material remains present.
Both moves must lie on the exact common frame/48 kHz sample lattice, with
both absolute rounded native audio boundaries agreeing. Program duration
must increase by exactly the full donor length; include required endpoint
material in the selected sync scope.

- Native managed reels crossing the insertion are split into independent
  editable original pieces; a later original reel moves on the same source
  clocks. Each donor reel intersection is a **distinct new** live managed
  recipe with new group, track, hidden angle and generated clip IDs, even
  if the complete reel is copied. New tracks are adjacent to their original
  owner family, preserving layer stack relative to other tracks. Whole
  original selected source windows retain their IDs. Each retained/copied
  piece preserves the entire original camera availability translated by its
  own record displacement, and its exact original 48/96 kHz source recorder
  phase and real filter support. Re-angle the inserted copy independently;
  neither the source nor its other occurrence changes.
- Ordinary native-rate static original picture, separate 48 kHz PCM and
  static graphics follow the same immutable donor and live original geometry.
  For persistent linked groups each picture/recorder must supply a
  corresponding member at every cut and donor intersection. A J/L stagger
  remains valid when its member scope is complete; orphan pieces refuse.
- Unselected tracks remain on their own original record clocks, including
  locked sound and foreground, with original track and live clip objects
  unchanged. The explicit overlap array is the exact union of ordinary
  tracks overlapping the affected original and copied managed reels in the
  **final** arrangement, not authorization to edit these tracks. Another
  unselected managed reel in the touched donor or ripple range refuses.
- Marker mode `preserve` leaves original markers alone. `ripple_copy` moves
  original downstream markers and creates distinct copies of point or duration
  markers contained in the pre-edit donor. Duration markers straddling a
  donor/insertion discontinuity refuse instead of guessing their semantics.
- This strict root-timeline profile refuses unsupported dynamic processing,
  non-native managed recipes, missing or changed original pins, partial sync
  scope, locks, live links, negative translated camera availability, final
  managed collisions and stale plans. It never infers automatic sync, source
  replacement, time stretching, cross-project transfer or nested-source edits.
  All checked media originals share one private byte-bound proof before apply.

## Reproduce actual native stock and PCM evidence

With NumPy, Pillow, OpenEXR SDK and FFmpeg/ffprobe available:

```sh
python tools/validation/native_live_scene_insert_stock.py \
  /path/to/kimo-mcp /path/to/cc0-originals /new/output-dir --preview
```

The proof uses independently documented [CC0 stock](../reference/STOCK_FOOTAGE_SOURCES.md),
two controlled live reels and independent technical mono PCM24 BWF at
48/96 kHz and stereo PCM16. It inserts across the first reel and copies
a whole second reel from the immutable original donor. Every native FLOAT32
picture is compared against an independent ordinary flat source edit; every
audio sample is compared to the independent original source words and
257-tap recorder reference before exact concatenation of source intervals.
A locked ordinary PCM bed is mixed on its unchanged record clock, and an
unchanged locked overlay visually verifies scope. Undo, redo, disk reopen,
reject-before-apply guards, original source hashes, distinct donor IDs and
a later re-angle of the inserted copy are checked. The silent preview is
display-only and does not claim synchronized stock capture or competitor
parity.

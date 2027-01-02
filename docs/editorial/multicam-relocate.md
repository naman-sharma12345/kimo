# Move a managed multicamera reel without slipping its sources

`plan_multicam_relocate` takes an existing multicam ID, an **absolute destination
record-in frame**, and the exact list of ordinary tracks whose picture or sound
the reel is allowed to overlap at the destination. Use an empty list for an empty
destination. Example at 30000/1001 fps:

```json
{
  "multicam_id": "multicam28",
  "destination_record_in_frame": 12,
  "allowed_overlap_track_ids": ["track11", "track25"]
}
```

Read the returned old/new picture and record-sample intervals, camera availability,
per-segment source frame, fixed native recorder intervals and per-clip overlap
inventory. To commit, call `apply_multicam_relocate` with the **same request** and
its returned `expected_plan_sha256` (the value of `plan_sha256`). A changed move
is one undo step; a reviewed move to the current start creates no history entry.

For a reel starting on frame 7, moving to frame 12 shifts it and its entire
camera availability by five frames and its two fixed recorders by exactly
8,008 samples on a 48 kHz mix timeline. The original selected source frames,
including those used by a later re-angle, do not advance. Neither the 48 kHz
nor the 96 kHz source in/out advances; an odd 96 kHz origin remains odd.
Sources, IDs, sound phase, clip settings, relative switch positions, other
reels, ordinary clips, track order and mixing order stay put. No ripple, media
copy, overwrite, stretch, automatic sync or interchange support is implied.

**Why some one-frame moves refuse:** at 30000/1001 a frame spans 1,601.6 mix
samples. A translation must preserve both whole-frame position and the exact
48 kHz sample phase everywhere, not just happen to round to the same duration
at the two ends. Five-frame increments satisfy both clocks here. At 24000/1001
one frame is exactly 2,002 mix samples. A destination cannot overlap another
managed reel even if its track is listed, and its *retained* camera availability
must also stay within valid project time.

Only certified, pinned, static managed sessions with native 48/96 kHz WAVE
fixed sound are admitted. Locked managed tracks, unsupported bindings and
managed mixer/master processing, mismatched overlap lists, stale plans and
changed original bytes all refuse rather than silently rewriting unrelated
material. Locked ordinary tracks may still appear in the reviewed overlaps;
authorization acknowledges their **existing** mix/draw ordering, not permission
to edit their contents. A verified editorial merge does not silently merge a
changed fixed sound recipe. Review relocation on the intended project instead.

## Reproduce the bounded stock proof

With FFmpeg/ffprobe, numpy, Pillow and the official OpenEXR Python SDK available:

```sh
python tools/validation/native_multicam_relocate_stock.py \
  /path/to/kimo-mcp /path/to/cc0-originals /new/output-directory --preview
```

See [stock provenance](../reference/STOCK_FOOTAGE_SOURCES.md) for the exact
silent CC0 source originals. The proof takes controlled excerpts, not a claim
that two separate stock shots were a synchronized shoot. It writes its own
four nonmusical PCM24 BWF inputs. It checks all 21 frames of each managed
state against separate ordinary flat edits; complete PCM16 exports and
FLOAT32 mix buffers against original words and a 257-tap reference filter;
actual unchanged unrelated track/clip data; all camera availability and
unchanged source windows; stale, collision, off-phase and same-size, same-mtime hidden-camera/recorder
source protection; later re-angle, undo/redo, disk reopen and reverse move.
The comparison PNG and optional silent slowed MP4 are display previews;
the acceptance criteria use the full-scene-linear FLOAT32 pixels and PCM
before display/encoding. Passing this fixture is not a general NLE parity claim.

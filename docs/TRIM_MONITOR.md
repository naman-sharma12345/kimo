# Source trim and slip monitor

The engine now exposes a four-picture, read-only source monitor under the
`timeline` tool group:

```json
{"clip_id":"c7","slip_frames":2,"path":"trim-preview.png","tile_px":192}
```

Call `trim_monitor` with a top-level clip ID. The optional signed
`slip_frames` shifts the selected source interval by whole *project* frames,
not nominal source-frame indices. No edit is applied, no undo step is added.
Omit `path` to request metadata alone. The optional four-up PNG is a
letterboxed raw original-picture contact sheet with display aspect ratio and input rotation in this left-to-right order:

1. Previous abutting clip's last project-frame sample.
2. Selected clip's first sample.
3. Selected clip's last project-frame sample (exclusive out minus one tick).
4. Next abutting clip's first sample.

Each available panel includes the original asset ID, zero-based decoded frame
ordinal, best-effort PTS and exclusive interval end in integer media ticks,
the rational time base, and requested source seconds. The monitor indexes
decoded pictures in presentation order (including reordered B-frames).
For VFR it selects the native picture whose interval holds at the requested
source time, **not** a nearest nominal-fps frame. It never uses editing proxies.
The optional contact sheet decodes the same selected ordinals from originals;
gray panels correspond to explicitly unavailable references.

The original and hypothetical intervals report visual-source handle seconds,
whole project-frame extensions, whole unused source-picture intervals, and the
exclusive picture extent. An out-of-bounds proposed slip returns
`within_picture_extent:false` without clamping or modifying the clip.
Gaps/track edges, ambiguous overlaps and unsupported neighbors get distinct
statuses. Track locks, transitions and split audio remain separate constraints.
**Picture bounds are not legal edit validation.** For example, the monitor can
show the requested pictures of a clip with J/L audio, but the source might not
have enough audio handle; it does not certify that slip.

Scope: frame-aligned top-level timed media, constant normal 1x forward playback,
zero-origin video/container timestamps, strictly increasing native PTS and a
known last-frame end. Extremes exceeding 1/1024 tick of conservative floating-point conversion uncertainty are rejected. Unsupported clocks (incl. reverse, freeze and retimes)
fail explicitly or mark neighboring panels unavailable. Source scan is
bounded (216,000 pictures, 32 MiB ffprobe output, 90 s total monitor deadline
before PNG encoding); long/unsupported sources need an indexed cache in a
future milestone. Thumbnails are unmanaged source previews, not a display-
managed HDR reference monitor or a prediction of exact composited export
pixels. The engine's fps conform, grading, masks, motion and audio may differ;
use `preview_stream media_mode=originals` for original-media composition review.

Test: `cargo test --locked -p kimo-core --test trim_monitor` (FFmpeg/ffprobe
required). The test creates a reordered VFR fixture with a missing 0.5 s frame,
checks four native-picture references including an interval spanning that gap,
compares every PNG panel against the independently decoded source, exercises
positive and impossible slip offsets, and verifies no project/undo mutation.

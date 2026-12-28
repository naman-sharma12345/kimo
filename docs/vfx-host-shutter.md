# Exact whole-host shutter for short scene-linear shot interchange

`export_scene_linear_exr_sequence` optionally accepts `host_shutter`:

```json
{
  "dest_dir": "/absolute/new-output-directory",
  "start_frame": 2,
  "frame_count": 3,
  "alpha_mode": "associated",
  "host_shutter": {
    "output_rate": {"num": 24, "den": 1},
    "open_cells": 0,
    "length_cells": 2,
    "curve": "box"
  }
}
```

Use a current managed scene-linear project with `auto_motion_blur=0` and an
exact **authoring** rate 2..8 times the requested output rate. Example 96→24,
or existing admitted exact NTSC ratios. In the opt-in mode, `start_frame`
and `frame_count` are **output-grid** ordinals. The shutter covers integer
native cells wholly inside each output interval. Angle is
360 × length_cells / grid ratio. Box and triangle are supported, normalized
at actual cell midpoints. The native compositor re-renders each complete
timed source/graph/transform/matte independently. It sums already-associated
linear RGBA in deterministic f64 order, then stores FLOAT32. Unlike graph
exposure and ordinary transform blur, the matte and source can both change
at every sample. No motion vectors or invented source in-between pictures.

Initial strict profile:
- Audited flat solid/gradient/shape clips, simple finite linear/hold transform
  and opacity keys, normal blend; one graph using named effect-free input
  and scalar `mask_apply` alpha/red. Explicit hidden named inputs, complete
  local scopes. All clips cover the entire requested shot interval, no cut.
- Same-canvas exact native-rate **PNG RGB48 MOV** (opaque full-range RGB,
  progressive, square pixel, no orientation). Each clip needs explicit
  `set_clip_input_color(gamut=0,transfer=0)` (caller declares linear Rec709)
  and `pin_original_media`. Missing primaries/transfer metadata does not
  become a measured claim; contradictory tags are refused. Zero native
  source origin, ordinary speed1, no fit other than same-canvas contain.
- Verify a private pin-checked immutable original copy, one actual video
  stream, exact rational declared duration/count and every actual decoded
  PTS/duration/ordinal/framehash. Raw movie copy and spool use safe fixed
  MOV demuxer/no external data references, no project-rate FPS filter or
  seek shortcut. Every actual selected RGB48 sample is independently
  hash-checked again before entering one-frame strict native cache. Per
  clip the admitted source ordinal is checked against the actual renderer
  local clock and exact cache coverage; no clamp/proxy substitution.
- Max 64 picture clips, 16 media clips, 16 sources, 4096 host evaluations,
  32768 sample/media bindings, native grid ordinals under 1,000,000.
  Each source has at most 4096 actual native frames and 256 MiB raw spool;
  combined staged media/spools at most 8 GiB. This is explicitly a **short
  registered high-rate shot profile**, not arbitrary full-length video
  or general optical-flow shutter. Existing canvas/resource/output limits
  remain, one host sample at a time. Source staging is streamed/bounded,
  private source spools destroyed before final publication.
- Unknown effects/props, temporal history, existing shutter, nested or
  dynamic sources, 3D camera/geometry, cut transitions, retimes,
  nonregistered/unsupported media and external render dependencies are
  rejected. Ordinary 24fps footage cannot magically become 96fps footage.
  Display finishing and OCIO/HLG reference master state are not admitted.
- This opt-in sequence has separate output-clock attributes and manifest
  version; actual sample rational instants/weights/source ordinals/hash and
  scoped original project SHA are recorded. No original files/project/undo
  changes. No partial destination or source spools shipped. Caller requests
  associated or straight alpha explicitly; conversion only after averaging.
  Existing no-host-shutter EXR export remains the same project-clock v1.

## Gate

Tests: `render::host_shutter::tests` native core cases for associated light,
clock rejection and changing owner/matte procedural host renders;
`tests/host_shutter_sequence.rs` public MCP path imports actual synthetic
12-picture RGB16 MOV + independent varying matte, outputs three exact
24fps EXRs from nonzero project placement, compares every actual decoded
pixel to independent visible arithmetic, examines native ordinal witnesses
and stale source rejection/atomic cleanup. Synthetic technical footage,
not a stock-film or production appearance demonstration.

Source feasibility independently checked with 12 real RGB16 PNG-in-MOV
pictures: measured duration_ts12 time_base1/96, decoded PTS0..11 each
duration1, SAR1:1, progressive RGB full range, decoded RGB code hashes
match the authored RGB16 fixture. Native public-tool/shutter regression
needs the matching final native build and serialized QA gate.

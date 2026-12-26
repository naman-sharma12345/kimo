# Native picture scene detection

Call detect_source_scenes on an imported original timed media asset. It
analyzes native decoded pictures in presentation order, not timeline-rendered
or nominal-rate resampled frames. Example:

    {"asset_id":"asset1","first_ordinal":0,"out_ordinal":600,
     "analysis_side":80,"translation_radius":6,"sensitivity":0.5,
     "return_scores":true}

The range is half-open, zero-based native picture ordinals. Omit the range to
analyze the complete source if it fits the bounds. Variable presentation
intervals and long held frames retain their actual decoded timestamps. Every
event has the actual native picture ordinal, presentation tick and rational
time base, plus a relative-seconds aid. Source and timeline are not changed.

Evidence:
- **hard_cut**: an abrupt compensated color/edge difference that stands out
  against nearby native-frame changes. The preceding/first new frame are
  identified. A global histogram need not change: spatially rearranged
  same-palette pictures can still cut.
- **flash**: short exposure-like excursion (appearance changes but structure
  remains, or a near-uniform extreme exposure) with actual return to the
  preceding spatial picture. A brief unrelated bright shot is not sufficient.
  The interval ends at the first returned frame.
- **dissolve**, **fade_in**, **fade_out**, **dip_to_black**: several adjacent
  pictures actually fit a smoothly increasing convex RGB endpoint blend,
  including separate two-sided verification for a no-hold black dip. They
  report first changed picture and first endpoint picture (exclusive); dips
  also report the darkest picture. Motion alone and luma drift do not
  establish a dissolve.

Coarse-to-fine integer translation is estimated on a fixed central support.
It compensates coherent thumbnail-scale pan motion and reports the actual
raw/compensated difference, chosen displacement and color/edge evidence.
Histogram difference is supplementary, not an accuracy claim. Threshold is
a difference score, not a probability. Native frame evidence is advisory;
do not turn a VFR native ordinal directly into a project-frame edit. For a
frame-grid edit-ready asset, consider conform_source_media first.

Resource scope: max 216,000 indexed pictures, 20,000 consecutive analyzed
pictures and 4,096 candidates per call, bounded decoded byte budget, 32–96px
analysis side, translation radius 0–12 thumbnail pixels, ≤12-frame
exposure-return search and ≤120-edge gradual-run search plus configurable
seconds bounds. The full thumbnails stream two at a time, with compact
box-averaged feature pictures retained for bounded temporal comparisons.
Use overlapping ordinal ranges for long reels; events near a selected
range edge lack context outside it. Source stamps are checked before accepting
evidence. Unknown/reordered timestamps, ambiguous video streams, interlaced
pictures, variable raster or decoding failure are rejected rather than guessed.

This is a deterministic, inspectable detector, not general semantic or AI
shot recognition. Rotation, parallax, occlusion, whip pans beyond the search
range, very subtle match cuts, moving crossfades and extremely rapid
montages can be ambiguous or missed. RGB code-value thumbnails are taken
in encoded orientation, not a mastered HDR display transform. Inspect real
frames before applying edits. No claim of benchmark or vendor superiority
without a separately measured, appropriate footage corpus.

## Non-destructive scene edit detection: plan and apply

For one **direct picture occurrence** on an unlocked track, call
`plan_source_scene_razor {clip_id, analysis_side?, translation_radius?,
sensitivity?, threshold?, max_flash_s?, max_gradual_s?}`. This is a read-only
operation. It scans the native pictures in that occurrence and bounded surrounding
context, maps only hard-cut evidence strictly inside the used source interval
to the exact record frame lattice, and returns source ordinals, integer PTS,
record frame numbers and a SHA-256 `plan_id`. Flash, fade and dissolve events
remain advisory, not automatic razor points. Review the candidate evidence.

Call `apply_source_scene_razor {clip_id, plan_id, ...same analyzer options,
source_ordinals?}` to apply the reviewed plan. Source ordinals are the original
decoded-picture ordinals, not the project's frame numbers. With no selection,
every hard cut must be eligible; an explicit list may select a subset. Application
rescans and verifies the original bytes with full SHA-256, the occurrence, asset
metadata, track, rate and parameters. Stale plans, ineligible/duplicate selections
and source changes fail before publication. All pieces are published together,
in the original clip's paint position, with exact record/source spans, stable
original ID and optional name on the first piece, fresh IDs on later pieces,
unchanged role/tags and one undo. Other occurrences and original media are untouched.

**Strict scope:** ordinary 1x picture, normal time mode, exact standard project
rate, zero common source/container seek origin, canonical project endpoints and
an actual source-in picture. VFR is supported when every native presentation
timestamp inside the occurrence is an exact project-grid tick (missing ticks
are allowed). Native cuts that cannot be represented by FFmpeg's microsecond
input-seek clock are shown but ineligible rather than rounded. In particular,
some exact 24 and NTSC boundaries are fractional-microsecond and cannot be
razored by this subset; same-rate CFR conform alone does not remove that
seek limit. Use a microsecond-compatible project/source rate where the editorial
workflow permits, rather than pretending an arbitrary 24fps split is exact. Source out must
lie within proven native extent. Off-grid VFR, reverse/freeze/retime/interpolation,
animated or effect-bearing targets, track/clip references, overlapping transitions,
active proxies, linked/multicam targets, dynamic script or unsupported project
evaluation and embedded live/processed audio are rejected, not silently
flattened. Use an original-backed, plain picture-only occurrence or explicitly
muted embedded audio, or create a verified CFR conform and separate sample-accurate
sound edit first. This does not change or infer a sound edit.

The regression generates actual encoded H.264 VFR with B-frames and missing
pictures immediately preceding both hard cuts, a return flash and a crossfade.
It compares every one of 54 actual rendered float frame buffers before and
after the razor, plus a second untouched occurrence. A real PCM-containing
MOV tests explicit audio mute, and the independent fractional-microsecond,
off-grid, stale identity and dependency cases fail closed. This is evidence
for the supported editing subset, not a general promise of arbitrary retime
or effect-preserving scene splitting.

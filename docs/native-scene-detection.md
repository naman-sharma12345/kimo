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

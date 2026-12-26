# Apply a reviewed planar fit to a shot

A robust homography fit is a geometric measurement, not verified ground truth.
Before this workflow, agents could obtain fitted quads from the diagnostic
tools but had to shuttle every corner back via manual pin calls. Now the fit
can be baked as eight ordinary editable planar-pin curves in one undo step.

1. Import an ordinary media plate; use a frame-aligned timeline start.
   Keep it canvas-aligned (identity layer transform). Contain/cover/stretch
   are included in the decoded canvas. Geometry-changing effects, flow blur, masking,
   transitions, parenting, pinning, reframe, posterize, and speed ramp/remap
   are deliberately unsupported at application. Track the raw plate or bake
   those changes into a new media plate. Constant positive speed and an
   in-point are supported.
2. Call `track_features` with the source clip ID, ROI, and inclusive
   clip-local start/end frame ordinals. The default `bind_for_apply:true`
   captures a full uncached SHA-256 plus source clip/decode state; disable
   it for diagnostic-only work if a full-file pass is costly. File sequences
   or inaccessible files cannot be applied. File changes, project size/FPS,
   source timing/clip/decode edits or stale media hashes require re-tracking.
   This detects same-size/same-mtime changed bytes. Bound tracking, ECC and re-decoding diagnostics start with an empty decode cache so measured pixels match the verified bytes; it does not lock a source
   against concurrent editing during analysis.
3. Call `fit_track_homography` (or refine with `ecc_refine_track`) and
   inspect the actual plate/fitted features. Repeating or occluded texture
   may produce a shared wrong fit with low residuals. Neither a residual
   nor correlation certifies physical identity.
4. Add a separate canvas-aligned target clip. Its full half-open frame span
   must fit within the measured range. Put desired artwork layout/transforms
   inside a precomp, not on the pinned outer layer.
5. Rehearse:
   ```json
   {"fit_id":"fit1","target_clip_id":"clip5","dry_run":true,
    "min_heldout":2,"max_heldout_p95_px":3,"include_rows":true}
   ```
   Review `ready`, exact half-open timeline/source/fit-relative frame ranges,
   the real held-out pixel disagreement, and any failed ranges. By default
   every selected frame must have finite held-out measurements; carried
   frames fail. `allow_carried:true` is explicit and still requires finite
   held-out evidence. Projective poles, folded/flipped/degenerate quads,
   extreme offscreen positions and fold-over during between-key interpolation
   fail. No keys or history change on rehearsal. Default compact response
   includes exact failing ranges and up to twenty failing rows;
   `include_rows:true` returns every selected row.
6. Apply the same request with `dry_run:false` and `expect_revision` set to
   the rehearsal's current revision. Stale revision, source binding or
   unsupported geometry fails without modifying the project. If replacing
   an ordinary prior pin, explicitly set `replace_existing:true` in both
   calls. Mesh/static corner pins, occluder tracking and live geometry links
   must be removed independently; no hidden motion system is destroyed.
   A hidden target track is disclosed, and a locked track rejects application.
   Use `get_curve` on `pin0x` … `pin3y` to inspect the eight native linear
   curves. Key i is at exact target clip-local i/project_fps, the source frame
   is selected using timeline frame ordinals, and no unmeasured target frame
   is extrapolated. The last measured frame's value holds through the final
   frame interval; between-frame shutter samples use the validated linear
   corner interpolation. Saved projects retain curves, not the transient
   fit registry. Undo restores the previous project in one step.

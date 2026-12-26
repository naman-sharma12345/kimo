# Persist a calibrated camera lens

A solve_camera result (poses, points and calibration parameters) has always
been session-local. A legacy effect with strings.solve_id points into that
registry; rendering after a process restart may fail, even though the effect
itself was saved. A focal value of zero also has legacy latest-solve behavior.

Use the following explicit path to persist a **lens**, without making the
entire pose/point-cloud solve or 3D camera calibration durable:

1. Isolate the original decoded plate on an unlocked, visible track. Use the
   native aspect for the project, with no geometric effects, retiming, live
   links or scripts, reframe/masks, or parent motion. Only accessible regular
   local media files can be bound. Call solve_camera (default
   bind_for_lens:true); review its measurements, lens and
   lens_source_binding.status. The latter must be bound. Bound solves
   discard the existing decode cache and hash source bytes before and
   after analysis; diagnostic-only callers can opt out.
2. Rehearse attach_camera_lens with explicit solve_id and that same
   clip_id. It checks the source file SHA-256 and serialized clip, asset,
   geometry and decode state (the source must still be the original raw plate).
   It returns a revision and fitted lens, principal-point offset and actual
   registered/sample counts. Rehearsal does not create history.
3. Apply attach_camera_lens again with dry_run:false and the returned
   expect_revision. Any stale project revision, changed source bytes (even
   if file length and modified time stayed constant), wrong plate, locked
   track, or unsupported geometry rejects the edit. There is no implicit
   latest solve or silent replacement of an existing effect. One successful
   edit adds an undoable lens_undistort effect.
4. Save and reopen. This effect contains editable focal_px in calibration
   pixels, normalized cx/cy, radial k1/k2, tangential p1/p2, and
   the fixed calibration_width/height. It has no session solve_id;
   the source SHA-256 at attachment is retained as provenance. Full
   resolution and proportionate resized renders use focal scaled by the
   output/reference height ratio. A different aspect, incomplete or animated
   reference dimensions, or missing focal causes an error rather than a guessed
   optical mapping. Both grid dimensions omitted (or both static zero) retain
   the existing explicit/session lens behavior. A project carrying the new
   reference-grid semantics needs schema 3; ordinary v2 projects remain v2.
5. Regenerate maps with export_st_map {clip_id,effect_id,path,direction},
   optional same-aspect width/height. The saved calibration path rejects
   explicit coefficients or a session ID in the same request. It also rejects
   animation, expression and live-link parameters since a single static map
   cannot represent them. Either direction is a 16-bit RGB PNG (Nuke S/T
   conventions; out-of-domain coordinates clamped and counted). The source
   hash is historical provenance, not a new measurement of a later edit.

This is a fixed-lens model over the plate, not a lens breathing/zoom solver,
a rolling-shutter model, or a certificate of physical calibration. Solver
residuals are observations to review; constant lens is an assumption.
If source media, fit/crop, or zoom changes after attachment, recalibrate.
A bound hash comparison is not a lock against concurrent file replacement,
and the snapshot does not hash every pixel on every render.

Project camera transforms still assume a centered principal point. The
off-axis mapping is preserved in these lens effects and ST maps, but this
does not make apply_camera_solve reproduce off-axis 3D projection. Full
pose/point-cloud persistence and automatic legacy session-effect migration
are not implemented by this feature. Existing strings.solve_id routes
remain available for backward compatibility.

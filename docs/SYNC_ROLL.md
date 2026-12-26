# Rolling a cut across picture and sound

Use `roll_synced_cut` when two shots butt together and separately edited production audio must cut at the same frame. For example, to hold the outgoing shot and dialogue for three frames longer:

```json
{"track_ids":["picture","dialogue"],"cut_frame":360,"delta_frames":3,"dry_run":true}
```

Use actual track IDs. The preview lists the outgoing/incoming clip pair on each track, their new durations, and the original project revision. Apply the same request without `dry_run`, with `expect_revision` set to that revision. If the project changed, preview again. Negative deltas roll earlier. A zero delta only validates; preview and zero-delta calls don't consume undo.

The operation keeps the outer ends of each pair fixed: it changes the outgoing duration, moves the incoming head and its local animation clock, and adjusts the incoming source in-point by the relevant playback speed. Sequence frames use the project's own rate, including fractional rates. Selected tracks move together or none move; unselected tracks and timeline markers don't ripple. A successful edit takes one undo step. Track selection is explicit per operation, not a persistent link between clips.

**Boundaries:** Each selected track must have exactly one outgoing and one incoming clip meeting at the original frame. No third clip may overlap the swept cut. Both resulting clips must retain at least one frame. Finite-duration forward media with known source handles, solids, gradients and shapes are supported; media may have positive constant speed. The engine rejects speed ramps/remaps, reversed/frozen or J/L audio edits, transitioned inputs, procedural/nested inputs and locked tracks rather than guessing. The checked source range is relative to the imported asset's duration; this does not decode every candidate frame or certify damaged media.

**Metadata, not a decode test:** Handle validation uses the imported asset's
recorded duration. Offline media can still be edited; the operation does not
open files, check for changed originals, or certify picture and audio stream
coverage individually. Relink/reprobe changed media and inspect actual source
pictures (for example with the trim monitor) before a final conform. Export
must still validate decoding.

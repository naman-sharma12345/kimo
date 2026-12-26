# Synchronized slip

A source slip changes which part of the media appears inside a fixed timeline
interval. It does not move the clip, change its duration, or rebase any
clip-local animation. In particular, picture and audio selected together can
stay in sync while an editor looks for a better performance.

`slip_synced_clips` operates over **explicitly selected clip IDs**. For example:

```json
{
  "clip_ids": ["clip12", "clip13"],
  "delta_frames": 6,
  "dry_run": true
}
```

At 24 fps, six frames moves the source in-point of each selected normal-speed
clip 0.25 seconds later. For a clip playing at 2x, that same six project frames
moves its source in-point by 0.5 seconds. Negative deltas move the source
earlier. Selection need not consist of clips with identical timeline starts or
durations. Use the same speed for recordings that must retain their common
media-clock alignment. This is not an automatic audio synchronization tool.

The reply reports old/new source in-points, new source out-points and the
project revision. To commit exactly that preview, repeat the request without
`dry_run`, and pass the returned revision as `expect_revision`. A stale
revision rejects the edit. Every selected member is validated before any is
mutated, and an accepted group edit creates one undo entry. A zero-delta
request is a non-mutating validation.

Current contract: 1–256 distinct top-level forward media clips, known positive
asset duration, positive constant playback speed, at least one project frame
long, unlocked tracks, and enough source before and after the visible range.
Variable speed/remap, reverse/freeze, J/L audio handles and clips with incoming
or possibly outgoing transitions are rejected rather than silently revealing
media outside the requested handle. No UI or automatic clip linking is required.
The original single-clip `slip_clip` keeps its existing behavior.

**Metadata, not a decode test:** Handle validation uses the imported asset's
recorded duration. Offline media can still be edited; the operation does not
open files, check for changed originals, or certify picture and audio stream
coverage individually. Relink/reprobe changed media and inspect actual source
pictures (for example with the trim monitor) before a final conform. Export
must still validate decoding.

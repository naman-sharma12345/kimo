# Reviewed multicamera picture replacement over fixed production audio

The ordinary multicam tools place a point switch and rebuild generated
segments. The strict `plan_multicam_picture_range` and
`apply_multicam_picture_range` tools instead replace an explicit half-open
picture interval, without rebuilding the existing production sound strip.

Prepare an existing modern `add_multicam` group on the project's exact
picture clock. Use forward static camera clips on frame-grid source and
record coordinates and a separate native monotonic 48 kHz PCM mono/stereo
recorder as the selected fixed audio angle. The continuous generated bed
must already be on the exact native sample grid and have its independent
source offset. Pin the complete originals of every currently active picture
angle, the chosen replacement angle, and the fixed recorder. Additional
external microphone tracks can remain independent (including locked).

Preview a replacement:

```json
{
  "multicam_id": "multicam15",
  "record_in_frame": 103,
  "record_out_frame": 106,
  "angle": 1
}
```

Both record coordinates are absolute integer project frames; end is
exclusive. The native picture angle is the zero-based existing multicam
recipe position, not its audio recorder. The preview verifies actual native
constant-rate picture timestamps and exact source handles, checks committed
generated identities and the original PCM bed, and reports the complete
planned picture segment list. The source mapping uses the existing
synchronized recipe and never guesses from file names or new analysis.

Apply the identical request with its `expected_plan_sha256`. The range can
cross several picture switches. Future angle choices resume at the
exclusive boundary, unchanged segments retain their actual clips and IDs,
and the exact existing audio strip and every other track remain untouched.
A no-op matching the current angle selection creates no history or IDs.
Successful changes have one undo step; the multicam remains editable.

This is a strict same-rate, source-window cut profile, not an automatic
retime/camera-genlock solver. It refuses unsupported/offline/stale originals,
manual generated-track changes, occupied IDs, changed frame clocks, locked
generated picture tracks, non-grid source windows, VFR, effects or animated
clip controls, unsafe live project bindings and nonaligned fixed sound.
It does not alter any recorder file or replace the ordinary multicam
workflow. Downstream processing continues to operate on unchanged sound
geometry and routing.

The integration regression `cargo test -p kimo-core --test
multicam_picture_range` uses real native NTSC movie streams and two
independent authored PCM recorders. It compares the complete native image
buffers against independent source references or untouched pictures,
independently computes every mixture sample, and checks downstream ID,
undo/redo/reload, locks, stale source/review and no-op behavior.

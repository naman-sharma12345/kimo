# Original-media review

For an online/offline quality check, start the existing `preview_stream` command with
`{"op":"start","dir":"<preview directory>","media_mode":"originals","scale":1}`.
Playback and explicit scrub frames now use the original asset and the same temporal
conform path as SDR export. Registered editing proxies and automatic analysis proxies
are not eligible. Use this to review a fractional frame-rate conversion, VFR cut,
or a detail lost to an editing proxy. Poll, seek, frame and stop as usual.
Restart the session with `"media_mode":"draft"` to resume the default faster route.
The status response identifies the active media mode. Frame names and generations
are opaque; clients should use the values returned for the current stream.

Scale still controls **spatial resolution**. Scale 1 preserves the compositor's
RGBA8 output (repacked top-down BGRA, not video-encoded); smaller scales apply a
box filter. Original media does not make this an HDR mastering monitor, change
the stream's audio mix, or guarantee real-time playback on every machine.
Structural edits preserve the current mode, play state and speed. A transport speed
other than 1 mutes scheduled stream audio even when its integer frame stride is 1.

Test: `cargo test --locked -p kimo-core --test originals_preview_stream` (requires
FFmpeg with libx264). The fixture uses VFR source timestamps, a non-grid clip in
point, a 25 fps project and an enabled reduced-resolution proxy. It compares the
actual BMP bytes for asynchronous playback and nonsequential scrubs against the
original-media export compositor.

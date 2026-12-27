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

## Certified original deep windows

A fast seek is optional, not a different conform algorithm. The ordinary
original-media decoder no longer uses an unqualified path/in-point keyed
anchor or an assumed one-second pre-roll. When the current original is a
bounded locally resolved regular AVC1 MP4/MOV, progressive square-pixel
8-bit limited-range tagged SDR, zero-origin exact native CFR matching the
project rate, with a normal unity-speed **native frame-aligned,
microsecond-representable** source in, a software-only route may admit a
complete integer packet timestamp inventory. It checks every native picture
interval, exclusive extent and actual preceding AVC IDR packet bytes. The
small proof cache is keyed by the full current original SHA-256 and file
stamp, not merely the pathname; bounded probes and current full-file checks
surround each candidate. The candidate trims by original integer PTS and
runs the same spatial fit/output format. A second framehash stream from the
same native decode must prove the complete requested PTS, duration, byte
count and per-picture RGBA digest before a fast buffer is used.

All unsupported or uncertain clocks (including VFR, mixed rates, nonzero
stream origin, incompatible trim, managed inputs, configured NVDEC and
noneligible sources) or failed/missing candidates retain the canonical
in-point decode. Once the complete window was positively admitted, even
that fallback must cover the requested whole buffer; an incomplete fallback
is not re-labelled or clamped as an exact candidate. The existing explicit
draft proxy/media paths, original pins, effects and final color processing
are unchanged. `KIMO_DECODE_SEEK=off` disables the optional certified
optimization for comparison. Limits: 256 MiB original, 216,000 packets,
four cached content proofs, four checked sync packets, max 600-frame IDR
preroll and 256-frame candidate. No universal latency or hardware
performance promise is implied. Ordinary unpinned media does not become a
persistent immutable project source pin merely by using a certified seek.

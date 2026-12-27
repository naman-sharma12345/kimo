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

## Frame delivery and packing

Playback workers publish completed frames individually. A poll can see a gap
while a slower frame finishes. Use `ready_ahead` for the contiguous playable
count. After a seek or edit, workers discard obsolete results before writing
to disk. A failed write removes the temporary file and reports a stream error.

At exact full, half and quarter dimensions, the CPU packer quantizes each
display-ready RGBA channel to 8 bits before averaging, including alpha.
It writes straight to the stream BMP or range preview RGBA buffer. This saves
a 31.6 MiB intermediate for a 3840 × 2160 draft input. Other ratios retain
the existing byte resampler. x86-64 uses SSE2 with a scalar tail. Other
architectures use the scalar implementation.

### Reproducing the measurements

These are median times for float conversion, box filtering and BMP packing
on a Ryzen 7 8845HS running Windows with rustc 1.96. The benchmark alternates
the two paths for nine measured trials after two warmups and checks the BMPs
for byte equality. It excludes decode, compositing, effects and disk I/O.

| Input | Output | Two passes | Fused |
| --- | --- | ---: | ---: |
| 1920 × 1080 | 1920 × 1080 | 16.71 ms | 4.39 ms |
| 1920 × 1080 | 960 × 540 | 15.96 ms | 3.20 ms |
| 3840 × 2160 | 1920 × 1080 | 45.48 ms | 10.24 ms |
| 3840 × 2160 | 960 × 540 | 56.91 ms | 8.52 ms |

From the repository root in PowerShell, run the isolated tests and timing
probe, then the integration tests for playback, seeks, edits and recovery.

```powershell
rustc --edition=2021 -O --test crates/kimo-core/src/ext/preview_range/pixels.rs -o "$env:TEMP\kimo-pack.exe"
& "$env:TEMP\kimo-pack.exe" --test-threads=1
& "$env:TEMP\kimo-pack.exe" --ignored bench_float_pack --nocapture
cargo test --locked -p kimo-core --test preview_generation --test preview_range --test preview_stream --test originals_preview_stream
```

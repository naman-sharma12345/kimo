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

The canonical original-media decode is the default. The certified seek
candidate is explicitly opt-in with `KIMO_DECODE_SEEK=on`, not a different
conform algorithm. The ordinary original-media decoder no longer uses an unqualified path/in-point keyed
anchor or an assumed one-second pre-roll. When the current original is a
bounded locally resolved regular AVC1 MP4/MOV, progressive square-pixel
8-bit limited-range tagged SDR, zero-origin exact native CFR matching the
project rate, with a normal unity-speed **native frame-aligned,
microsecond-representable** source in, a software-only route may admit a
complete integer packet timestamp inventory. It checks every native picture
interval, exclusive extent and actual preceding AVC IDR packet bytes. The
small proof cache is keyed by the full current original SHA-256 and file
stamp, not merely the pathname. The original is copied from one bounded
regular-file handle into an owned private read-only snapshot, with the
actual copied bytes and snapshot rehashed. All probes, direct IDR reads
and the decoder consume that same snapshot, instead of reopening the
mutable original pathname. The current original and the private snapshot
are again verified before returning any candidate. Unix no-follow and
nonblocking opens, Windows regular-handle and reparse-point checks, a
strict max read of the admitted size plus one byte and RAII cleanup bound
the certified route even under local filename replacement. The candidate trims by original integer PTS and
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
are unchanged. Unset or `KIMO_DECODE_SEEK=off` uses only the canonical
path for comparison. An initial local unoptimized CPU stock measurement
of six real 640×360 B-frame source windows showed a median 1,640 ms for
the certified candidate versus 711 ms canonical. Those scoped results
precede the stronger private source snapshot; the extra cryptographic
and copy work is intentional. The candidate therefore remains opt-in
pending release/large-media performance evidence: no acceleration claim.
Limits: 256 MiB original, 216,000 packets,
four cached content proofs, four checked sync packets, max 600-frame IDR
preroll and 256-frame candidate. No universal latency or hardware
performance promise is implied. Ordinary unpinned media does not become a
persistent immutable project source pin merely by using a certified seek.

## Optional exclusive sequential original continuation

`KIMO_ORIGINAL_CONTINUATION=on` allows the asynchronous original-media
review producer and the sequential alpha-delivery loop for a single plain
original picture clip to retain one native software FFmpeg decoder across
successive canonical frame windows. The default remains the original
independent-window decoder. Neither ordinary export prefetch, calling-thread
scrubs, draft/proxy routes, configured hardware decode or `KIMO_DECODER=libav`
uses this continuation. This does not change the project's clock: the canonical
in-point seek, `setpts`, `fps`, static fit, and RGBA8 filtering remain the same.
CFR, genuine VFR and mixed project/source rates use that identical conform
filter rather than an inferred timestamp or GOP seek.

The profile admits a locally resolved bounded regular MOV/MP4 (256 MiB or
less), one progressive square-pixel 8-bit tagged-SDR H.264/HEVC stream, a plain
unretimed top-level original clip and an unmanaged project. The decoded
canvas is bounded, each window admits at most 256 frames, only necessary
retained overlap is copied, and a single reader rendezvous plus a bounded
skip of 24 frames avoid preloading the movie. The process is cancelled and
reaped at generation changes, stop, stale sources, incomplete windows,
15 seconds idle or the 10-minute maximum lifetime; each window also has a
bounded deadline and the total admitted extent is capped at 216,000 frames.
The private original snapshot uses the same bounded regular-handle copy and
full digest checks as certified seek. No new persistent project pin is created.
Every new accepted decoded window and every warm originals-review cursor
reuse rechecks the immutable snapshot and current original identity. Already
bound sequential delivery may reuse its immutable in-memory pixels without
rehashing both files for each small compose batch; the next native window
checks the accepted receipt plus snapshot and current original **before**
reading and again after the complete window. The ordinary originals-review path
can retry a complete canonical window if a candidate cannot be used.

Single-original alpha delivery remains entirely ordinary if the initial
native candidate cannot be admitted. Once a delivery accepts a snapshot's
identity, every subsequent decode/replay must consume the same verified
original bytes and final movie publication must recheck that identity; an
incompatible or incomplete replay refuses instead of splicing a newly
observed source. Movies retain existing transactional staging; legacy PNG
sequence destinations retain existing nontransactional write semantics.
No additional persistent cache, prefetch concurrency, altered codec, or
clock-map schema is introduced. This is an opt-in acceleration experiment,
not a universal measured latency claim.

Focused source verification: `cargo test --locked -p kimo-core --lib
render::continuation::tests` and `cargo test --locked -p kimo-core --lib
color::process::continuation_stream_tests` (FFmpeg with libx264).
Linux native real-stock driver: `python tools/validation/original_continuation_stock.py
--engine /path/to/kimo-mcp --stock /path/to/mthood.webm --out /new/folder`.
It uses silent tagged CC0 stock derivatives with deliberate CFR/VFR timing,
actual asynchronous originals review and native PNG delivery against
independent one-pass FFmpeg full-pixel clock oracles, actual process invocation
traces, and staged-delivery mutation refusal. Report timings per machine;
process-count reduction alone does not establish a latency or hardware claim.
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

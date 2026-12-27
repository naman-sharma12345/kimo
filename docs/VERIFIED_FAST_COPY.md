# Verified whole-original lossless background delivery

`export_job_start` tries a strictly qualified stream-copy route first for a
whole, single silent original picture. The status reports `stream_copy` only
after full source qualification. A successful result independently verifies
the **actual staged output**, including the decoder interpretation, complete
native packet clock, every compressed packet's SHA-256 and every complete
native decoded YUV420p picture's SHA-256. No compressed video is re-encoded.
The result's `verify` object identifies the exact checks, and `fast_path`
contains the qualified whole-original frame count and original SHA-256.

The initial profile is intentionally narrow: single plain unretimed picture
clip, exact zero start and in-point, entire native exclusive out, exact
supported rational project/native rate and raster, unmanaged legacy render,
progressive even square-pixel 8-bit AVC1 H.264 in a local regular MOV or MP4,
limited-range BT.709 with complete left-chroma and decoder-header metadata,
no other stream, rotation, timecode, chapters, unsupported side data, grade,
transforms, compositing, audio or color conversion. The native packet lattice
must cover every unique PTS from zero to the exclusive end, every exact
DTS and duration tick in decode order, and start with an actual AVC IDR.
Every actual decoded frame must retain the initial raster, square-pixel
progressive YUV420p limited-range BT.709 interpretation and exact presentation
clock; an AVC midstream SPS change cannot evade the first-header check.
B-pictures are allowed; cutting off their tail is not. A matching average
frame rate is not evidence of CFR. No VFR, partial clip, mixed-media edit,
untagged/managed HDR source or approximate clock is eligible.

Admission uses a bounded regular-handle immutable private source snapshot,
not a sequence of opens of the mutable authored source name. The exact same
bytes are demuxed, decoded and copied. The actual output is first created in
existing private transactional movie staging, inspected through a bounded
immutable candidate snapshot and rechecked before publication. The authored
original route, full digest and file stamp are checked again; source identity
or candidate proof failure after positive admission refuses publication and
leaves the prior movie unchanged. Cancellation and temporary source or output
snapshots use existing owned-process/RAII cleanup.

Unsupported initial qualification uses canonical rendering, rather than the
old average-rate stream-copy or optimistic one-pass direct encode. The
legacy hybrid chunk optimization is not implicitly used for that refusal.
A canonical fallback does not reuse a chunk with unknown or legacy hybrid
producer provenance. Old unlabelled indexes migrate once by rendering; newly
recorded `canonical_v1` chunks retain incremental hash/key-verified reuse.
An explicit `fast:false`/resume follows the canonical render path too; set
`hybrid:true` explicitly to select its legacy plain-chunk optimization. Every
ordinary supported edit remains renderable; the narrow lossless path simply
never substitutes an unproven cut or clock.

Resource limits: 256 MiB regular original/candidate each, 24,000 packets and
2 billion decoded source raster pixels per proof, bounded native inventory
and complete framehash outputs, 60-second proof deadlines capped by the
engine export timeout. Small/large machine performance depends on source,
codec, I/O and verification overhead; two complete native decode oracles
plus bounded per-frame interpretation audits add work by design. This is an output-content correctness and no-reencode
capability, not a universal latency claim.

Focused `cargo test --locked -p kimo-core --lib render::certified_copy::tests`
uses actual tagged closed-GOP AVC B-pictures, an independently retimestamped
exact-average VFR adversary, non-square pixels, non-BT.709 and same-stat
source mutation. `KIMO_BIN=<native-mcp> python tests/export_job_publish_stdio.py`
checks transactional background publication against failed/incomplete output
packet evidence. `tools/validation/certified_fast_copy_stock.py` exercises
real licensed CC0 stock-derived whole CFR positive, same-average genuine
20/40/60ms VFR, B-picture trimmed tail and SAR/color mismatch fallback against
explicit canonical output, and an actual late mutation after copy completes.
Stock is silent; no sound or captured depth is invented.

# Verified lossless original-bound preview proxies

Use `proxy_generate_verified` when fast random access through a disposable intra movie must not change native decoded picture codes. It uses lossless H.264 QP=0, native-resolution YUV420P in a new MP4; unlike an ordinary preview proxy, it does not downscale or approximate a variable clock.

The admission profile is deliberately narrow: one progressive square-pixel 8-bit planar YUV420P picture stream with even native dimensions up to 4096 per axis, zero origin, exact canonical broadcast CFR matching the current project, explicit supported limited-range SDR color matrix/primaries/transfer/chroma location, no display-matrix/rotation or external reference/playlist demuxer. Audio stays on the original. Managed projects, separately pinned original assets, independently clocked nested/reverse routes, and final export/analysis use originals. VFR, unsupported or ambiguous metadata, alpha/HDR, and unsupported rates are refused here rather than silently converted.

```json
{"asset_id":"asset1","path":"/studio/preview/verified-lossless.mp4","timeout_seconds":300}
```

The engine verifies actual decoded picture presentation timestamps, full half-open native extent, and the lossless candidate's full-resolution raster and color tags. Every output picture is an I/key frame. A separately decoded SHA-256 for each native YUV plane-byte frame must match that source ordinal exactly before atomic no-clobber publication. No existing or offline registered media pathname may be reused. The bound is 21,600 frames, 1 GiB original, 2 GiB output, 128 GiB estimated raw-picture verification work, plus resource/decoder-evidence limits. This profile may produce a much larger file than an ordinary proxy. It does not claim faster playback on every GPU/laptop.

Enable `proxy_set_enabled`. Actual eligible editing preview preparation freshly hashes both original and proxy, even when the decoded preview cache is already warm; a size/mtime-preserving identity change is a hard refusal, not a legacy fallback. Disable this profile if you intentionally want ordinary original playback instead. `proxy_validate` always performs a fresh digest check for verified bindings. A verified proxy path that aliases a different registered original or proxy is refused. If bytes move intact, explicitly use `proxy_relink` with the reviewed byte-identical proxy file, refreshing both content-bound fingerprints. No filename heuristics. Final renders never select the verified proxy and do not require it to remain online.

Schema-20 projects preserve the binding, stored native-picture SHA witness, canonical rate/frame count and both complete file SHA-256 values. Old readers must refuse this profile rather than treating it as a stamp-only ordinary preview. The certificate is an engine-generated proof of correspondence, not a signed attestation against someone intentionally rewriting all project metadata. No claim about VFR or protected external media is made.

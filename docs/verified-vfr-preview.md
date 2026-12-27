# Explicit native variable-frame-rate preview

The ordinary project-time preview renderer is still a project-rate renderer. The verified CFR intra profile is deliberately strict. This separate VFR mode provides an **explicit source-clock viewer** rather than silently substituting an approximate CFR representation.

Use `proxy_generate_verified_vfr` with an imported, genuinely irregular, zero-origin native movie, one square-pixel progressive 8-bit planar YUV420P picture stream, supported explicit SDR color tags, native-size lossless QP=0 MP4 output, and a new file path. The native nominal rate must be a supported exact broadcast rate. The true decoded presentation gap pattern must vary by more than one native tick; millisecond container rounding of an otherwise regular clock is not treated as genuine VFR. Inputs with unbounded gaps, overlapping declared frame durations, invalid final extent or unsupported source interpretation refuse. This profile is bounded to 4,096 pictures, 3,600 source seconds, one-second maximum individual presentation interval, 1 GiB source and 2 GiB proxy plus native decoder and evidence limits.

Generation records the original integer PTS vector, exact original rational time base, exclusive source end, and SHA-256 of each decoded native YUV420P picture in presentation order. The independently decoded proxy must have identical rational presentation timestamps and exact exclusive final extent, every picture an I/keyframe, unchanged supported metadata and native per-frame hashes. The proxy's packet intervals explicitly hold the current picture from its PTS to the next PTS. Original packet coded-duration fields can differ at gaps; the native viewer's declared hold convention is `[pts_i,pts_(i+1))`, not an inference that every third-party player uses the same hold policy.

The new schema-21 binding is **never selected by the ordinary project-grid renderer**, even if ordinary proxies are enabled. Managed/pinned sources, timeline final exports, audio, normal playback and analysis continue to use originals. Use:

```json
{"asset_id":"asset1","source_tick":"5005","path":"/review/native-gap.png"}
```

or

```json
{"asset_id":"asset1","ordinal":4,"path":"/review/native-ordinal.png"}
```

with `proxy_preview_verified_vfr`. Exactly one native selector is mandatory, the source tick is in the recorded original rational time-base units, and the final out is exclusive. Decimal-string ticks preserve exact large integer units. The engine freshly verifies both original and proxy file hashes before and after the request, rechecks the actual immutable proxy packet clock against the persisted original map, and decodes/hash-checks the selected exact native YUV frame before writing a native-size SDR PNG through a non-clobber stage. It reports the selected original ordinal, source PTS, interval end, clock rational and native/display sample digests. No project-time interpolation, stale fallback or final proxy substitution is involved. The source/proxy content-bound binding is transferable only through explicit byte-identical relink; prior conflicting identity evidence must be resolved before regeneration.

This route is a correctness-oriented source monitor, not a claimed accelerated arbitrary VFR timeline. It may decode from source zero to the requested ordinal on purpose; no random-seek speed guarantee. Native proof metadata is not a signed adversarial attestation.

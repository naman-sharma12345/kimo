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

## Source monitor from an authored record-frame position

`proxy_preview_verified_vfr_clip` addresses the same verified native source monitor through one explicit top-level media clip, not by searching for whichever clip might be visible at a timeline time. Use the **absolute zero-based project record-frame index**:

```json
{"clip_id":"clip2","record_frame":125,"path":"/review/cut-source-monitor.png"}
```

For example, a picture cut at record frame 120 on a `30000/1001` project, with a native `1/24000` source time base and native source in tick 2002, maps record 124 to exactly `26026/5` native ticks and record 125 to 6006. If the original held picture spans `[4004,6006)`, 124 selects its ordinal while 125 selects the next native picture. A rational tick such as `30029/5 = 6005.8` must **not** be rounded to tick 6006: that would choose the wrong picture. The receipt includes the reduced rational source query and complete exclusive source trim as decimal integer strings, the floor tick used to compare native integer intervals, the record-rate rational, clip's absolute record in/out, native PTS interval, original picture ordinal and sample hashes.

Admission is deliberately conservative: exact supported project record-rate rational; nonnegative, bounded clip start/duration on its record frame lattice and source in on the original native tick lattice (only up to two binary64 ULPs to absorb authored model serialization/trim arithmetic). The entire trim must fit the native **exclusive** extent; the requested record frame must lie inside the selected cut. Only plain top-level active forward unity-speed native media; no reverse, timing curves, freeze, posterization, transition into the clip, masks, effects, grade, animated transforms, unflattened multicam, frame interpolation, managed/display transforms or 3D compositor. The explicit source monitor is not a composited timeline image: it ignores other layers and remains native-sized. It requires the existing full-content verified VFR binding and independently checks its current original bytes, proxy bytes, packet clock, exact native frame digest and prior dependency identities before publishing a new PNG. It creates no new persistent format or proxy/render-cache override. Ordinary previews, final picture/audio exports and analysis follow their existing original-media paths.

## Explicit verified cut-track draft movie

For a short review across more than one authored picture cut, `proxy_preview_verified_vfr_track` is an **explicit opt-in selected-track source monitor**, not ordinary compositor playback:

```json
{"track_id":"track2","record_in_frame":123,"record_out_exclusive_frame":148,"path":"/review/cut-track-draft.mp4"}
```

It builds one silent native-resolution lossless H.264 all-intra MP4 at the exact supported project record-rate rational, with output frame zero corresponding to the requested absolute record in. Every record picture has a receipt for its selected authored clip, original asset, exact rational source tick, original native presentation-interval and ordinal, and complete YUV420P digest. A genuine source presentation gap holds exactly the certified native picture until the next presentation boundary, including a rational query less than one tick short of that boundary. The next clip starts at its authored trim at the exact record cut. The implementation deduplicates requested ordinals per asset, never seeks to an approximate timestamp, and rechecks the immutable original and proxy full SHA-256, file stamps and actual packet clock. Native selected picture hashes are checked before encoding. A second independent decoded-picture/clock probe of the staged MP4 requires every native picture, explicit SDR tags, complete exclusive record-clock extent and all-I/keyframe identity. Originals/proxies are checked again before a same-directory no-clobber publication; any failure leaves the destination absent or its previous bytes unchanged.

Scope: one explicitly selected active top-level picture track, no overlapping cuts or uncovered record frames in the requested range, no implicit gaps/filler or source/ordinary-proxy fallback, and every touched cut within the existing exact plain unity-speed W22 native source profile. Multiple sources must have an identical native raster and all five explicitly supported SDR color/chroma tags, not just matching dimensions. This source monitor never composites other layers, inserts audio, applies effects, scales or color-converts images, or changes ordinary preview, project caches, exports or analysis. Limits are 240 requested record frames, at most eight distinct VFR originals, 4,096 selected track clips, 128 MiB unique selected native YUV bytes, 256 MiB record YUV bytes, 2 GiB combined original/proxy input and 512 MiB staged movie. Large/long sources can therefore require shorter review ranges or a different workflow. It creates no persistent project field or schema change. The output is a **draft review artifact** at exact native picture quality, not a claim of real-time playback speed or a final-delivery master.

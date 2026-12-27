# Verified native OpenEXR image-sequence ingestion

Use `ingest_verified_exr_sequence` for a reviewed sequence of full-frame, losslessly compressed, flat scene-linear EXR images. It places normal native still clips at exact project-frame boundaries; the signed HDR float source samples are preserved. It does not rescale the pictures, retime them, bake a display transform, create proxies or write new picture originals.

Create an empty, active, unlocked destination track with a **current managed scene-linear project** whose canvas, working gamut, reference white and exact frame rate match the sequence. Use an absolute local directory containing the reviewed manifest and exactly named original members. The command accepts native `export_scene_linear_exr_sequence` manifests directly (512 frames maximum for import). Foreign-authorized facility exports can use this documented manifest:

```json
{
  "schema": "kimo.verified-exr-sequence.1",
  "width": 1920, "height": 1080,
  "first_frame": 1001,
  "rate": {"num": 24000, "den": 1001},
  "transfer": "scene_linear", "gamut": 3,
  "reference_white_nits": 100.0,
  "alpha": "straight", "storage": "float32",
  "frames": [
    {"frame": 1001, "file": "frame_00001001.exr", "bytes": 1234567, "sha256": "<exact 64-character original digest>"}
  ]
}
```

The rate is canonical (e.g. 24000/1001, 24/1 or 25/1, not rounded 23.976). Frame numbers are contiguous, in order, and each row exactly binds a file name, byte length and digest. Source numbers are independent of the destination record start. All images in one manifest use the same uniform HALF (`half`) or FLOAT (`float32`) storage. RGB without an alpha channel is `opaque`; RGBA is `straight` or explicitly tagged `associated`. An unmarked external associated EXR must be normalized or explicitly tagged before ordinary native replay; associated emission at zero coverage cannot be silently discarded.

Every EXR must carry matching chromaticities and white-luminance attributes, full origin-zero square-pixel data/display windows, exact RGB or RGBA channels, a single flat lossless part and unambiguous color/view metadata. If a rate or recognized frame marker is present it must agree with the manifest. The engine rejects unsupported and conflicting declarations, truncated/corrupt originals, duplicate/unknown manifest keys, stale bytes and missing frames rather than making a partial import. Assets use native pinned-media protection on subsequent renders, and the same files/checksums survive existing verified media package relocation.

Hash exact manifest.json bytes externally, then call:

```json
{
  "directory": "/studio/shot/sequence",
  "manifest_sha256": "<exact reviewed manifest SHA-256>",
  "track_id": "track2", "record_start_frame": 48, "dry_run": true
}
```

Preview and apply perform the full native decode and verify original content before and after; remove `dry_run` to create the clips in one undo step. The returned receipt includes the exact original manifest text, its SHA-256, the normalized manifest, every source/record frame, original and decoded straight F32LE RGBA SHA-256, and native asset/clip IDs. Preserve this receipt with your facility review if the original clock mapping is needed after further edits. The timeline contains ordinary stills with per-frame native source pins, not a new opaque sequence data format; later explicit edits to those normal clips/color settings are normal project edits.

Input/output is bounded to 512 frames, 8192 pixels per axis, 1 MiB manifest, 16 GiB total original and estimated straight-F32 sample storage, and existing engine limits. This is a strict lossless picture turnover route, not arbitrary image sequence pattern discovery.
